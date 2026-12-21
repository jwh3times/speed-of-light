//! `sol selftest --write`: nudge each control, verify it took, and put it back. It produces the
//! compatibility matrix's evidence, so it writes through `tuner::write_and_verify` directly, and
//! it always restores.
//!
//! Restoring comes first. A step once begun runs to the end of its restore: a cancel is honoured
//! only between steps, and something observing the run (a recording) can fail without stopping a
//! step or changing what it found.

use crate::signals;
use anyhow::{Context as _, Result, bail, ensure};
use serde::Serialize;
use sol_core::backend::{DeviceResult, GpuDevice};
use sol_core::compat::Feature;
use sol_core::device::{Capabilities, ClockDomain, DeviceInfo, Telemetry, TuningState, Vendor};
use sol_core::recording::replay::Operation;
use sol_core::recording::{SelftestEnd, SelftestRecorder};
use sol_core::tuner::{self, Action, Outcome};
use sol_core::units::{MhzOffset, Milliwatts, Percent};
use sol_service::backends;
use sol_service::conflicts::{self, Conflict};
use std::cell::RefCell;
use std::io::Write as _;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// One control's test: the change, and the restore that puts it back.
#[derive(Debug, Clone)]
pub struct Step {
    pub feature: Feature,
    pub test: Action,
    pub restore: Action,
}

/// The steps for this GPU, each nudging one control from where it is now.
pub fn plan(dev: &dyn GpuDevice, caps: &Capabilities, before: &TuningState) -> Vec<Step> {
    let mut steps = Vec::new();
    if let (Some(pl), Some(orig)) = (caps.power_limit, before.power_limit) {
        let mut target = Milliwatts(((pl.default.0 as f64) * 0.90) as u32).clamp(pl.min, pl.max);
        if target == orig {
            target = Milliwatts(((pl.default.0 as f64) * 0.95) as u32).clamp(pl.min, pl.max);
        }
        steps.push(Step {
            feature: Feature::PowerLimit,
            test: Action::SetPowerLimit { limit: target },
            restore: Action::SetPowerLimit { limit: orig },
        });
    }
    for (domain, delta) in [(ClockDomain::Core, 15), (ClockDomain::Memory, 50)] {
        if let (Some(range), Some(orig)) = (caps.offset(domain), before.offset(domain)) {
            let up = MhzOffset(orig.0 + delta);
            let target = if range.contains(up) { up } else { MhzOffset(orig.0 - delta) };
            steps.push(Step {
                feature: Feature::ClockOffset,
                test: Action::SetClockOffset { domain, offset: target },
                restore: Action::SetClockOffset { domain, offset: orig },
            });
        }
    }
    if let Some(fc) = caps.fans {
        let current =
            dev.telemetry().ok().and_then(|t| t.fans.first().and_then(|f| f.duty)).map_or(0.0, Percent::get);
        let want = if (current - 60.0).abs() < 10.0 { 75.0 } else { 60.0 };
        steps.push(Step {
            feature: Feature::FanControl,
            test: Action::SetFanDuty { duty: fc.clamp(Percent::clamped(want)) },
            restore: Action::FansAuto,
        });
    }
    steps
}

#[derive(Debug, Serialize)]
pub struct StepResult {
    pub feature: Feature,
    test: String,
    outcome: Outcome,
    pub restore: Option<Outcome>,
    /// For a fan test: the driver's targets and the fans' speed once the test settled, which
    /// tell a fan still spinning up from one that never moved.
    #[serde(skip_serializing_if = "Option::is_none")]
    fans: Option<String>,
}

impl StepResult {
    pub fn passed(&self) -> bool {
        self.outcome.is_success() && self.restore.as_ref().is_none_or(Outcome::is_success)
    }
}

/// What a selftest did.
#[derive(Debug)]
pub struct Run {
    /// The steps that ran, each with its restore.
    pub results: Vec<StepResult>,
    /// The steps a cancel kept from starting.
    pub not_run: usize,
    /// The settings before the first step, which every restore puts back.
    pub before: TuningState,
    /// The settings once the last step was restored.
    pub after: DeviceResult<TuningState>,
    /// What went wrong observing the run. None of it changed a step or its result.
    pub observer_failures: Vec<String>,
}

impl Run {
    pub fn cancelled(&self) -> bool {
        self.not_run > 0
    }

    /// How the selftest ended, as its recording says.
    pub fn end(&self) -> SelftestEnd {
        if self.cancelled() { SelftestEnd::Cancelled } else { SelftestEnd::Finished }
    }

    /// Whether the settings are back where they started: `None` when they couldn't be read.
    pub fn restored(&self) -> Option<bool> {
        self.after.as_ref().ok().map(|after| *after == self.before)
    }
}

/// Run `steps`, planned from `before`, in order until `cancelled` says to stop. A cancel is
/// honoured only between steps, so the step under way always reaches its restore and no change
/// starts after it.
pub fn run_steps(
    dev: &mut Observed<'_>,
    before: TuningState,
    steps: Vec<Step>,
    settle: Duration,
    cancelled: &dyn Fn() -> bool,
) -> Run {
    let total = steps.len();
    let mut results = Vec::new();
    for step in steps {
        if cancelled() {
            break;
        }
        results.push(run_step(dev, step, settle));
    }
    let after = dev.tuning_state();
    Run { not_run: total - results.len(), before, after, observer_failures: dev.take_failures(), results }
}

fn run_step(dev: &mut dyn GpuDevice, step: Step, settle: Duration) -> StepResult {
    let Step { feature, test, restore } = step;
    let label = test.to_string();
    let mut fans = None;
    // Fans take seconds to spin up, so give them a moment before reading what they report
    // beside the result. The verdict compares the driver's target where there is one.
    let outcome = if let Action::SetFanDuty { duty } = test {
        match dev.set_fan_duty(duty) {
            Err(e) => Outcome::Failed { error: e.to_string() },
            Ok(()) => {
                std::thread::sleep(settle);
                let outcome = tuner::write_and_verify(dev, &test);
                fans = Some(fan_readings(dev));
                outcome
            }
        }
    } else {
        tuner::write_and_verify(dev, &test)
    };
    // Always restore, whatever the test did.
    let restore = Some(tuner::write_and_verify(dev, &restore));
    StepResult { feature, test: label, outcome, restore, fans }
}

fn fan_readings(dev: &dyn GpuDevice) -> String {
    let list = |duties: Vec<Option<Percent>>| {
        duties
            .iter()
            .map(|d| d.map_or_else(|| "?".to_string(), |d| d.to_string()))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let target = match dev.fan_targets() {
        Ok(t) if !t.is_empty() => list(t),
        _ => "not reported".to_string(),
    };
    let now = match dev.telemetry() {
        Ok(t) => list(t.fans.iter().map(|f| f.duty).collect()),
        Err(e) => format!("unreadable ({e})"),
    };
    format!("driver's target {target}; speed now {now}")
}

/// Told of each call the selftest makes to the GPU, once it has returned: what the driver
/// returned, when the call started and how long it took.
pub trait Observer: Send {
    fn observe(&mut self, operation: &Operation, started: Instant, took: Duration) -> Result<(), String>;
}

/// No observer.
pub struct Unobserved;

impl Observer for Unobserved {
    fn observe(&mut self, _: &Operation, _: Instant, _: Duration) -> Result<(), String> {
        Ok(())
    }
}

/// A GPU whose every call is made first, then told to an observer. What the observer does, a
/// failure or a panic included, is kept apart: the call's result goes back unchanged.
pub struct Observed<'a> {
    inner: &'a mut dyn GpuDevice,
    observer: RefCell<&'a mut dyn Observer>,
    failures: RefCell<Vec<String>>,
}

impl<'a> Observed<'a> {
    pub fn new(inner: &'a mut dyn GpuDevice, observer: &'a mut dyn Observer) -> Self {
        Self { inner, observer: RefCell::new(observer), failures: RefCell::default() }
    }

    fn take_failures(&self) -> Vec<String> {
        self.failures.take()
    }

    /// Tell the observer of a call that started at `started` and returned `result`.
    fn tell<T>(
        &self,
        started: Instant,
        result: DeviceResult<T>,
        operation: impl FnOnce(&DeviceResult<T>) -> Operation,
    ) -> DeviceResult<T> {
        let took = started.elapsed();
        let operation = operation(&result);
        let mut observer = self.observer.borrow_mut();
        let told = panic::catch_unwind(AssertUnwindSafe(|| observer.observe(&operation, started, took)));
        let failure = match told {
            Ok(Ok(())) => None,
            Ok(Err(failure)) => Some(failure),
            Err(payload) => Some(format!(
                "the observer panicked: {}",
                payload
                    .downcast_ref::<String>()
                    .map(String::as_str)
                    .or_else(|| payload.downcast_ref::<&str>().copied())
                    .unwrap_or("no message")
            )),
        };
        self.failures.borrow_mut().extend(failure);
        result
    }
}

impl std::fmt::Debug for Observed<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Observed").field("inner", &self.inner).finish_non_exhaustive()
    }
}

impl GpuDevice for Observed<'_> {
    fn info(&self) -> &DeviceInfo {
        self.inner.info()
    }
    fn capabilities(&self) -> DeviceResult<Capabilities> {
        let started = Instant::now();
        let result = self.inner.capabilities();
        self.tell(started, result, |r| Operation::Capabilities(r.clone()))
    }
    fn telemetry(&self) -> DeviceResult<Telemetry> {
        let started = Instant::now();
        let result = self.inner.telemetry();
        self.tell(started, result, |r| Operation::Telemetry(r.clone()))
    }
    fn tuning_state(&self) -> DeviceResult<TuningState> {
        let started = Instant::now();
        let result = self.inner.tuning_state();
        self.tell(started, result, |r| Operation::TuningState(r.clone()))
    }
    fn fan_targets(&self) -> DeviceResult<Vec<Option<Percent>>> {
        let started = Instant::now();
        let result = self.inner.fan_targets();
        self.tell(started, result, |r| Operation::FanTargets(r.clone()))
    }
    fn set_power_limit(&mut self, limit: Milliwatts) -> DeviceResult<()> {
        let started = Instant::now();
        let result = self.inner.set_power_limit(limit);
        self.tell(started, result, |r| Operation::SetPowerLimit(limit, r.clone()))
    }
    fn set_clock_offset(&mut self, domain: ClockDomain, offset: MhzOffset) -> DeviceResult<()> {
        let started = Instant::now();
        let result = self.inner.set_clock_offset(domain, offset);
        self.tell(started, result, |r| Operation::SetClockOffset(domain, offset, r.clone()))
    }
    fn set_fan_duty(&mut self, duty: Percent) -> DeviceResult<()> {
        let started = Instant::now();
        let result = self.inner.set_fan_duty(duty);
        self.tell(started, result, |r| Operation::SetFanDuty(duty, r.clone()))
    }
    fn set_fans_auto(&mut self) -> DeviceResult<()> {
        let started = Instant::now();
        let result = self.inner.set_fans_auto();
        self.tell(started, result, |r| Operation::SetFansAuto(r.clone()))
    }
}

/// Exit codes beyond success: something failed or wasn't put back, or a cancel kept steps from
/// running.
const FAILED: i32 = 2;
const CANCELLED: i32 = 130;
/// The selftest passed, or was cancelled, but its recording couldn't be saved.
const NOT_RECORDED: i32 = 3;

/// The selftest of one GPU, as `sol selftest` runs it: read what it can do and where it stands,
/// plan the steps, and run them.
pub fn test_gpu(dev: &mut Observed<'_>, settle: Duration, cancelled: &dyn Fn() -> bool) -> DeviceResult<Run> {
    let caps = dev.capabilities()?;
    let before = dev.tuning_state()?;
    let steps = plan(dev, &caps, &before);
    Ok(run_steps(dev, before, steps, settle, cancelled))
}

/// The recorder observes each call the selftest makes. Once it holds its most, it records no
/// more and keeps that to itself: the calls go ahead regardless, and the selftest's own report
/// is the same. [`Recorded`] says the recording stopped short, apart from it.
impl Observer for SelftestRecorder {
    fn observe(&mut self, operation: &Operation, started: Instant, took: Duration) -> Result<(), String> {
        let _full = self.record(operation, started, took);
        Ok(())
    }
}

/// Where a finished recording is saved.
pub trait Store {
    fn save(self: Box<Self>, bytes: &[u8]) -> Result<()>;
}

/// A recording's file: checked to be new and reserved before the selftest's first change, and
/// written when the selftest ends, without ever replacing a file.
#[derive(Debug)]
pub struct Destination {
    path: PathBuf,
    file: tempfile::NamedTempFile,
}

impl Destination {
    pub fn reserve(path: &Path) -> Result<Self> {
        let exists = path.try_exists().with_context(|| format!("checking {}", path.display()))?;
        ensure!(
            !exists,
            "{} already exists: record to a new file, so no recording is replaced",
            path.display()
        );
        let dir = match path.parent() {
            Some(dir) if !dir.as_os_str().is_empty() => dir,
            _ => Path::new("."),
        };
        let file = tempfile::Builder::new()
            .prefix(".sol-selftest-")
            .tempfile_in(dir)
            .with_context(|| format!("can't write the recording in {}", dir.display()))?;
        Ok(Self { path: path.to_owned(), file })
    }
}

impl Store for Destination {
    fn save(self: Box<Self>, bytes: &[u8]) -> Result<()> {
        let Self { path, mut file } = *self;
        let writing = || format!("writing {}", path.display());
        file.write_all(bytes).with_context(writing)?;
        file.as_file().sync_all().with_context(writing)?;
        // Named without replacing anything. A recording whose name was taken while the selftest
        // ran is whole, and may be all there is of a real GPU's test: it's kept, never deleted.
        let Err(taken) = file.persist_noclobber(&path) else { return Ok(()) };
        let why = anyhow::Error::new(taken.error);
        Err(match taken.file.keep() {
            Ok((_, kept)) => why.context(format!(
                "{} can't be written, so the recording is kept as {}: rename it to keep it",
                path.display(),
                kept.display()
            )),
            Err(_) => why.context(writing()),
        })
    }
}

/// What was saved of a selftest's recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recorded {
    /// How many calls it holds.
    pub calls: usize,
    /// It reached its most, so the selftest's later calls aren't in it.
    pub stopped_short: bool,
}

/// Seal `recorder`'s recording of a selftest that ended as `end`, and save it.
pub fn save(recorder: SelftestRecorder, end: SelftestEnd, store: Box<dyn Store>) -> Result<Recorded> {
    let recorded = Recorded { calls: recorder.calls(), stopped_short: recorder.is_full() };
    let bytes = recorder.finish(end).context("sealing the recording")?;
    store.save(&bytes)?;
    Ok(recorded)
}

/// The selftest of `gpu`, recorded into `store` when there is one. The recording is saved
/// however the selftest ends: finished, cancelled, or stopped before its first step by a read
/// that failed, whose error is in the recording too. Its fate is returned beside the selftest's,
/// and never changes it.
pub fn test_and_record(
    gpu: &mut dyn GpuDevice,
    store: Option<Box<dyn Store>>,
    settle: Duration,
    cancelled: &dyn Fn() -> bool,
) -> (DeviceResult<Run>, Option<Result<Recorded>>) {
    let Some(store) = store else {
        return (test_gpu(&mut Observed::new(gpu, &mut Unobserved), settle, cancelled), None);
    };
    let mut recorder = SelftestRecorder::new(gpu.info(), Instant::now());
    let tested = test_gpu(&mut Observed::new(gpu, &mut recorder), settle, cancelled);
    let end = tested.as_ref().map_or(SelftestEnd::Aborted, Run::end);
    let saved = save(recorder, end, store);
    (tested, Some(saved))
}

/// Say on stderr what became of the recording at `path`, apart from the selftest's report, and
/// whether it was saved.
fn tell_recorded(saved: &Result<Recorded>, path: &Path) -> bool {
    match saved {
        Ok(Recorded { calls, stopped_short: false }) => {
            eprintln!("recorded the selftest's {calls} calls to {}", path.display());
            true
        }
        Ok(Recorded { calls, stopped_short: true }) => {
            eprintln!(
                "recorded the selftest's first {calls} calls to {}: it holds no more, so the \
                 selftest's later calls aren't in it",
                path.display()
            );
            true
        }
        Err(e) => {
            eprintln!("the selftest's recording couldn't be saved: {e:#}");
            false
        }
    }
}

pub fn selftest(
    simulate: Option<u32>,
    device: Option<String>,
    write: bool,
    ignore_conflicts: bool,
    record: Option<PathBuf>,
    json: bool,
) -> Result<()> {
    if !write {
        let recording = if record.is_some() { " Recording it (--record) doesn't confirm it." } else { "" };
        bail!(
            "selftest changes GPU settings (power limit -10 %, core +15 MHz, memory +50 MHz, fans 60 %, \
             or 75 % when they already run near 60 %) for a few seconds each and restores them. \
             Re-run with --write to confirm.{recording}"
        );
    }
    if simulate.is_none() {
        let blocking: Vec<_> = conflicts::detect().into_iter().filter(Conflict::blocks_writes).collect();
        if !blocking.is_empty() && !ignore_conflicts {
            let names: Vec<_> = blocking.iter().map(|c| c.tool).collect();
            bail!(
                "close {} first: it would fight the test over the same settings and the results would be \
                 meaningless (or pass --ignore-conflicts)",
                names.join(", ")
            );
        }
    }
    let mut opened = backends::open_all(simulate, 0.0);
    let idx = match &device {
        Some(id) => opened.devices.iter().position(|d| d.info().id.0 == *id),
        None if opened.devices.len() == 1 => Some(0),
        None => bail!("several GPUs found; pick one with --device (see `sol probe`)"),
    };
    let Some(idx) = idx else { bail!("no such device; see `sol probe`") };
    let cancel = Arc::new(AtomicBool::new(false));
    signals::on_stop_keys({
        let cancel = Arc::clone(&cancel);
        move || {
            eprintln!("{}", stop_key_pressed(&cancel));
            true
        }
    })?;

    // Before the first change: a destination that can't be used stops the selftest here.
    let destination = record.as_deref().map(Destination::reserve).transpose()?;
    let gpu = opened.devices[idx].as_mut();
    let info = gpu.info().clone();
    let settle = if info.vendor == Vendor::Simulated { Duration::ZERO } else { Duration::from_secs(3) };
    let store = destination.map(|d| Box::new(d) as Box<dyn Store>);
    let (tested, saved) = test_and_record(gpu, store, settle, &|| cancel.load(Ordering::Relaxed));
    let told = |saved: &Option<Result<Recorded>>| match (saved, &record) {
        (Some(saved), Some(path)) => tell_recorded(saved, path),
        _ => true,
    };
    let run = match tested {
        Ok(run) => run,
        Err(e) => {
            told(&saved);
            return Err(e.into());
        }
    };

    if json {
        #[derive(Serialize)]
        struct Out<'a> {
            device: &'a DeviceInfo,
            results: &'a [StepResult],
            /// `None` when the settings couldn't be read afterwards.
            restored_to_original: Option<bool>,
            cancelled: bool,
            not_run: usize,
            #[serde(skip_serializing_if = "<[String]>::is_empty")]
            observer_failures: &'a [String],
        }
        println!(
            "{}",
            serde_json::to_string_pretty(&Out {
                device: &info,
                results: &run.results,
                restored_to_original: run.restored(),
                cancelled: run.cancelled(),
                not_run: run.not_run,
                observer_failures: &run.observer_failures,
            })?
        );
    } else {
        report(&mut std::io::stdout().lock(), &info, &run)?;
    }
    // The selftest's own output is above, unchanged; what became of its recording goes apart.
    let recorded = told(&saved);
    if let Some(code) = exit_code(&run, recorded) {
        std::process::exit(code);
    }
    Ok(())
}

/// Ask the selftest to stop after the step under way, and say what happens now. Every press keeps
/// the step going to its restore: only closing the console or ending sol stops it sooner.
fn stop_key_pressed(cancel: &AtomicBool) -> &'static str {
    if cancel.swap(true, Ordering::Relaxed) {
        "still finishing the step under way and putting its setting back: wait for it. Closing this \
         window or ending sol now could leave a test setting applied; if you do, check with `sol probe`"
    } else {
        "stopping after the step under way, once its setting is put back"
    }
}

/// How the selftest ends, beyond success: a failure, or settings not known to be back, outranks a
/// recording that couldn't be saved, which outranks a cancel. `recorded` is false only when a
/// recording was asked for and couldn't be saved.
fn exit_code(run: &Run, recorded: bool) -> Option<i32> {
    if run.restored() != Some(true) || run.results.iter().any(|r| !r.passed()) {
        Some(FAILED)
    } else if !recorded {
        Some(NOT_RECORDED)
    } else if run.cancelled() {
        Some(CANCELLED)
    } else {
        None
    }
}

fn report(out: &mut dyn std::io::Write, info: &DeviceInfo, run: &Run) -> Result<()> {
    writeln!(
        out,
        "{} ({}, driver {})",
        info.name,
        info.architecture.as_deref().unwrap_or("?"),
        info.driver_version.as_deref().unwrap_or("?")
    )?;
    for r in &run.results {
        writeln!(
            out,
            "  {:<4} {:<13} {:<28} {:?}",
            if r.passed() { "PASS" } else { "FAIL" },
            r.feature.to_string(),
            r.test,
            r.outcome
        )?;
        if let Some(fans) = &r.fans {
            writeln!(out, "       fans: {fans}")?;
        }
        if let Some(rest) = r.restore.as_ref().filter(|o| !o.is_success()) {
            writeln!(out, "       restore failed: {rest:?}")?;
        }
    }
    if run.cancelled() {
        writeln!(out, "  cancelled: {} of {} tests not run", run.not_run, run.results.len() + run.not_run)?;
    }
    if let [first, ..] = run.observer_failures.as_slice() {
        writeln!(
            out,
            "  observing the run failed {} times, which changed no result: {first}",
            run.observer_failures.len()
        )?;
    }
    match &run.after {
        Err(e) => writeln!(
            out,
            "  settings restored to original: UNKNOWN (couldn't read them: {e}) - check with `sol probe`"
        )?,
        Ok(after) if *after == run.before => writeln!(out, "  settings restored to original: yes")?,
        Ok(_) => writeln!(out, "  settings restored to original: NO - check with `sol probe`")?,
    }
    if run.cancelled() {
        writeln!(
            out,
            "\nNo compatibility matrix entries: the selftest was cancelled before it finished. Run it to the end for them."
        )?;
        return Ok(());
    }
    writeln!(
        out,
        "\nCompatibility matrix entries for these results (add the hardware report link as evidence):\n"
    )?;
    let mut features: Vec<Feature> = run.results.iter().map(|r| r.feature).collect();
    features.dedup();
    for feature in features {
        let rows: Vec<&StepResult> = run.results.iter().filter(|r| r.feature == feature).collect();
        let status = if rows.iter().all(|r| r.passed()) { "verified" } else { "broken" };
        let detail: Vec<String> = rows.iter().map(|r| format!("{}: {:?}", r.test, r.outcome)).collect();
        writeln!(out, "[[entry]]")?;
        writeln!(out, "vendor = \"{}\"", serde_json::to_value(info.vendor)?.as_str().unwrap_or("?"))?;
        writeln!(out, "feature = \"{feature}\"")?;
        writeln!(out, "status = \"{status}\"")?;
        if let Some(d) = &info.driver_version {
            writeln!(out, "min_driver = \"{d}\"\nmax_driver = \"{d}\"")?;
        }
        if let Some(a) = &info.architecture {
            writeln!(out, "architecture = \"{a}\"")?;
        }
        writeln!(out, "note = \"sol selftest on {}: {}\"", info.name, detail.join("; ").replace('"', "'"))?;
        writeln!(out, "evidence = \"<link to your hardware report issue>\"\n")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;

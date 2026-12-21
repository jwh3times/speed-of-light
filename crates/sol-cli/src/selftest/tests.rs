#![allow(clippy::unwrap_used, clippy::expect_used)]
use super::*;
use sol_core::backend::{DeviceError, GpuDevice};
use sol_core::recording::replay::{Call, Operation, Replay};
use sol_core::recording::{SELFTEST_CALLS, SelftestRecording, SelftestStop};
use sol_core::sim::{SimConfig, SimulatedGpu};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// What the observer saw, and how it behaves: it fails or panics on the calls it's told to, and
/// can ask the selftest to stop, or make the GPU refuse writes, the moment it sees a call.
#[derive(Default)]
struct Watcher {
    seen: Arc<Mutex<Vec<Operation>>>,
    timings: Arc<Mutex<Vec<(Instant, Duration)>>>,
    fail: bool,
    panic_on: Option<Call>,
    cancel_on: Option<(Call, Arc<AtomicBool>)>,
    refuse_writes_on: Option<(Call, SimulatedGpu)>,
}

impl Observer for Watcher {
    fn observe(&mut self, operation: &Operation, started: Instant, took: Duration) -> Result<(), String> {
        let call = operation.call();
        self.seen.lock().unwrap().push(operation.clone());
        self.timings.lock().unwrap().push((started, took));
        if let Some((on, cancel)) = &self.cancel_on
            && *on == call
        {
            cancel.store(true, Ordering::Relaxed);
        }
        if let Some((on, gpu)) = &self.refuse_writes_on
            && *on == call
        {
            gpu.with_faults(|f| f.permission_denied = true);
        }
        if self.panic_on == Some(call) {
            panic!("the observer broke on {call}");
        }
        if self.fail { Err(format!("storage is full ({call})")) } else { Ok(()) }
    }
}

fn gpu() -> SimulatedGpu {
    SimulatedGpu::new(SimConfig::default())
}

/// A whole selftest on `gpu`: planned and run through `observer`, stopping when `cancel` is set.
fn selftest_on(gpu: &SimulatedGpu, observer: &mut dyn Observer, cancel: &AtomicBool) -> (Run, TuningState) {
    selftest_on_device(&mut gpu.clone(), observer, cancel)
}

fn selftest_on_device(
    dev: &mut dyn GpuDevice,
    observer: &mut dyn Observer,
    cancel: &AtomicBool,
) -> (Run, TuningState) {
    let mut observed = Observed::new(dev, observer);
    let before = observed.tuning_state().unwrap();
    let caps = observed.capabilities().unwrap();
    let steps = plan(&observed, &caps, &before);
    let run =
        run_steps(&mut observed, before.clone(), steps, Duration::ZERO, &|| cancel.load(Ordering::Relaxed));
    (run, before)
}

fn writes(seen: &[Operation]) -> Vec<Call> {
    seen.iter()
        .map(Operation::call)
        .filter(|c| {
            matches!(
                c,
                Call::SetPowerLimit(_) | Call::SetClockOffset(..) | Call::SetFanDuty(_) | Call::SetFansAuto
            )
        })
        .collect()
}

/// The first change the selftest makes: the power limit test.
fn first_test(gpu: &SimulatedGpu) -> Call {
    let mut dev = gpu.clone();
    let before = dev.tuning_state().unwrap();
    let caps = dev.capabilities().unwrap();
    let steps = plan(&Observed::new(&mut dev, &mut Unobserved), &caps, &before);
    let Action::SetPowerLimit { limit } = steps[0].test else { panic!("{:?}", steps[0].test) };
    Call::SetPowerLimit(limit)
}

#[test]
fn a_selftest_tests_each_control_and_puts_it_back() {
    let gpu = gpu();
    let seen = Arc::default();
    let mut watcher = Watcher { seen: Arc::clone(&seen), ..Watcher::default() };
    let (run, before) = selftest_on(&gpu, &mut watcher, &AtomicBool::new(false));
    let features: Vec<_> = run.results.iter().map(|r| r.feature).collect();
    assert_eq!(
        features,
        [Feature::PowerLimit, Feature::ClockOffset, Feature::ClockOffset, Feature::FanControl]
    );
    assert!(run.results.iter().all(StepResult::passed), "{:#?}", run.results);
    assert_eq!((run.not_run, run.cancelled()), (0, false));
    assert_eq!(run.after.as_ref().unwrap(), &before);
    assert!(run.observer_failures.is_empty());
    // Each test, then its restore, through the same calls as before: the fan test sets its duty,
    // lets the fans spin up, then sets and verifies it.
    let writes = writes(&seen.lock().unwrap());
    assert_eq!(writes.len(), 9, "{writes:?}");
    assert_eq!(writes[1], Call::SetPowerLimit(before.power_limit.unwrap()));
    assert!(matches!(writes[6], Call::SetFanDuty(_)) && writes[7] == writes[6]);
    assert_eq!(writes[8], Call::SetFansAuto);
}

#[test]
fn cancelling_during_a_step_finishes_its_restore_and_makes_no_other_change() {
    let gpu = gpu();
    let (seen, cancel) = (Arc::default(), Arc::new(AtomicBool::new(false)));
    let mut watcher = Watcher {
        seen: Arc::clone(&seen),
        cancel_on: Some((first_test(&gpu), Arc::clone(&cancel))),
        ..Watcher::default()
    };
    let (run, before) = selftest_on(&gpu, &mut watcher, &cancel);
    assert_eq!(run.results.len(), 1);
    assert!(run.results[0].passed(), "{:?}", run.results[0]);
    assert_eq!((run.not_run, run.cancelled()), (3, true));
    assert_eq!(
        writes(&seen.lock().unwrap()),
        [first_test(&gpu), Call::SetPowerLimit(before.power_limit.unwrap())]
    );
    assert_eq!(run.after.as_ref().unwrap(), &before);
}

#[test]
fn cancelled_before_the_first_step_it_changes_nothing() {
    let seen = Arc::default();
    let mut watcher = Watcher { seen: Arc::clone(&seen), ..Watcher::default() };
    let (run, before) = selftest_on(&gpu(), &mut watcher, &AtomicBool::new(true));
    assert!(run.results.is_empty());
    assert_eq!((run.not_run, run.cancelled()), (4, true));
    assert!(writes(&seen.lock().unwrap()).is_empty());
    assert_eq!(run.after.unwrap(), before);
}

#[test]
fn an_observer_that_fails_every_call_changes_no_result() {
    let (alone, _) = selftest_on(&gpu(), &mut Unobserved, &AtomicBool::new(false));
    let seen = Arc::default();
    let mut failing = Watcher { seen: Arc::clone(&seen), fail: true, ..Watcher::default() };
    let (observed, _) = selftest_on(&gpu(), &mut failing, &AtomicBool::new(false));
    assert_eq!(format!("{:?}", observed.results), format!("{:?}", alone.results));
    assert_eq!(observed.after, alone.after);
    // Every call it was told about failed, and each failure is kept, apart from the results.
    let calls = seen.lock().unwrap().len();
    assert!(calls > 8);
    assert_eq!(observed.observer_failures.len(), calls);
    assert!(observed.observer_failures[0].contains("storage is full"));
}

#[test]
fn a_change_the_driver_refuses_is_still_followed_by_its_restore() {
    let gpu = gpu();
    gpu.with_faults(|f| f.permission_denied = true);
    let seen = Arc::default();
    let mut watcher = Watcher { seen: Arc::clone(&seen), ..Watcher::default() };
    let (run, before) = selftest_on(&gpu, &mut watcher, &AtomicBool::new(false));
    // Each step's change is refused, and its restore is still attempted, before the next step.
    let writes = writes(&seen.lock().unwrap());
    assert_eq!(
        writes,
        [
            first_test(&gpu),
            Call::SetPowerLimit(before.power_limit.unwrap()),
            writes[2],
            Call::SetClockOffset(ClockDomain::Core, before.core_offset.unwrap()),
            writes[4],
            Call::SetClockOffset(ClockDomain::Memory, before.memory_offset.unwrap()),
            writes[6],
            Call::SetFansAuto,
        ]
    );
    assert_eq!(run.results.len(), 4);
    for result in &run.results {
        assert!(!result.passed(), "{result:?}");
        assert!(matches!(result.restore, Some(ref o) if !o.is_success()), "{result:?}");
    }
    assert_eq!(exit_code(&run, true), Some(FAILED));
}

#[test]
fn a_restore_that_fails_while_cancelling_and_observing_fail_is_attempted_and_reported() {
    let gpu = gpu();
    let (seen, cancel) = (Arc::default(), Arc::new(AtomicBool::new(false)));
    let test = first_test(&gpu);
    // At the first change: the observer fails, a cancel arrives, and the driver starts refusing
    // writes, so the restore that follows fails.
    let mut watcher = Watcher {
        seen: Arc::clone(&seen),
        fail: true,
        cancel_on: Some((test, Arc::clone(&cancel))),
        refuse_writes_on: Some((test, gpu.clone())),
        ..Watcher::default()
    };
    let (run, before) = selftest_on(&gpu, &mut watcher, &cancel);
    let restore = Call::SetPowerLimit(before.power_limit.unwrap());
    let seen = seen.lock().unwrap();
    assert_eq!(writes(&seen), [test, restore], "the restore was attempted, and nothing after it");
    assert!(seen.iter().any(
        |op| *op == Operation::SetPowerLimit(before.power_limit.unwrap(), Err(DeviceError::NoPermission))
    ));
    let [result] = run.results.as_slice() else { panic!("{:?}", run.results) };
    assert!(!result.passed());
    assert!(matches!(result.restore, Some(ref o) if !o.is_success()), "{:?}", result.restore);
    assert!(run.cancelled());
    assert!(!run.observer_failures.is_empty());
    assert_ne!(run.after.unwrap(), before, "the test setting is still applied, and that shows");
}

#[test]
fn an_observer_that_panics_on_a_change_or_its_restore_is_reported_and_restoring_goes_on() {
    let gpu = gpu();
    let restore = Call::SetPowerLimit(gpu.clone().tuning_state().unwrap().power_limit.unwrap());
    for panic_on in [first_test(&gpu), restore] {
        let gpu = self::gpu();
        let seen = Arc::default();
        let mut watcher = Watcher { seen: Arc::clone(&seen), panic_on: Some(panic_on), ..Watcher::default() };
        let (run, before) = selftest_on(&gpu, &mut watcher, &AtomicBool::new(false));
        assert!(run.results.iter().all(StepResult::passed), "{panic_on}: {:#?}", run.results);
        assert_eq!(run.after.unwrap(), before, "{panic_on}");
        let writes = writes(&seen.lock().unwrap());
        assert_eq!(writes.len(), 9, "{panic_on}: {writes:?}");
        assert_eq!(writes.iter().filter(|w| **w == panic_on).count(), 1, "{panic_on}: {writes:?}");
        assert_eq!(run.observer_failures.len(), 1, "{panic_on}");
        assert!(
            run.observer_failures[0].contains(&format!("the observer broke on {panic_on}")),
            "{:?}",
            run.observer_failures
        );
    }
}

/// A simulated GPU whose writes take a while, as a real driver's can.
#[derive(Debug)]
struct Slow(SimulatedGpu);

const WRITE_TAKES: Duration = Duration::from_millis(5);

impl GpuDevice for Slow {
    fn info(&self) -> &sol_core::device::DeviceInfo {
        self.0.info()
    }
    fn capabilities(&self) -> sol_core::backend::DeviceResult<sol_core::device::Capabilities> {
        self.0.capabilities()
    }
    fn telemetry(&self) -> sol_core::backend::DeviceResult<sol_core::device::Telemetry> {
        self.0.telemetry()
    }
    fn tuning_state(&self) -> sol_core::backend::DeviceResult<TuningState> {
        self.0.tuning_state()
    }
    fn fan_targets(&self) -> sol_core::backend::DeviceResult<Vec<Option<Percent>>> {
        self.0.fan_targets()
    }
    fn set_power_limit(&mut self, limit: Milliwatts) -> sol_core::backend::DeviceResult<()> {
        std::thread::sleep(WRITE_TAKES);
        self.0.set_power_limit(limit)
    }
    fn set_clock_offset(
        &mut self,
        domain: ClockDomain,
        offset: MhzOffset,
    ) -> sol_core::backend::DeviceResult<()> {
        std::thread::sleep(WRITE_TAKES);
        self.0.set_clock_offset(domain, offset)
    }
    fn set_fan_duty(&mut self, duty: Percent) -> sol_core::backend::DeviceResult<()> {
        std::thread::sleep(WRITE_TAKES);
        self.0.set_fan_duty(duty)
    }
    fn set_fans_auto(&mut self) -> sol_core::backend::DeviceResult<()> {
        std::thread::sleep(WRITE_TAKES);
        self.0.set_fans_auto()
    }
}

#[test]
fn the_observer_learns_when_each_call_started_and_how_long_it_took() {
    let (seen, timings) = (Arc::default(), Arc::default());
    let mut watcher =
        Watcher { seen: Arc::clone(&seen), timings: Arc::clone(&timings), ..Watcher::default() };
    selftest_on_device(&mut Slow(gpu()), &mut watcher, &AtomicBool::new(false));
    let (seen, timings) = (seen.lock().unwrap(), timings.lock().unwrap());
    assert_eq!(seen.len(), timings.len());
    assert!(writes(&seen).len() == 9);
    for (i, (operation, (started, took))) in seen.iter().zip(timings.iter()).enumerate() {
        // A write's time is the driver's: it starts before the call, not when the call returns.
        if !writes(std::slice::from_ref(operation)).is_empty() {
            assert!(*took >= WRITE_TAKES, "{operation:?} took {took:?}");
        }
        // Calls follow each other: each starts once the one before has returned.
        if let Some((next, _)) = timings.get(i + 1) {
            assert!(*next >= *started + *took, "{operation:?}");
        }
    }
}

#[test]
fn every_stop_key_lets_the_step_finish_and_the_later_ones_say_to_wait() {
    let cancel = AtomicBool::new(false);
    let first = stop_key_pressed(&cancel);
    assert!(cancel.load(Ordering::Relaxed));
    assert!(first.contains("stopping after the step under way"), "{first}");
    for _ in 0..2 {
        let later = stop_key_pressed(&cancel);
        assert!(cancel.load(Ordering::Relaxed));
        assert!(
            later.contains("wait for it") && later.contains("could leave a test setting applied"),
            "{later}"
        );
    }
}

/// The report `sol selftest` prints for `run`.
fn printed(gpu: &SimulatedGpu, run: &Run) -> String {
    let mut out = Vec::new();
    report(&mut out, gpu.info(), run).unwrap();
    String::from_utf8(out).unwrap()
}

#[test]
fn a_finished_run_reports_its_matrix_entries_and_succeeds() {
    let gpu = gpu();
    let (run, _) = selftest_on(&gpu, &mut Unobserved, &AtomicBool::new(false));
    let report = printed(&gpu, &run);
    assert!(report.contains("settings restored to original: yes"), "{report}");
    assert_eq!(report.matches("[[entry]]").count(), 3, "{report}");
    assert!(!report.contains("cancelled"), "{report}");
    assert_eq!(exit_code(&run, true), None);
}

#[test]
fn a_cancelled_run_reports_what_ran_and_no_matrix_entries() {
    let gpu = gpu();
    let cancel = Arc::new(AtomicBool::new(false));
    let mut watcher = Watcher {
        fail: true,
        cancel_on: Some((first_test(&gpu), Arc::clone(&cancel))),
        ..Watcher::default()
    };
    let (run, _) = selftest_on(&gpu, &mut watcher, &cancel);
    let report = printed(&gpu, &run);
    for line in [
        "PASS power_limit",
        "cancelled: 3 of 4 tests not run",
        "which changed no result: storage is full",
        "settings restored to original: yes",
        "No compatibility matrix entries: the selftest was cancelled",
    ] {
        assert!(report.contains(line), "missing {line:?} in:\n{report}");
    }
    assert!(!report.contains("[[entry]]") && !report.contains("clock_offset"), "{report}");
    assert_eq!(exit_code(&run, true), Some(CANCELLED));
}

#[test]
fn a_failed_restore_outranks_the_cancel_in_the_report_and_the_exit_code() {
    let gpu = gpu();
    let cancel = Arc::new(AtomicBool::new(false));
    let test = first_test(&gpu);
    let mut watcher = Watcher {
        cancel_on: Some((test, Arc::clone(&cancel))),
        refuse_writes_on: Some((test, gpu.clone())),
        ..Watcher::default()
    };
    let (run, _) = selftest_on(&gpu, &mut watcher, &cancel);
    let report = printed(&gpu, &run);
    for line in
        ["FAIL power_limit", "restore failed:", "cancelled: 3 of 4", "settings restored to original: NO"]
    {
        assert!(report.contains(line), "missing {line:?} in:\n{report}");
    }
    assert_eq!(exit_code(&run, true), Some(FAILED));
}

#[test]
fn settings_that_cant_be_read_afterwards_are_reported_unknown_and_fail() {
    let gpu = gpu();
    let (mut run, _) = selftest_on(&gpu, &mut Unobserved, &AtomicBool::new(false));
    run.after = Err(DeviceError::Lost);
    let report = printed(&gpu, &run);
    assert!(
        report.contains("settings restored to original: UNKNOWN (couldn't read them: device lost"),
        "{report}"
    );
    assert_eq!(exit_code(&run, true), Some(FAILED));
}

// Recording a selftest (#154).

/// A selftest recorded and seen at once: the recorder keeps each call, then the watcher sees it.
struct Tee<'a> {
    recorder: &'a mut SelftestRecorder,
    watcher: Watcher,
}

impl Observer for Tee<'_> {
    fn observe(&mut self, operation: &Operation, started: Instant, took: Duration) -> Result<(), String> {
        let recorded = self.recorder.observe(operation, started, took);
        self.watcher.observe(operation, started, took).and(recorded)
    }
}

/// A selftest of `dev` as `sol selftest` runs it, through `observer`, with `cancelled` asked
/// between steps.
fn run_on(dev: &mut dyn GpuDevice, observer: &mut dyn Observer, cancelled: &dyn Fn() -> bool) -> Run {
    test_gpu(&mut Observed::new(dev, observer), Duration::ZERO, cancelled).unwrap()
}

fn never() -> bool {
    false
}

/// What each step found, as the report prints it.
fn findings(run: &Run) -> Vec<String> {
    run.results.iter().map(|r| format!("{:?} {:?} {:?}", r.test, r.outcome, r.restore)).collect()
}

/// A store that refuses to save, as a full disk does.
struct DiskFull;

impl Store for DiskFull {
    fn save(self: Box<Self>, _: &[u8]) -> Result<()> {
        Err(std::io::Error::new(std::io::ErrorKind::StorageFull, "there is not enough space on the disk")
            .into())
    }
}

/// A store that keeps what it's given.
struct Kept(Arc<Mutex<Vec<u8>>>);

impl Store for Kept {
    fn save(self: Box<Self>, bytes: &[u8]) -> Result<()> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(())
    }
}

/// Replay `bytes` through the selftest's own steps, which must use every recorded call.
fn replayed(bytes: &[u8]) -> Run {
    let recording = SelftestRecording::from_json(bytes).unwrap();
    let replay = Replay::new(recording.script().unwrap());
    let mut backend = replay.backend();
    let mut devices = sol_core::Backend::devices(&mut backend).unwrap();
    let calls = std::cell::Cell::new(0);
    let stop_after = recording.summary().stop == SelftestStop::Interrupted;
    // A cancelled recording stops where the original did: after its first step.
    let cancelled = || {
        calls.set(calls.get() + 1);
        stop_after && calls.get() > 1
    };
    let run = run_on(devices[0].as_mut(), &mut Unobserved, &cancelled);
    replay.finish().unwrap();
    run
}

#[test]
fn a_recorded_selftest_makes_the_same_calls_and_replays_to_the_same_results() {
    let seen = Arc::default();
    let plain = run_on(&mut gpu(), &mut Watcher { seen: Arc::clone(&seen), ..Watcher::default() }, &never);

    let gpu = gpu();
    let mut recorder = SelftestRecorder::new(gpu.info(), Instant::now());
    let recorded_seen = Arc::default();
    let run = run_on(
        &mut gpu.clone(),
        &mut Tee {
            recorder: &mut recorder,
            watcher: Watcher { seen: Arc::clone(&recorded_seen), ..Watcher::default() },
        },
        &never,
    );
    assert_eq!(findings(&run), findings(&plain));
    let calls = |seen: &Arc<Mutex<Vec<Operation>>>| {
        seen.lock().unwrap().iter().map(Operation::call).collect::<Vec<_>>()
    };
    assert_eq!(calls(&recorded_seen), calls(&seen));

    let kept = Arc::default();
    assert_eq!(
        save(recorder, run.end(), Box::new(Kept(Arc::clone(&kept)))).unwrap(),
        Recorded { calls: calls(&seen).len(), stopped_short: false }
    );
    let bytes = kept.lock().unwrap().clone();
    let summary = SelftestRecording::from_json(&bytes).unwrap().summary();
    assert_eq!(
        (summary.stop, summary.calls, summary.writes.len()),
        (SelftestStop::Complete, calls(&seen).len(), 9)
    );
    assert_eq!(findings(&replayed(&bytes)), findings(&run));
    assert_eq!(exit_code(&run, true), None);
}

#[test]
fn an_ignored_write_is_recorded_as_the_driver_accepting_it_and_replays_as_not_enforced() {
    let gpu = gpu();
    gpu.with_faults(|f| f.ignore_power_writes = true);
    let mut recorder = SelftestRecorder::new(gpu.info(), Instant::now());
    let run = run_on(&mut gpu.clone(), &mut recorder, &never);
    assert!(!run.results[0].passed(), "{:?}", run.results[0]);
    let bytes = recorder.finish(run.end()).unwrap();
    let summary = SelftestRecording::from_json(&bytes).unwrap().summary();
    // The driver accepted the change: only the read-back after it shows it wasn't enforced.
    assert_eq!(summary.writes[0].outcome, Ok(()));
    assert_eq!(findings(&replayed(&bytes)), findings(&run));
}

#[test]
fn a_cancelled_selftest_is_recorded_up_to_its_restore_and_replays_the_same() {
    let gpu = gpu();
    let mut recorder = SelftestRecorder::new(gpu.info(), Instant::now());
    let asked = std::cell::Cell::new(0);
    let cancelled = || {
        asked.set(asked.get() + 1);
        asked.get() > 1
    };
    let run = run_on(&mut gpu.clone(), &mut recorder, &cancelled);
    assert_eq!((run.results.len(), run.not_run), (1, 3));
    let bytes = recorder.finish(run.end()).unwrap();
    let summary = SelftestRecording::from_json(&bytes).unwrap().summary();
    assert_eq!(summary.stop, SelftestStop::Interrupted);
    // The power limit's change and its restore are both in it.
    assert_eq!(summary.writes.len(), 2);
    assert_eq!(findings(&replayed(&bytes)), findings(&run));
}

#[test]
fn a_recording_that_cant_be_saved_hides_no_failed_restore() {
    let gpu = gpu();
    let test = first_test(&gpu);
    let seen = Arc::default();
    let mut recorder = SelftestRecorder::new(gpu.info(), Instant::now());
    let cancel = Arc::new(AtomicBool::new(false));
    let run = run_on(
        &mut gpu.clone(),
        &mut Tee {
            recorder: &mut recorder,
            watcher: Watcher {
                seen: Arc::clone(&seen),
                cancel_on: Some((test, Arc::clone(&cancel))),
                refuse_writes_on: Some((test, gpu.clone())),
                ..Watcher::default()
            },
        },
        &|| cancel.load(Ordering::Relaxed),
    );
    // The restore was attempted and failed, whatever happens to the recording.
    assert_eq!(writes(&seen.lock().unwrap()).len(), 2);
    assert!(matches!(run.results[0].restore, Some(ref o) if !o.is_success()));
    let error = save(recorder, run.end(), Box::new(DiskFull)).unwrap_err();
    assert!(format!("{error:#}").contains("not enough space"), "{error:#}");
    let report = printed(&gpu, &run);
    assert!(
        report.contains("restore failed:") && report.contains("settings restored to original: NO"),
        "{report}"
    );
    assert_eq!(exit_code(&run, false), Some(FAILED));
}

#[test]
fn a_lost_recording_of_a_passing_selftest_exits_with_its_own_code() {
    let gpu = gpu();
    let mut recorder = SelftestRecorder::new(gpu.info(), Instant::now());
    let run = run_on(&mut gpu.clone(), &mut recorder, &never);
    assert!(save(recorder, run.end(), Box::new(DiskFull)).is_err());
    assert_eq!(exit_code(&run, false), Some(NOT_RECORDED));
    // A cancel that only lost its recording still says the recording is missing.
    let mut cancelled = run;
    cancelled.not_run = 1;
    assert_eq!(exit_code(&cancelled, false), Some(NOT_RECORDED));
    assert_eq!(exit_code(&cancelled, true), Some(CANCELLED));
}

#[test]
fn a_full_recorder_refuses_every_call_and_changes_no_result() {
    let plain = run_on(&mut gpu(), &mut Unobserved, &never);
    let gpu = gpu();
    let mut recorder = SelftestRecorder::new(gpu.info(), Instant::now());
    let filler = Operation::TuningState(gpu.clone().tuning_state());
    for _ in 0..SELFTEST_CALLS {
        recorder.observe(&filler, Instant::now(), Duration::ZERO).unwrap();
    }
    let run = run_on(&mut gpu.clone(), &mut recorder, &never);
    assert_eq!(findings(&run), findings(&plain));
    assert_eq!(run.after, plain.after);
    // The selftest's own report doesn't hear of it: only what's said of the recording does.
    assert!(run.observer_failures.is_empty(), "{:?}", run.observer_failures);
    let kept = Arc::default();
    let recorded = save(recorder, run.end(), Box::new(Kept(Arc::clone(&kept)))).unwrap();
    assert_eq!(recorded, Recorded { calls: SELFTEST_CALLS, stopped_short: true });
    let bytes = kept.lock().unwrap().clone();
    assert_eq!(SelftestRecording::from_json(&bytes).unwrap().summary().stop, SelftestStop::SizeLimit);
}

#[test]
fn a_selftest_that_cant_read_its_gpu_still_saves_the_read_that_failed() {
    let gpu = gpu();
    gpu.with_faults(|f| f.device_lost = true);
    let kept = Arc::default();
    let store: Box<dyn Store> = Box::new(Kept(Arc::clone(&kept)));
    let (tested, saved) = test_and_record(&mut gpu.clone(), Some(store), Duration::ZERO, &never);
    assert!(matches!(tested, Err(DeviceError::Lost)), "{tested:?}");
    assert_eq!(saved.unwrap().unwrap(), Recorded { calls: 1, stopped_short: false });
    let bytes = kept.lock().unwrap().clone();
    let summary = SelftestRecording::from_json(&bytes).unwrap().summary();
    assert_eq!(summary.stop, SelftestStop::Aborted);
    assert_eq!((summary.calls, summary.writes.len(), summary.failed_reads.len()), (1, 0, 1));
}

#[test]
fn a_destination_is_reserved_fresh_and_never_replaces_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let taken = dir.path().join("taken.json");
    std::fs::write(&taken, "keep me").unwrap();
    let error = Destination::reserve(&taken).unwrap_err();
    assert!(format!("{error:#}").contains("already exists"), "{error:#}");

    // Reserved, then abandoned, it leaves nothing behind.
    let path = dir.path().join("selftest.json");
    drop(Destination::reserve(&path).unwrap());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);

    // A file made at the destination after it was reserved is never replaced.
    // The recording isn't lost either: it's kept beside it, under the name the error gives.
    let reserved = Destination::reserve(&path).unwrap();
    std::fs::write(&path, "someone else's").unwrap();
    let error = format!("{:#}", Box::new(reserved).save(b"{}").unwrap_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "someone else's");
    let others: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p != &taken && p != &path)
        .collect();
    assert_eq!(others.len(), 1, "{others:?}");
    assert_eq!(std::fs::read(&others[0]).unwrap(), b"{}");
    assert!(error.contains(&format!("the recording is kept as {}", others[0].display())), "{error}");

    let other = dir.path().join("other.json");
    Box::new(Destination::reserve(&other).unwrap()).save(b"{}").unwrap();
    assert_eq!(std::fs::read(&other).unwrap(), b"{}");
}

#[test]
fn a_recording_that_stopped_short_is_still_saved_so_a_passing_selftest_succeeds() {
    let stopped_short = Ok(Recorded { calls: SELFTEST_CALLS, stopped_short: true });
    assert!(tell_recorded(&stopped_short, Path::new("selftest.json")));
    let run = run_on(&mut gpu(), &mut Unobserved, &never);
    assert_eq!(exit_code(&run, true), None);
}

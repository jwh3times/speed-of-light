//! Timed read-only capture into numbered segments. Publish each segment only once its last
//! complete sample is on disk, and keep to a storage budget by discarding the oldest.
use anyhow::{Result, anyhow, bail, ensure};
use sol_core::{
    recording::{Due, Retention, SEGMENT_LIMIT as LIMIT, Stop, TimedCapture},
    sim::SimBackend,
};
use sol_service::backends;
use std::{
    collections::VecDeque,
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io,
    ops::Range,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempPath;

#[cfg(test)]
mod tests;

const MIB: u64 = 1024 * 1024;

#[derive(Debug, clap::Args)]
pub struct Options {
    /// New destination file. A recording past 32 MiB rotates into numbered segments beside it
    /// (`capture.json`, `capture.2.json`, ...). Existing files are never replaced.
    #[arg(long, short)]
    out: PathBuf,
    /// Sampling duration in whole seconds. Ctrl+C ends it early, keeping what was recorded.
    #[arg(long, default_value_t = 60, value_parser = clap::value_parser!(u64).range(1..))]
    duration: u64,
    /// Record until Ctrl+C, instead of for a duration.
    #[arg(long, conflicts_with = "duration")]
    continuous: bool,
    /// Keep the recording's segments within this many MiB by discarding the oldest. It must
    /// hold two full segments (64 MiB). Without it, every segment is kept.
    #[arg(long, value_name = "MIB", value_parser = clap::value_parser!(u64).range(1..))]
    max_storage_mib: Option<u64>,
    /// Milliseconds between polls.
    #[arg(long, default_value_t = 1000, value_parser = clap::value_parser!(u64).range(250..=5000))]
    interval_ms: u64,
    /// Use N simulated GPUs instead of hardware.
    #[arg(long, value_name="N", value_parser = clap::value_parser!(u32).range(1..))]
    simulate: Option<u32>,
    /// Generate a fixed number of simulated samples for fixtures, independent of wall time.
    #[arg(
        long,
        hide = true,
        requires = "simulate",
        conflicts_with_all = ["duration", "continuous", "interval_ms"]
    )]
    simulate_samples: Option<std::num::NonZeroUsize>,
    /// Rotate at this many bytes instead of 32 MiB, so tests can rotate a short capture.
    #[arg(
        long,
        hide = true,
        default_value_t = LIMIT as u64,
        value_parser = clap::value_parser!(u64).range(4096..=LIMIT as u64)
    )]
    segment_bytes: u64,
}

pub fn run(options: Options) -> Result<()> {
    let path = &options.out;
    let limit = usize::try_from(options.segment_bytes)?;
    let budget = options.max_storage_mib.map(|mib| budget_bytes(mib, limit)).transpose()?;
    // Any segment's name: one left from an earlier capture would stop this one when reached,
    // and one a budget left would be reached however many segments it is past the first.
    if let Some(taken) = taken_segment(path)? {
        if is_partial(&taken) {
            bail!(
                "{} is left from an earlier capture that stopped before finishing it: recover its \
                 samples with `sol recording recover {} --out <new file>`, or move it away",
                taken.display(),
                shell_word(&taken)
            );
        }
        bail!("{} already exists", taken.display());
    }
    let mut storage = Files::new(path);
    let mut capture = TimedCapture::default();
    if let Some(n) = options.simulate {
        // Even the metadata and first poll of a simulated GPU require over 1 KiB.
        ensure!(n as usize <= LIMIT / 1024, "simulated GPU count exceeds the 32 MiB recording limit");
        capture.open("simulated", || Ok(Box::new(SimBackend::new(backends::simulated(n, 0.0, false)))));
    } else {
        for &(name, open) in backends::HARDWARE {
            capture.open(name, open);
        }
    }
    let (stop, stopped) = mpsc::channel();
    listen_for_stop(stop)?;
    let clock = Wall { start: Instant::now(), stop: stopped };
    let poll = capture_polls(&options, &clock);
    let named = |kept: Range<usize>| SegmentNames { path, kept };
    let outcome = match record(&mut capture, &mut storage, limit, budget, poll) {
        Ok(outcome) => outcome,
        Err(Failure { failed, error, kept, partial }) => {
            let kept = if kept.is_empty() {
                "no segment was completed".to_owned()
            } else {
                format!("the completed segments are kept: {}", named(kept).summary())
            };
            let finished = matches!(failed, Failed::Publishing(_));
            let failed = match failed {
                Failed::Writing(n) => {
                    format!("storage failed while writing {}", segment_path(path, n).display())
                }
                Failed::Publishing(n) => {
                    format!("storage failed while publishing {}", segment_path(path, n).display())
                }
                Failed::Discarding(n) => format!(
                    "storage failed while deleting {} to stay within the storage budget",
                    segment_path(path, n).display()
                ),
                Failed::Capturing(n) => {
                    format!("capture failed while encoding {}", segment_path(path, n).display())
                }
            };
            let partial = partial.map_or_else(String::new, |n| {
                let partial = partial_path(&segment_path(path, n));
                let named = shell_word(&partial);
                if finished {
                    format!(
                        "; segment {n} was finished, and is kept whole as {}: check it with `sol \
                         recording validate {named}`, then give it a name of its own",
                        partial.display()
                    )
                } else {
                    format!(
                        "; what segment {n} held so far is in {}: recover its samples with `sol \
                         recording recover {named} --out <new file>`",
                        partial.display()
                    )
                }
            });
            bail!("recording stopped: {failed} ({error}); {kept}{partial}");
        }
    };
    let saved = named(outcome.kept.clone());
    match outcome.stop {
        Stop::SizeLimit => bail!(
            "recording stopped: one sample of every GPU doesn't fit in a {limit}-byte segment; \
             complete samples saved in {}",
            saved.summary()
        ),
        Stop::Interrupted => eprintln!("recording interrupted; saved {saved}"),
        // Only `sol recording recover` ends a segment recovered.
        Stop::Complete | Stop::Rotated | Stop::Recovered => {}
    }
    if outcome.kept.len() > 1 {
        eprintln!(
            "recorded {} segments: check them together with `sol recording validate {saved}`",
            outcome.kept.len()
        );
    }
    Ok(())
}

/// A storage budget in bytes, refused unless it holds two full segments: then a completed
/// segment is always kept while the next one is written.
fn budget_bytes(mib: u64, limit: usize) -> Result<u64> {
    let least = 2 * limit as u64;
    let bytes = mib.checked_mul(MIB).ok_or_else(|| anyhow!("--max-storage-mib {mib} is too large"))?;
    let segment = if limit as u64 % MIB == 0 {
        format!("{} MiB", limit as u64 / MIB)
    } else {
        format!("{limit} bytes")
    };
    ensure!(
        bytes >= least,
        "--max-storage-mib {mib} can't be used: it must hold two full segments of {segment}, so at \
         least {} MiB",
        least.div_ceil(MIB)
    );
    Ok(bytes)
}

/// The first file named as a segment of the recording `first` begins, if any: left from an
/// earlier capture, it would stop this one.
fn taken_segment(first: &Path) -> io::Result<Option<PathBuf>> {
    if first.try_exists()? {
        return Ok(Some(first.to_owned()));
    }
    let (Some(stem), extension) = (first.file_stem().and_then(|s| s.to_str()), first.extension()) else {
        return Ok(None);
    };
    let extension = match extension {
        Some(extension) => match extension.to_str() {
            Some(extension) => format!(".{extension}"),
            None => return Ok(None),
        },
        None => String::new(),
    };
    let entries = match fs::read_dir(Files::new(first).parent) {
        Ok(entries) => entries,
        // Then nothing is there, and creating the first segment says why it can't be.
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let whole = first.file_name().and_then(|n| n.to_str());
    for entry in entries {
        let name = entry?.file_name();
        let unfinished = name.to_str().and_then(|name| name.strip_suffix(PARTIAL));
        if unfinished.is_some() && unfinished == whole {
            return Ok(Some(first.with_file_name(name)));
        }
        let number = unfinished
            .or_else(|| name.to_str())
            .and_then(|name| name.strip_prefix(stem)?.strip_prefix('.')?.strip_suffix(extension.as_str()));
        if number.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
            return Ok(Some(first.with_file_name(name)));
        }
    }
    Ok(None)
}

/// Send on `stop` at Ctrl+C or Ctrl+Break, which no longer end the process. A second one ends
/// it at once, so a capture stuck in a driver call can still be stopped.
fn listen_for_stop(stop: Sender<()>) -> Result<()> {
    crate::signals::on_stop_keys(move || asked(&stop))
}

/// Ask capture to stop, the first time; the second time, stop at once. Says whether capture is
/// still listening.
fn asked(stop: &Sender<()>) -> bool {
    static ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if ASKED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        eprintln!(
            "stopped at once; the segment being written is left unfinished, as a `.partial` file \
             beside it: recover its samples with `sol recording recover`"
        );
        std::process::exit(130);
    }
    eprintln!("stopping after this sample; press Ctrl+C again to stop at once, leaving it unfinished");
    stop.send(()).is_ok()
}

/// Where segments are kept: files beside the destination, or memory in tests.
trait Storage {
    type Segment: io::Write + Durable;
    /// Begin segment `n` as its partial file, never replacing anything.
    fn create(&mut self, n: usize) -> io::Result<Self::Segment>;
    /// Publish segment `n` under its name, never replacing anything, and return its size.
    fn publish(&mut self, segment: Self::Segment, n: usize) -> io::Result<u64>;
    /// Give up on segment `n`, unfinished: its partial file is kept for recovery when it holds
    /// anything. Says whether it was kept.
    fn abandon(&mut self, segment: Self::Segment, n: usize) -> bool;
    /// Delete published segment `n`.
    fn discard(&mut self, n: usize) -> io::Result<()>;
    /// What segment `n` is called.
    fn name(&self, n: usize) -> PathBuf;
}

struct Files {
    first: PathBuf,
    parent: PathBuf,
}

impl Files {
    fn new(first: &Path) -> Self {
        let parent = first.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        Self { first: first.to_owned(), parent: parent.to_owned() }
    }
}

impl Storage for Files {
    type Segment = File;

    fn create(&mut self, n: usize) -> io::Result<File> {
        OpenOptions::new().write(true).create_new(true).open(partial_path(&self.name(n)))
    }

    fn publish(&mut self, segment: File, n: usize) -> io::Result<u64> {
        segment.sync_all()?;
        let size = segment.metadata()?.len();
        drop(segment);
        // Renamed without replacing anything. One that can't be is kept, for recovery: the
        // guard the rename needs never deletes it, whatever happens.
        let mut partial = TempPath::try_from_path(partial_path(&self.name(n)))?;
        partial.disable_cleanup(true);
        partial.persist_noclobber(self.name(n)).map_err(|e| e.error)?;
        Ok(size)
    }

    fn abandon(&mut self, segment: File, n: usize) -> bool {
        let empty = segment.metadata().is_ok_and(|m| m.len() == 0);
        // What it holds is all there is to recover: get it to the disk, if the disk still takes it.
        let _synced = segment.sync_data();
        drop(segment);
        // Nothing to recover from one that holds nothing, and it would stop the next capture.
        !(empty && fs::remove_file(partial_path(&self.name(n))).is_ok())
    }

    fn discard(&mut self, n: usize) -> io::Result<()> {
        fs::remove_file(self.name(n))
    }

    fn name(&self, n: usize) -> PathBuf {
        segment_path(&self.first, n)
    }
}

/// How a capture ended, and the segments it kept, in order.
#[derive(Debug)]
struct Outcome {
    stop: Stop,
    kept: Range<usize>,
}

/// Capture stopped early. The completed segments are kept, and so is the one being written,
/// unfinished, when it holds anything.
#[derive(Debug)]
struct Failure {
    failed: Failed,
    error: io::Error,
    kept: Range<usize>,
    /// The segment whose partial file was kept.
    partial: Option<usize>,
}

/// What failed, and on which segment.
#[derive(Debug, PartialEq, Eq)]
enum Failed {
    /// Storage refused to create or write it.
    Writing(usize),
    /// Storage refused to publish it, finished, under its name.
    Publishing(usize),
    /// Storage refused to delete it, to keep to the budget.
    Discarding(usize),
    /// Capture couldn't encode it.
    Capturing(usize),
}

/// Notes whether storage refused a write, to tell its failure from capture's own.
struct Tracked<W> {
    inner: W,
    refused: bool,
}

impl<W: io::Write + Durable> io::Write for Tracked<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.inner.write(buf).inspect_err(|_| self.refused = true)
    }
    /// Capture flushes after the header and after each sample: each is synced then, before the
    /// next is read. A read that hangs, as one can just before a driver reset or a system crash,
    /// leaves nothing written unsynced.
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush().inspect_err(|_| self.refused = true)?;
        self.inner.sync().inspect_err(|_| self.refused = true)
    }
}

/// A segment that can be made to survive a system crash.
trait Durable {
    fn sync(&mut self) -> io::Result<()>;
}

impl Durable for File {
    fn sync(&mut self) -> io::Result<()> {
        self.sync_data()
    }
}

/// Capture segment after segment until the schedule ends it. With a budget, before each
/// segment the oldest completed ones are discarded until the rest and one full segment fit,
/// and the segment records how many were.
fn record<S: Storage>(
    capture: &mut TimedCapture,
    storage: &mut S,
    limit: usize,
    budget: Option<u64>,
    mut poll: impl FnMut() -> Due,
) -> Result<Outcome, Failure> {
    // Kept segments are consecutive. Only rolling retention needs their individual sizes.
    let mut sizes = VecDeque::new();
    let mut bytes = 0_u64;
    let mut first = 1;
    for n in 1.. {
        let failed = |first, failed, error| Failure { failed, error, kept: first..n, partial: None };
        if let Some(budget) = budget {
            // Two full segments fit the budget, so the newest completed one is always kept.
            while sizes.len() > 1 && bytes > budget.saturating_sub(limit as u64) {
                let name = storage.name(first);
                match storage.discard(first) {
                    Ok(()) => eprintln!("discarded {} to stay within the storage budget", name.display()),
                    // Moved away, as to be shared: it no longer counts against the budget.
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        eprintln!(
                            "{} was already gone, so it no longer counts against the budget",
                            name.display()
                        )
                    }
                    Err(error) => return Err(failed(first, Failed::Discarding(first), error)),
                }
                bytes -= sizes[0];
                sizes.pop_front();
                first += 1;
            }
            capture
                .set_retention(Some(Retention { max_storage_bytes: budget, discarded: (first - 1) as u32 }));
        }
        let inner = storage.create(n).map_err(|error| failed(first, Failed::Writing(n), error))?;
        let mut segment = Tracked { inner, refused: false };
        let stop = match capture.write_segment(&mut segment, limit, &mut poll) {
            Ok(stop) => stop,
            Err(error) => {
                let what = if segment.refused { Failed::Writing(n) } else { Failed::Capturing(n) };
                let partial = storage.abandon(segment.inner, n).then_some(n);
                return Err(Failure { partial, ..failed(first, what, error) });
            }
        };
        let size = storage.publish(segment.inner, n).map_err(|error| Failure {
            // A segment written in full but not published stays, as its partial file.
            partial: Some(n),
            ..failed(first, Failed::Publishing(n), error)
        })?;
        eprintln!("wrote {}", storage.name(n).display());
        if stop != Stop::Rotated {
            return Ok(Outcome { stop, kept: first..n + 1 });
        }
        if budget.is_some() {
            sizes.push_back(size);
            bytes += size;
        }
    }
    unreachable!("segments are numbered without end")
}

/// Stream the suggested command without collecting the paths of an entire capture.
struct SegmentNames<'a> {
    path: &'a Path,
    kept: Range<usize>,
}

impl SegmentNames<'_> {
    /// Errors are built in memory, so describe a run by its endpoints.
    fn summary(&self) -> String {
        if self.kept.len() <= 1 {
            return self.to_string();
        }
        let name = |n| shell_word(&segment_path(self.path, n));
        format!("{} through {}", name(self.kept.start), name(self.kept.end - 1))
    }
}

impl std::fmt::Display for SegmentNames<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for n in self.kept.clone() {
            if n != self.kept.start {
                f.write_str(" ")?;
            }
            f.write_str(&shell_word(&segment_path(self.path, n)))?;
        }
        Ok(())
    }
}

/// Quote a path containing spaces in a suggested command.
fn shell_word(path: &Path) -> String {
    let p = path.display().to_string();
    if p.contains(char::is_whitespace) { format!("\"{p}\"") } else { p }
}

/// What an unfinished segment's file adds to the segment's name.
const PARTIAL: &str = ".partial";

/// Where segment `path` is written until it's finished.
fn partial_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(PARTIAL);
    PathBuf::from(name)
}

fn is_partial(path: &Path) -> bool {
    path.to_str().is_some_and(|p| p.ends_with(PARTIAL))
}

/// Segment 1 is the destination given; segment `n` gets `.n` before its extension.
fn segment_path(first: &Path, n: usize) -> PathBuf {
    if n == 1 {
        return first.to_owned();
    }
    let mut name = first.file_stem().map(OsString::from).unwrap_or_default();
    name.push(format!(".{n}"));
    if let Some(extension) = first.extension() {
        name.push(".");
        name.push(extension);
    }
    first.with_file_name(name)
}

trait Clock {
    fn elapsed(&self) -> Duration;
    /// Wait up to `wait`, or until capture is asked to stop. Says whether it was.
    fn wait(&self, wait: Duration) -> bool;
}

/// The wall clock, and the channel Ctrl+C sends on.
struct Wall {
    start: Instant,
    stop: Receiver<()>,
}

impl Clock for Wall {
    fn elapsed(&self) -> Duration {
        self.start.elapsed()
    }
    fn wait(&self, wait: Duration) -> bool {
        match self.stop.recv_timeout(wait) {
            Ok(()) => true,
            Err(RecvTimeoutError::Timeout) => false,
            // Nothing can ask any more, so this is a plain wait.
            Err(RecvTimeoutError::Disconnected) => {
                thread::sleep(wait);
                false
            }
        }
    }
}

fn capture_polls(options: &Options, clock: &impl Clock) -> impl FnMut() -> Due {
    let duration = (!options.continuous).then(|| Duration::from_secs(options.duration));
    let mut scheduled = polls(duration, Duration::from_millis(options.interval_ms), clock);
    let mut fixed = options.simulate_samples.map(|n| samples(n.get()));
    move || match &mut fixed {
        None => scheduled(),
        Some(_) if clock.wait(Duration::ZERO) => Due::Interrupted,
        Some(next) => next(),
    }
}

/// `n` polls, then the end.
fn samples(mut n: usize) -> impl FnMut() -> Due {
    move || {
        if n == 0 {
            return Due::Complete;
        }
        n -= 1;
        Due::Sample
    }
}

// Sample immediately, then on the original grid. An exact deadline is still due. Without a
// duration, sample until asked to stop. Relative durations avoid adding an arbitrarily long
// user duration to an Instant.
fn polls(duration: Option<Duration>, interval: Duration, clock: &impl Clock) -> impl FnMut() -> Due {
    let mut origin = None;
    let mut next = Duration::ZERO;
    move || {
        let now = clock.elapsed();
        let start = *origin.get_or_insert(now);
        let elapsed = now - start;
        if elapsed > next {
            let late = (elapsed.as_nanos() % interval.as_nanos()) as u64;
            next = elapsed.saturating_add(if late == 0 {
                Duration::ZERO
            } else {
                interval - Duration::from_nanos(late)
            });
        }
        let until = duration.map_or(next, |duration| next.min(duration));
        // A request already waiting is seen even when the next poll is due now.
        if clock.wait(until.saturating_sub(elapsed)) {
            return Due::Interrupted;
        }
        next = next.saturating_add(interval);
        match duration {
            Some(duration) if clock.elapsed() - start >= duration => Due::Complete,
            _ => Due::Sample,
        }
    }
}

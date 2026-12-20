//! Timed read-only capture into numbered segments. Publish each segment only once its last
//! complete sample is on disk, and keep to a storage budget by discarding the oldest.
use anyhow::{Context, Result, anyhow, bail, ensure};
use sol_core::{
    recording::{Due, Retention, SEGMENT_LIMIT as LIMIT, Stop, TimedCapture},
    sim::SimBackend,
};
use sol_service::backends;
use std::{
    collections::VecDeque,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;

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
    let budget = options.max_storage_mib.map(|mib| budget(mib, limit)).transpose()?;
    // Segment 2's name too: one left from an earlier capture would stop this one at rotation.
    for taken in [path.to_owned(), segment_path(path, 2)] {
        ensure!(!taken.try_exists()?, "{} already exists", taken.display());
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
    let duration = (!options.continuous).then(|| Duration::from_secs(options.duration));
    let poll = polls(duration, Duration::from_millis(options.interval_ms), &clock);
    let named =
        |kept: &[usize]| shell_words(&kept.iter().map(|&n| segment_path(path, n)).collect::<Vec<_>>());
    let outcome = match record(&mut capture, &mut storage, limit, budget, poll) {
        Ok(outcome) => outcome,
        Err(Failure { segment, error, kept }) => {
            let kept = if kept.is_empty() {
                "no segment was completed".to_owned()
            } else {
                format!("the completed segments are kept: {}", named(&kept))
            };
            bail!(
                "recording stopped: storage failed while writing {} ({error}); {kept}",
                segment_path(path, segment).display()
            );
        }
    };
    let saved = named(&outcome.kept);
    match outcome.stop {
        Stop::SizeLimit => bail!(
            "recording stopped: one sample of every GPU doesn't fit in a {limit}-byte segment; \
             complete samples saved in {saved}"
        ),
        Stop::Interrupted => eprintln!("recording interrupted; saved {saved}"),
        Stop::Complete | Stop::Rotated => {}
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
fn budget(mib: u64, limit: usize) -> Result<u64> {
    let least = 2 * limit as u64;
    let bytes = mib.checked_mul(MIB).filter(|&bytes| bytes >= least).ok_or_else(|| {
        anyhow!(
            "--max-storage-mib {mib} can't be used: it must hold two full {limit}-byte segments, so \
             at least {} MiB",
            least.div_ceil(MIB)
        )
    })?;
    Ok(bytes)
}

/// Send on `stop` at Ctrl+C or Ctrl+Break, which no longer end the process.
fn listen_for_stop(stop: Sender<()>) -> Result<()> {
    #[cfg(windows)]
    {
        use tokio::signal::windows::{ctrl_break, ctrl_c};
        // Each listener is registered once made, before capture starts.
        let (mut c, mut b) =
            (ctrl_c().context("listening for Ctrl+C")?, ctrl_break().context("listening for Ctrl+Break")?);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = c.recv() => {}
                    _ = b.recv() => {}
                }
                if stop.send(()).is_err() {
                    break;
                }
            }
        });
    }
    #[cfg(not(windows))]
    tokio::spawn(async move { while tokio::signal::ctrl_c().await.is_ok() && stop.send(()).is_ok() {} });
    Ok(())
}

/// Where segments are kept: files beside the destination, or memory in tests.
trait Storage {
    type Segment: io::Write;
    /// Begin a segment, not yet published.
    fn create(&mut self) -> io::Result<Self::Segment>;
    /// Publish segment `n` under its name, never replacing anything, and return its size.
    fn publish(&mut self, segment: Self::Segment, n: usize) -> io::Result<u64>;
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
    type Segment = NamedTempFile;

    fn create(&mut self) -> io::Result<NamedTempFile> {
        NamedTempFile::new_in(&self.parent)
    }

    fn publish(&mut self, segment: NamedTempFile, n: usize) -> io::Result<u64> {
        segment.as_file().sync_all()?;
        // A segment that can't be published is deleted with its temporary file.
        let file = segment.persist_noclobber(self.name(n)).map_err(|e| e.error)?;
        Ok(file.metadata()?.len())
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
    kept: Vec<usize>,
}

/// Storage refused a write, a publish or a delete. The segment being written is dropped; the
/// completed ones are kept.
#[derive(Debug)]
struct Failure {
    segment: usize,
    error: io::Error,
    kept: Vec<usize>,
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
    let mut held: VecDeque<(usize, u64)> = VecDeque::new();
    let mut discarded = 0;
    for n in 1.. {
        let failed = |held: &VecDeque<(usize, u64)>, error| Failure {
            segment: n,
            error,
            kept: held.iter().map(|&(n, _)| n).collect(),
        };
        if let Some(budget) = budget {
            // Two full segments fit the budget, so the newest completed one is always kept.
            while held.len() > 1 && held.iter().map(|&(_, size)| size).sum::<u64>() + limit as u64 > budget {
                let (oldest, _) = held[0];
                storage.discard(oldest).map_err(|error| failed(&held, error))?;
                eprintln!("discarded {} to stay within the storage budget", storage.name(oldest).display());
                held.pop_front();
                discarded += 1;
            }
            capture.set_retention(Some(Retention { max_storage_bytes: budget, discarded }));
        }
        let mut segment = storage.create().map_err(|error| failed(&held, error))?;
        let stop =
            capture.write_segment(&mut segment, limit, &mut poll).map_err(|error| failed(&held, error))?;
        let size = storage.publish(segment, n).map_err(|error| failed(&held, error))?;
        eprintln!("wrote {}", storage.name(n).display());
        held.push_back((n, size));
        if stop != Stop::Rotated {
            return Ok(Outcome { stop, kept: held.into_iter().map(|(n, _)| n).collect() });
        }
    }
    unreachable!("segments are numbered without end")
}

/// Paths as they'd be typed in a shell, quoted where they hold a space.
fn shell_words(paths: &[PathBuf]) -> String {
    let word = |p: &PathBuf| {
        let p = p.display().to_string();
        if p.contains(char::is_whitespace) { format!("\"{p}\"") } else { p }
    };
    paths.iter().map(word).collect::<Vec<_>>().join(" ")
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

//! Timed read-only capture into numbered segments. Publish each segment only once its last
//! complete sample is on disk.
use anyhow::{Context, Result, bail, ensure};
use sol_core::{
    recording::{SEGMENT_LIMIT as LIMIT, Stop, TimedCapture},
    sim::SimBackend,
};
use sol_service::backends;
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;

#[cfg(test)]
mod tests;

#[derive(Debug, clap::Args)]
pub struct Options {
    /// New destination file. A recording past 32 MiB rotates into numbered segments beside it
    /// (`capture.json`, `capture.2.json`, ...). Existing files are never replaced.
    #[arg(long, short)]
    out: PathBuf,
    /// Sampling duration in whole seconds.
    #[arg(long, default_value_t = 60, value_parser = clap::value_parser!(u64).range(1..))]
    duration: u64,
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
    // Segment 2's name too: one left from an earlier capture would stop this one at rotation.
    for taken in [path.to_owned(), segment_path(path, 2)] {
        ensure!(!taken.try_exists()?, "{} already exists", taken.display());
    }
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let temporary = || NamedTempFile::new_in(parent).context("creating temporary recording");
    let mut file = temporary()?;
    let limit = usize::try_from(options.segment_bytes)?;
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
    let clock = Instant::now();
    let mut poll =
        polls(Duration::from_secs(options.duration), Duration::from_millis(options.interval_ms), &clock);
    let mut written = Vec::new();
    loop {
        let target = segment_path(path, written.len() + 1);
        let stop = capture.write_segment(&mut file, limit, &mut poll)?;
        file.as_file().sync_all()?;
        file.persist_noclobber(&target).with_context(|| {
            let mut message = format!("publishing {}", target.display());
            if !written.is_empty() {
                message.push_str(&format!("; the segments before it are kept: {}", shell_words(&written)));
            }
            message
        })?;
        eprintln!("wrote {}", target.display());
        written.push(target);
        match stop {
            Stop::Rotated => file = temporary()?,
            Stop::Complete | Stop::Interrupted => break,
            Stop::SizeLimit => bail!(
                "recording stopped: one sample of every GPU doesn't fit in a {limit}-byte segment; \
                 complete samples saved in {}",
                shell_words(&written)
            ),
        }
    }
    if written.len() > 1 {
        eprintln!(
            "recorded {} segments: check them together with `sol recording validate {}`",
            written.len(),
            shell_words(&written)
        );
    }
    Ok(())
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
    fn sleep(&self, wait: Duration);
}

impl Clock for Instant {
    fn elapsed(&self) -> Duration {
        Instant::elapsed(self)
    }
    fn sleep(&self, wait: Duration) {
        thread::sleep(wait);
    }
}

// Sample immediately, then on the original grid. An exact deadline is still due.
// Relative durations avoid adding an arbitrarily long user duration to an Instant.
fn polls(duration: Duration, interval: Duration, clock: &impl Clock) -> impl FnMut() -> bool {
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
        clock.sleep(next.min(duration).saturating_sub(elapsed));
        next = next.saturating_add(interval);
        clock.elapsed() - start < duration
    }
}

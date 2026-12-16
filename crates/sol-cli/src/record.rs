//! Timed read-only capture. Publish only after the last complete sample is on disk.
use anyhow::{Context, Result, ensure};
use sol_core::{recording::TimedCapture, sim::SimBackend};
use sol_service::backends;
use std::{
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;

const LIMIT: usize = 32 * 1024 * 1024;

#[cfg(test)]
mod tests;

#[derive(Debug, clap::Args)]
pub struct Options {
    /// New destination file. Existing files are never replaced.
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
}

pub fn run(options: Options) -> Result<()> {
    let path = &options.out;
    ensure!(!path.try_exists()?, "{} already exists", path.display());
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut file = NamedTempFile::new_in(parent).context("creating temporary recording")?;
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
    let complete = capture.write_to(
        &mut file,
        LIMIT,
        polls(
            Duration::from_secs(options.duration),
            Duration::from_millis(options.interval_ms),
            &Instant::now(),
        ),
    )?;
    file.as_file().sync_all()?;
    file.persist_noclobber(path).with_context(|| format!("publishing {}", path.display()))?;
    ensure!(complete, "recording stopped at the 32 MiB limit; complete samples saved in {}", path.display());
    eprintln!("wrote {}", path.display());
    Ok(())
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

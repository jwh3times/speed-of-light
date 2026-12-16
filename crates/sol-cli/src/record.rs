//! Timed read-only capture. Publish only after the last complete sample is on disk.
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use sol_core::{
    recording::{RECORDING_SCHEMA, TimedCapture},
    sim::SimBackend,
};
use sol_service::backends;
use std::{
    io::Write,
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
    let complete = write_recording(
        &mut file,
        capture.backends(),
        || capture.sample(),
        Duration::from_secs(options.duration),
        Duration::from_millis(options.interval_ms),
        LIMIT,
        &Instant::now(),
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

fn write_recording<S: Serialize>(
    out: &mut impl Write,
    backends: impl Serialize,
    mut sample: impl FnMut() -> S,
    duration: Duration,
    interval: Duration,
    limit: usize,
    clock: &impl Clock,
) -> Result<bool> {
    const FINISHED: &str = "\n  ],\n  \"stop\": \"complete\"\n}\n";
    const FULL: &str = "\n  ],\n  \"stop\": \"size_limit\"\n}\n";
    let header = format!(
        "{{\n  \"recording_schema\": {RECORDING_SCHEMA},\n  \"backends\": {},\n  \"samples\": [",
        serde_json::to_string_pretty(&backends)?.replace('\n', "\n  ")
    );
    let mut remaining =
        limit.checked_sub(header.len() + FULL.len()).context("discovery exceeds the recording size limit")?;
    out.write_all(header.as_bytes())?;
    let mut separator = "\n    ";
    while clock.elapsed() < duration {
        let frame = serde_json::to_string_pretty(&sample())?.replace('\n', "\n    ");
        let needed = separator.len() + frame.len();
        if needed > remaining {
            out.write_all(FULL.as_bytes())?;
            return Ok(false);
        }
        out.write_all(separator.as_bytes())?;
        out.write_all(frame.as_bytes())?;
        remaining -= needed;
        separator = ",\n    ";
        let elapsed = clock.elapsed();
        // Stay on the original grid even if a driver call took several intervals.
        let wait = interval - Duration::from_nanos((elapsed.as_nanos() % interval.as_nanos()) as u64);
        clock.sleep(wait.min(duration.saturating_sub(elapsed)));
    }
    out.write_all(FINISHED.as_bytes())?;
    Ok(true)
}

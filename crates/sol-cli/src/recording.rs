//! `sol recording`: check a recording before sharing it, or before trusting one.
use anyhow::{Context, Result, anyhow, ensure};
use sol_core::recording::{Origin, ReadSummary, Recording, SEGMENT_LIMIT, SEGMENT_LIMIT_MIB, Stop, Summary};
use std::{fmt::Write, fs::File, io::Read, path::Path, time::Duration};

/// What a matching checksum shows, and what it can't.
const INTEGRITY: &str = "The SHA-256 checksum matches, so the file is intact since it was written. \
Anyone can recompute a checksum: it shows the file wasn't damaged or mixed up, not who made it.";

#[derive(Debug, clap::Subcommand)]
pub enum Command {
    /// Summarise a recording's hardware, origin, timing and completeness (checks it first).
    Inspect { file: std::path::PathBuf },
    /// Check a recording's schema, checksum, size, references, timings and redaction.
    Validate { file: std::path::PathBuf },
}

pub fn run(command: Command) -> Result<()> {
    match command {
        Command::Inspect { file } => {
            print!("{}", inspect(&read(&file)?.summary()));
        }
        Command::Validate { file } => {
            let summary = read(&file)?.summary();
            println!(
                "{}: valid recording, schema {}, {} samples, {}.\n{INTEGRITY}",
                file.display(),
                summary.schema,
                summary.samples,
                stop(summary.stop)
            );
        }
    }
    Ok(())
}

/// Read at most one segment's worth: a larger file is refused before it is parsed.
fn read(path: &Path) -> Result<Recording> {
    let open = || format!("reading {}", path.display());
    let file = File::open(path).with_context(open)?;
    let size = file.metadata().with_context(open)?.len();
    ensure!(
        size <= SEGMENT_LIMIT as u64,
        "{} is {size} bytes, over the {SEGMENT_LIMIT_MIB} MiB limit for one recording segment",
        path.display()
    );
    let mut bytes = Vec::new();
    file.take(SEGMENT_LIMIT as u64 + 1).read_to_end(&mut bytes).with_context(open)?;
    Recording::from_json(&bytes).map_err(|invalid| {
        let mut message = format!("{} isn't a valid recording:", path.display());
        for problem in &invalid.problems {
            message.push_str("\n  - ");
            message.push_str(problem);
        }
        anyhow!(message)
    })
}

fn stop(stop: Stop) -> String {
    match stop {
        Stop::Complete => "complete".into(),
        Stop::SizeLimit => {
            format!("stopped at the {SEGMENT_LIMIT_MIB} MiB limit, so later samples are missing")
        }
    }
}

fn duration(d: Duration) -> String {
    let ms = d.as_secs_f64() * 1000.0;
    if ms >= 1000.0 { format!("{:.3} s", ms / 1000.0) } else { format!("{ms:.3} ms") }
}

fn reads(read: &ReadSummary) -> String {
    let mut parts = Vec::new();
    if read.ok > 0 {
        parts.push(format!("{} read", read.ok));
    }
    parts.extend(read.failures.iter().map(|(why, n)| format!("{n} {why}")));
    if parts.is_empty() {
        parts.push("none".into());
    }
    format!("{}: {}", read.operation, parts.join(", "))
}

fn inspect(s: &Summary) -> String {
    let mut out = String::new();
    let origin = match s.origin {
        Origin::Simulated => "simulated GPUs",
        Origin::Hardware => "hardware",
    };
    // Writing to a String can't fail.
    let _ = writeln!(out, "Recording: schema {}, {origin}, {}", s.schema, stop(s.stop));
    let _ = write!(out, "Samples: {} over {}", s.samples, duration(s.span));
    if let Some(polls) = s.polls {
        let _ = write!(
            out,
            ", every {} on average (longest gap {})",
            duration(polls.mean),
            duration(polls.longest)
        );
    }
    out.push('\n');
    if let Some(slow) = &s.slowest {
        let _ = writeln!(out, "Slowest call: {}, {}", slow.call, duration(slow.duration));
    }
    out.push_str("Backends:\n");
    for b in &s.backends {
        let state = match (&b.initialization, &b.discovery) {
            (Err(why), _) => format!("didn't start ({why})"),
            (Ok(()), Some(Ok(1))) => "started, discovered 1 GPU".into(),
            (Ok(()), Some(Ok(n))) => format!("started, discovered {n} GPUs"),
            (Ok(()), Some(Err(why))) => format!("started, discovery failed ({why})"),
            (Ok(()), None) => "started".into(),
        };
        let _ = writeln!(out, "  {}: {state}", b.name);
    }
    if !s.gpus.is_empty() {
        out.push_str("GPUs:\n");
    }
    for (n, gpu) in s.gpus.iter().enumerate() {
        let unknown = |v: &Option<String>| v.clone().unwrap_or_else(|| "unknown".into());
        let _ = writeln!(out, "  GPU {} {} (backend {}, vendor {})", n + 1, gpu.id, gpu.backend, gpu.vendor);
        let _ = writeln!(
            out,
            "    {}, architecture {}, driver {}, VBIOS {}",
            gpu.name,
            unknown(&gpu.architecture),
            unknown(&gpu.driver_version),
            unknown(&gpu.vbios_version)
        );
        let capabilities = match gpu.capabilities {
            Ok(()) => "read".to_owned(),
            Err(why) => why.to_owned(),
        };
        let _ = writeln!(out, "    capabilities: {capabilities}");
        let _ = writeln!(out, "    {}", gpu.reads.iter().map(reads).collect::<Vec<_>>().join("; "));
    }
    let _ = writeln!(out, "{INTEGRITY}");
    out
}

//! `sol recording`: check a recording before sharing it, or before trusting one.
use anyhow::{Context as _, Result, anyhow, ensure};
use sol_core::recording::{
    Context, Origin, ReadSummary, Recording, Rest, Retention, SEGMENT_LIMIT, SEGMENT_LIMIT_MIB,
    SELFTEST_CALLS, SelftestRecording, SelftestStop, SelftestSummary, Sequence, Stop, Summarizer, Summary,
    is_selftest,
};
use std::{
    fmt::Write,
    fs::File,
    io::{Read, Write as _},
    path::{Path, PathBuf},
    time::Duration,
};

/// What a matching checksum shows, and what it can't.
const INTEGRITY: &str = "The SHA-256 checksum matches, so the file is intact since it was written. \
Anyone can recompute a checksum: it shows the file wasn't damaged or mixed up, not who made it.";

/// What a sequence's links add.
const LINKS: &str = "Each segment links to the checksum of the one before it, so none is missing \
between the first and the last.";

#[derive(Debug, clap::Subcommand)]
pub enum Command {
    /// Copy whole polls from timed segments into a new standalone fixture.
    Extract {
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// First elapsed second to include.
        #[arg(long)]
        from: u64,
        /// First elapsed second to exclude.
        #[arg(long)]
        to: u64,
        #[arg(long, short)]
        out: PathBuf,
    },
    /// Summarise a recording's hardware, origin, timing and completeness (checks it first).
    /// Give every segment of a rotated recording to summarise them as one.
    Inspect {
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// Check a recording's schema, checksum, size, references, timings and redaction. Given
    /// several segments, also check that they are consecutive segments of one recording.
    Validate {
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// Copy the complete samples of an unfinished segment, the `.partial` file `sol record`
    /// leaves when it stops before finishing one, into a new segment marked recovered. The
    /// partial file is left as it is.
    Recover {
        partial: PathBuf,
        /// New file for the recovered segment. Existing files are never replaced.
        #[arg(long, short)]
        out: PathBuf,
    },
}

pub fn run(command: Command) -> Result<()> {
    match command {
        Command::Extract { files, from, to, out } => {
            let mut extractor = sol_core::recording::Extractor::new(from..to)?;
            visit(&files, read, |segment| Ok(extractor.add(segment)?))?;
            publish(&out, &extractor.finish()?)?;
        }
        Command::Inspect { files } => {
            if let Some(s) = selftest(&files)? {
                print!("{}", inspect_selftest(&s));
                return Ok(());
            }
            print!("{}", inspect(&summary(&files)?));
        }
        Command::Validate { files } => {
            if let Some(s) = selftest(&files)? {
                println!(
                    "{}: valid selftest recording {}, schema {}, {} calls, {}.",
                    files[0].display(),
                    s.recording_id,
                    s.schema,
                    s.calls,
                    selftest_stop(s.stop)
                );
                println!("{INTEGRITY}");
                return Ok(());
            }
            let s = summary(&files)?;
            let name = match files.as_slice() {
                [file] => file.display().to_string(),
                files => format!("{} files", files.len()),
            };
            println!(
                "{name}: valid recording {}, {}, schema {}, {}, {}.",
                s.recording_id,
                segments(&s),
                s.schema,
                samples(s.samples),
                stop(s.stop)
            );
            if !s.whole() {
                println!("{}", part(&s));
            }
            if files.len() > 1 {
                println!("{LINKS}");
            }
            println!("{INTEGRITY}");
        }
        Command::Recover { partial, out } => recover(&partial, &out)?,
    }
    Ok(())
}

/// Recover `partial` into a new file at `out`, saying what was kept and what was left out.
fn recover(partial: &Path, out: &Path) -> Result<()> {
    ensure!(!out.try_exists()?, "{} already exists", out.display());
    let bytes = read_bytes(partial)?;
    let recovered = Recording::recover(&bytes).map_err(|invalid| {
        let refused =
            listing(&format!("nothing could be recovered from {}:", partial.display()), &invalid.problems);
        anyhow!(
            "{refused}\n{} is left as it was. If nothing in it can be recovered, delete it or move it away \
             before recording to that name again.",
            partial.display()
        )
    })?;
    publish(out, &recovered.json)?;

    let s = recovered.recording.summary();
    println!(
        "{}: recovered {} of recording {}, {}, from {}.",
        out.display(),
        samples(recovered.samples),
        s.recording_id,
        segments(&s),
        partial.display()
    );
    match &recovered.rest {
        Rest::Nothing => println!("Capture stopped between samples, so nothing it wrote was left out."),
        Rest::Damaged { bytes } => println!(
            "The {bytes} bytes after sample {} aren't a sample, and capture stopping couldn't have left them: \
             the file is damaged there, and nothing from there on was copied.",
            recovered.samples
        ),
        Rest::Torn { bytes } => {
            println!(
                "The last {bytes} bytes weren't a complete sample, as when capture stops while writing one, and were left out."
            );
        }
        Rest::Refused { bytes, problems } => println!(
            "{}",
            listing(
                &format!(
                    "Sample {} and what follows it, {bytes} bytes, failed the checks every recording must pass, \
                     and were left out:",
                    recovered.samples + 1
                ),
                problems
            )
        ),
    }
    println!("{}", part(&s));
    println!("{} is left as it was.", partial.display());
    Ok(())
}

/// One segment on its own, or several checked as consecutive segments of one recording. A
/// long run of segments is read twice, holding one at a time: each is checked and its link
/// kept, then the links are checked together, and the segments are read again in order to
/// summarise them.
fn summary(files: &[PathBuf]) -> Result<Summary> {
    summarize(files, read)
}

/// [`summary`], reading each file with `read`.
fn summarize(files: &[PathBuf], read: impl FnMut(&Path) -> Result<Recording>) -> Result<Summary> {
    let mut summarizer = Summarizer::default();
    visit(files, read, |segment| {
        summarizer.add(&segment);
        Ok(())
    })?;
    summarizer.finish().ok_or_else(|| anyhow!("there are no segments to check"))
}

fn visit(
    files: &[PathBuf],
    mut read: impl FnMut(&Path) -> Result<Recording>,
    mut accept: impl FnMut(Recording) -> Result<()>,
) -> Result<()> {
    if let [file] = files {
        return accept(read(file)?);
    }
    let links =
        files.iter().map(|f| Ok((f.display().to_string(), read(f)?.link()))).collect::<Result<Vec<_>>>()?;
    let order = Sequence::order(&links).map_err(|invalid| {
        listing("these files aren't one recording's consecutive segments:", &invalid.problems)
    })?;
    for i in order {
        let segment = read(&files[i])?;
        ensure!(
            segment.link().sha256() == links[i].1.sha256(),
            "{} changed while it was being checked",
            files[i].display()
        );
        accept(segment)?;
    }
    Ok(())
}

fn publish(out: &Path, json: &str) -> Result<()> {
    let parent = out.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let write = || format!("writing {}", out.display());
    let mut file = tempfile::NamedTempFile::new_in(parent).with_context(write)?;
    file.write_all(json.as_bytes()).with_context(write)?;
    file.as_file().sync_all().with_context(write)?;
    file.persist_noclobber(out).map_err(|e| e.error).with_context(write)?;
    Ok(())
}

#[cfg(test)]
mod tests;

/// An error that lists each problem under its heading.
fn listing(heading: &str, problems: &[String]) -> anyhow::Error {
    let mut message = heading.to_owned();
    for problem in problems {
        message.push_str("\n  - ");
        message.push_str(problem);
    }
    anyhow!(message)
}

/// Read at most one segment's worth: a larger file is refused before it is parsed.
fn read(path: &Path) -> Result<Recording> {
    let bytes = read_bytes(path)?;
    Recording::from_json(&bytes).map_err(|invalid| {
        listing(&format!("{} isn't a valid recording:", path.display()), &invalid.problems)
    })
}

/// A file of at most one segment's size.
fn read_bytes(path: &Path) -> Result<Vec<u8>> {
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
    Ok(bytes)
}

/// The segment numbers held: `3`, or `2 to 5`.
fn numbers(s: &Summary) -> String {
    let (first, last) = (s.segments.start(), s.segments.end());
    if first == last { first.to_string() } else { format!("{first} to {last}") }
}

fn segments(s: &Summary) -> String {
    let plural = if s.segments.start() == s.segments.end() { "" } else { "s" };
    format!("segment{plural} {}", numbers(s))
}

fn samples(n: usize) -> String {
    if n == 1 { "1 sample".into() } else { format!("{n} samples") }
}

/// What a recording that isn't whole leaves out, so a part is never taken for the whole run.
fn part(s: &Summary) -> String {
    if let Some(range) = &s.selection {
        return format!(
            "Fixture selection [{}, {}) seconds from the source recording.",
            range.start, range.end
        );
    }
    let mut missing = Vec::new();
    let earlier = match *s.segments.start() {
        1 => None,
        2 => Some(("segment 1".to_owned(), "isn't", "was")),
        3 => Some(("segments 1 and 2".to_owned(), "aren't", "were")),
        n => Some((format!("segments 1 to {}", n - 1), "aren't", "were")),
    };
    if let Some((earlier, isnt, was)) = earlier {
        missing.push(match &s.retention {
            Some(r) if s.discarded_prefix() => {
                format!(
                    "{earlier} {was} discarded by rolling retention, to stay within {}",
                    storage_budget(r)
                )
            }
            _ => format!("{earlier} {isnt} here"),
        });
    }
    if s.stop == Stop::Recovered {
        missing.push("its end was lost when capture stopped before finishing its last segment".into());
    }
    if s.stop == Stop::Rotated {
        missing.push(format!(
            "it continues in segment {}, which isn't here",
            s.segments.end().saturating_add(1)
        ));
    }
    format!("This is part of a recording, not all of it: {}.", missing.join(", and "))
}

/// A storage budget as given to `sol record --max-storage-mib`.
fn storage_budget(r: &Retention) -> String {
    const MIB: u64 = 1024 * 1024;
    let bytes = r.max_storage_bytes;
    if bytes % MIB == 0 {
        format!("a {} MiB storage budget", bytes / MIB)
    } else {
        format!("a storage budget of {bytes} bytes")
    }
}

fn stop(stop: Stop) -> String {
    match stop {
        Stop::Complete => "complete".into(),
        Stop::Interrupted => "interrupted: stopped early, as by Ctrl+C".into(),
        Stop::Rotated => "rotated into the next segment".into(),
        Stop::SizeLimit => {
            "stopped because one sample didn't fit in a segment, so later samples are missing".into()
        }
        Stop::Recovered => "recovered: capture stopped before finishing this segment, and these are the \
                            complete samples it had written; what came after them is lost"
            .into(),
    }
}

/// The summary of `files` when they are one selftest recording, which stands alone. A selftest
/// recording among several files is refused when they're read as segments.
fn selftest(files: &[PathBuf]) -> Result<Option<SelftestSummary>> {
    let [path] = files else { return Ok(None) };
    let bytes = read_bytes(path)?;
    if !is_selftest(&bytes) {
        return Ok(None);
    }
    let recording = SelftestRecording::from_json(&bytes).map_err(|invalid| {
        listing(&format!("{} isn't a valid selftest recording:", path.display()), &invalid.problems)
    })?;
    Ok(Some(recording.summary()))
}

fn selftest_stop(stop: SelftestStop) -> String {
    match stop {
        SelftestStop::Complete => "complete".into(),
        SelftestStop::Interrupted => {
            "interrupted: the selftest was cancelled, as by Ctrl+C, once the step under way was put back"
                .into()
        }
        SelftestStop::SizeLimit => format!(
            "stopped short: it holds its most, {SELFTEST_CALLS} calls, so the selftest's later calls aren't in it"
        ),
        SelftestStop::Aborted => "aborted: the selftest stopped before its first step, because reading the \
                                  GPU failed; it changed nothing, and the failed read is its last call"
            .into(),
    }
}

fn inspect_selftest(s: &SelftestSummary) -> String {
    let mut out = String::new();
    let origin = match s.origin {
        Origin::Simulated => "simulated GPUs",
        Origin::Hardware => "hardware",
    };
    let unknown = |v: &Option<String>| v.clone().unwrap_or_else(|| "unknown".into());
    // Writing to a String can't fail.
    let _ = writeln!(
        out,
        "Selftest recording {}: schema {}, {origin}, {}",
        s.recording_id,
        s.schema,
        selftest_stop(s.stop)
    );
    let _ = writeln!(out, "GPU: {} (backend {}, vendor {})", s.name, s.backend, s.vendor);
    let _ = writeln!(
        out,
        "  architecture {}, driver {}, VBIOS {}",
        unknown(&s.architecture),
        unknown(&s.driver_version),
        unknown(&s.vbios_version)
    );
    let _ = writeln!(out, "Calls: {} over {}", s.calls, duration(s.span));
    out.push_str("Changes:\n");
    if s.writes.is_empty() {
        out.push_str("  none\n");
    }
    for w in &s.writes {
        let outcome = match w.outcome {
            Ok(()) => "accepted".to_owned(),
            Err(why) => format!("refused ({why})"),
        };
        let _ = writeln!(out, "  {}: {outcome}, {}", w.call, duration(w.took));
    }
    if s.failed_reads.is_empty() {
        out.push_str("Failed reads: none\n");
    } else {
        out.push_str("Failed reads:\n");
        for (call, why) in &s.failed_reads {
            let _ = writeln!(out, "  {call}: {why}");
        }
    }
    out.push_str(
        "A change the driver accepted can still not take: the read-back after it, in the selftest's \
         report, says whether it did.\n",
    );
    let _ = writeln!(out, "{INTEGRITY}");
    out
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
    let _ = writeln!(out, "Recording {}: schema {}, {origin}, {}", s.recording_id, s.schema, stop(s.stop));
    let whole = if s.whole() { " (the whole recording)" } else { "" };
    let _ = writeln!(out, "Segments: {}{whole}", numbers(s));
    if !s.whole() {
        let _ = writeln!(out, "{}", part(s));
    }
    if let Some(r) = &s.retention {
        let oldest = match r.discarded {
            0 => "none of its segments discarded yet".to_owned(),
            1 => "its oldest segment discarded".to_owned(),
            n => format!("its {n} oldest segments discarded"),
        };
        let _ = writeln!(out, "Rolling retention: kept within {}, with {oldest}", storage_budget(r));
    }
    let _ = write!(out, "Samples: {} over {}", s.samples, duration(s.span));
    if s.starts_at > Duration::ZERO {
        let _ = write!(out, " from {} into the recording", duration(s.starts_at));
    }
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
    out.push_str(match s.context {
        Context::Observed => "Backends:\n",
        Context::Inherited => "Backends (inherited from segment 1, not observed here):\n",
    });
    for b in &s.backends {
        let state = match (&b.initialization, &b.discovery) {
            (Err(why), _) => format!("didn't start ({why})"),
            (Ok(()), Some(Ok(1))) => "started, discovered 1 GPU".into(),
            (Ok(()), Some(Ok(n))) => format!("started, discovered {n} GPUs"),
            (Ok(()), Some(Err(why))) => format!("started, discovery failed ({why})"),
            (Ok(()), None) => "started".into(),
        };
        let again = match b.rediscoveries.len() {
            0 => String::new(),
            n => {
                let failed = b.rediscoveries.iter().filter(|r| r.is_err()).count();
                let times = if n == 1 { "once".to_owned() } else { format!("{n} times") };
                format!("; after a GPU was lost, discovery ran again {times}, {failed} failed")
            }
        };
        let _ = writeln!(out, "  {}: {state}{again}", b.name);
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

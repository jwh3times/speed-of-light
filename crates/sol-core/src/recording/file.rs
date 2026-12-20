//! Reading a timed recording file. A file is untrusted input: it may be damaged, edited or
//! made by hand, so nothing reads it before it has been checked here.

use super::{
    SIMULATED,
    replay::{Operation, Script, ScriptError},
    v1::{self, Failure, Observation, RuntimeFailure},
};
use crate::{BackendError, Vendor};
use std::{fmt, ops::RangeInclusive, time::Duration};

/// The most a single recording segment may hold, in MiB and in bytes.
pub const SEGMENT_LIMIT_MIB: usize = 32;
pub const SEGMENT_LIMIT: usize = SEGMENT_LIMIT_MIB * 1024 * 1024;

/// Capture starts its clock as it opens the first backend, so the first call starts within
/// moments of zero. Later than this, the file may hold an absolute time.
const FIRST_CALL_WITHIN: Duration = Duration::from_secs(60);

/// Past this many, a damaged file's problems are counted rather than listed.
const MOST_PROBLEMS: usize = 20;

/// A timed recording that passed every check.
#[derive(Debug)]
pub struct Recording(v1::Timed);

/// Why a file is not a recording this build can read. Each problem names where it is (a line
/// and column, a sample, a GPU) and never repeats text from the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invalid {
    pub problems: Vec<String>,
}

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.problems.join("\n"))
    }
}

impl std::error::Error for Invalid {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// Capture ran for as long as it was asked to.
    Complete,
    /// The next sample would have taken the segment past its limit, so it opens the next
    /// segment.
    Rotated,
    /// A sample didn't fit, and wouldn't have fitted an empty segment either, so capture
    /// stopped.
    SizeLimit,
}

impl From<v1::Stop> for Stop {
    fn from(stop: v1::Stop) -> Self {
        match stop {
            v1::Stop::Complete => Self::Complete,
            v1::Stop::Rotated => Self::Rotated,
            v1::Stop::SizeLimit => Self::SizeLimit,
        }
    }
}

/// Where a segment's discovery comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Context {
    /// Observed in this segment: it's segment 1.
    Observed,
    /// Copied from segment 1, so the segment can be read on its own. It isn't a fresh
    /// observation, and replay serves it only as context.
    Inherited,
}

impl From<v1::Context> for Context {
    fn from(context: v1::Context) -> Self {
        match context {
            v1::Context::Observed => Self::Observed,
            v1::Context::Inherited => Self::Inherited,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Simulated,
    Hardware,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    pub schema: u32,
    pub recording_id: String,
    /// The first and last segment held: one segment's number twice, or a sequence's ends.
    pub segments: RangeInclusive<u32>,
    /// Where the first segment held got its discovery.
    pub context: Context,
    pub origin: Origin,
    /// How the last segment held ended.
    pub stop: Stop,
    pub samples: usize,
    /// Where on the recording's timeline what's held begins: zero from segment 1, else its
    /// first sample.
    pub starts_at: Duration,
    /// From `starts_at` to the end of the last call.
    pub span: Duration,
    /// Between the starts of consecutive samples, when there are at least two.
    pub polls: Option<Polls>,
    pub slowest: Option<SlowCall>,
    pub backends: Vec<BackendSummary>,
    pub gpus: Vec<GpuSummary>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Polls {
    pub mean: Duration,
    pub longest: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlowCall {
    pub call: String,
    pub duration: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendSummary {
    pub name: String,
    pub initialization: Result<(), &'static str>,
    /// `None` when initialization failed, so discovery never ran.
    pub discovery: Option<Result<usize, &'static str>>,
    /// Each time discovery ran again after one of its GPUs was lost, in order: how many GPUs
    /// it listed, or why it failed.
    pub rediscoveries: Vec<Result<usize, &'static str>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuSummary {
    pub id: String,
    pub backend: String,
    pub vendor: Vendor,
    pub name: String,
    pub architecture: Option<String>,
    pub driver_version: Option<String>,
    pub vbios_version: Option<String>,
    pub capabilities: Result<(), &'static str>,
    pub reads: Vec<ReadSummary>,
}

/// How one kind of read fared across every sample.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadSummary {
    pub operation: &'static str,
    pub ok: usize,
    /// Each failure category with its count, most frequent first.
    pub failures: Vec<(&'static str, usize)>,
}

impl Recording {
    /// Check a timed recording as `sol record` writes it.
    pub fn from_json(bytes: &[u8]) -> Result<Self, Invalid> {
        let refuse = |problem: String| Err(Invalid { problems: vec![problem] });
        if bytes.len() > SEGMENT_LIMIT {
            return refuse(format!(
                "the file is {} bytes, over the {SEGMENT_LIMIT_MIB} MiB ({SEGMENT_LIMIT} bytes) limit for one \
                 segment",
                bytes.len()
            ));
        }
        if bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
            return refuse("the file isn't a JSON object, so it isn't a recording `sol record` wrote".into());
        }
        // Read the schema first, so a newer file is named as such rather than as unknown fields.
        #[derive(serde::Deserialize)]
        struct Probe {
            recording_schema: Option<serde::de::IgnoredAny>,
            sha256: Option<serde::de::IgnoredAny>,
            recording_id: Option<serde::de::IgnoredAny>,
        }
        #[derive(serde::Deserialize)]
        struct Schema {
            recording_schema: u64,
        }
        let (sealed, segmented) = match serde_json::from_slice::<Probe>(bytes) {
            Err(e) => return refuse(json_problem(&e)),
            Ok(Probe { recording_schema: None, .. }) => {
                return refuse(
                    "there's no `recording_schema` field, so this isn't a recording `sol record` wrote"
                        .into(),
                );
            }
            Ok(Probe { sha256, recording_id, .. }) => (sha256.is_some(), recording_id.is_some()),
        };
        match serde_json::from_slice::<Schema>(bytes) {
            Err(e) => return refuse(json_problem(&e)),
            Ok(Schema { recording_schema: s }) if s != u64::from(v1::SCHEMA) => {
                return refuse(format!(
                    "unsupported recording schema {s}: this build of sol reads schema {}",
                    v1::SCHEMA
                ));
            }
            Ok(_) => {}
        }
        if !sealed {
            return refuse(
                "there's no `sha256` checksum, so sol v0.15 or v0.16 wrote it, before recordings were \
                 sealed: record it again with this version"
                    .into(),
            );
        }
        if !segmented {
            return refuse(
                "there's no `recording_id`, so sol v0.17 wrote it, before recordings were split into \
                 segments: record it again with this version"
                    .into(),
            );
        }
        if samples_are_bare_lists(bytes) {
            return refuse(
                "each sample is a bare list of readings, so sol v0.18 wrote it, before recordings \
                 held discovery run again after a GPU is lost: record it again with this version"
                    .into(),
            );
        }
        let doc: v1::Timed =
            serde_json::from_slice(bytes).map_err(|e| Invalid { problems: vec![json_problem(&e)] })?;
        let mut problems = Vec::new();
        check_checksum(&doc, &mut problems);
        check_segment(&doc, &mut problems);
        check_references(&doc, &mut problems);
        check_timings(&doc, &mut problems);
        check_privacy(&doc, &mut problems);
        if problems.len() > MOST_PROBLEMS {
            let more = problems.len() - MOST_PROBLEMS;
            problems.truncate(MOST_PROBLEMS);
            problems.push(format!("and {more} more problems"));
        }
        if problems.is_empty() { Ok(Self(doc)) } else { Err(Invalid { problems }) }
    }

    pub fn summary(&self) -> Summary {
        summarize(&self.0, &[])
    }

    /// Replay this segment: one script for each backend that discovered, so each can stand in
    /// for that backend. From segment 1 a script answers discovery, each GPU's capabilities and
    /// every sample. From a later segment, discovery and capabilities are inherited: they're
    /// answered as optional context, and the script requires only this segment's samples
    /// (`Script::select`).
    pub fn scripts(&self) -> Result<Vec<BackendScript>, ScriptError> {
        scripts(&self.0, &[])
    }
}

/// A [`Script`] that stands in for one of a recording's backends.
#[derive(Debug, Clone)]
pub struct BackendScript {
    /// The backend's label, from [`super::BACKEND_LABELS`].
    pub backend: String,
    pub script: Script,
}

/// Segments of one recording, each checked as a [`Recording`], that follow one another with no
/// segment missing between them. It needn't start at segment 1 or reach the last segment:
/// [`Summary::whole`] says whether it does.
#[derive(Debug)]
pub struct Sequence {
    first: Recording,
    later: Vec<Recording>,
}

impl Sequence {
    /// Check that segments, given in any order, are consecutive segments of one recording.
    /// Each comes with the name problems call it by, such as its path.
    pub fn new(segments: Vec<(String, Recording)>) -> Result<Self, Invalid> {
        let mut problems = Vec::new();
        let Some((first_name, first)) = segments.first() else {
            return Err(Invalid { problems: vec!["there are no segments to check".into()] });
        };
        // What discovery found, compared as written. One that can't be written matches nothing.
        let same_discovery = |a: &v1::Timed, b: &v1::Timed| {
            matches!(
                (serde_json::to_string(&a.backends), serde_json::to_string(&b.backends)),
                (Ok(a), Ok(b)) if a == b
            )
        };
        for (name, segment) in &segments[1..] {
            if segment.0.recording_id != first.0.recording_id {
                problems.push(format!("{name} is from a different recording than {first_name}"));
            } else if !same_discovery(&segment.0, &first.0) {
                problems.push(format!(
                    "{name} names the same recording as {first_name}, but not the same backends and GPUs"
                ));
            }
        }
        let mut segments = segments;
        segments.sort_by_key(|(_, r)| r.0.segment);
        for pair in segments.windows(2) {
            let [(a_name, a), (b_name, b)] = pair else { continue };
            let (a_n, b_n) = (a.0.segment, b.0.segment);
            let named = |name: &str, n: u32| format!("{name} (segment {n})");
            if a_n == b_n {
                problems.push(format!("{a_name} and {b_name} are both segment {a_n}"));
                continue;
            }
            if b_n > a_n + 1 {
                let missing = if b_n == a_n + 2 {
                    format!("segment {} is", a_n + 1)
                } else {
                    format!("segments {} to {} are", a_n + 1, b_n - 1)
                };
                problems.push(format!(
                    "{missing} missing between {} and {}",
                    named(a_name, a_n),
                    named(b_name, b_n)
                ));
                continue;
            }
            if a.0.stop != v1::Stop::Rotated {
                problems.push(format!(
                    "{} ended without rotating, but {} continues it",
                    named(a_name, a_n),
                    named(b_name, b_n)
                ));
            }
            if b.0.previous_sha256.as_deref() != Some(a.0.sha256.as_str()) {
                problems.push(format!(
                    "{} doesn't link to the checksum of {}",
                    named(b_name, b_n),
                    named(a_name, a_n)
                ));
            }
            if first_own_start(&b.0).is_some_and(|start| start < last_end(&a.0)) {
                problems.push(format!("{} starts before {} ended", named(b_name, b_n), named(a_name, a_n)));
            }
        }
        let mut segments = segments.into_iter().map(|(_, r)| r);
        match (problems.is_empty(), segments.next()) {
            (true, Some(first)) => Ok(Self { first, later: segments.collect() }),
            _ => Err(Invalid { problems }),
        }
    }

    pub fn summary(&self) -> Summary {
        let (first, later) = self.split();
        summarize(first, &later)
    }

    /// Replay the sequence across its segment boundaries, as [`Recording::scripts`] replays
    /// one segment: from segment 1 everything is answered, and from a later segment discovery
    /// is context and the script holds the samples from that segment on.
    pub fn scripts(&self) -> Result<Vec<BackendScript>, ScriptError> {
        let (first, later) = self.split();
        scripts(first, &later)
    }

    fn split(&self) -> (&v1::Timed, Vec<&v1::Timed>) {
        (&self.first.0, self.later.iter().map(|r| &r.0).collect())
    }
}

impl Summary {
    /// Whether this is a whole recording: it starts at segment 1, and its last segment ended
    /// rather than rotating into one that isn't here.
    pub fn whole(&self) -> bool {
        *self.segments.start() == 1 && self.stop != Stop::Rotated
    }
}

/// The first call a segment made itself: its discovery in segment 1, else its first sample.
fn first_own_start(doc: &v1::Timed) -> Option<u64> {
    match doc.context {
        v1::Context::Observed => doc.backends.first().map(|b| b.initialization.start_ns),
        v1::Context::Inherited => doc.samples.first().and_then(poll_start),
    }
}

/// Whether the first sample is a bare list of readings, as sol v0.18 wrote samples. A file whose
/// samples can't be read even that far gets the full parse's account of why.
fn samples_are_bare_lists(bytes: &[u8]) -> bool {
    #[derive(serde::Deserialize)]
    struct Samples {
        samples: Option<Vec<Shape>>,
    }
    /// What a sample is, without holding more than one at a time.
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum Shape {
        List(#[allow(dead_code)] Vec<serde::de::IgnoredAny>),
        Other(#[allow(dead_code)] serde::de::IgnoredAny),
    }
    let samples = serde_json::from_slice::<Samples>(bytes).ok().and_then(|s| s.samples);
    matches!(samples.as_deref(), Some([Shape::List(_), ..]))
}

/// When a poll's first call started: its first discovery run again, else its first reading.
fn poll_start(poll: &v1::Poll) -> Option<u64> {
    let rediscovery = poll.rediscoveries.first().map(|r| r.discovery.start_ns);
    rediscovery.or_else(|| poll.readings.first().map(|r| r.telemetry.start_ns))
}

/// Summarise consecutive segments of one recording, already checked.
fn summarize(first: &v1::Timed, later: &[&v1::Timed]) -> Summary {
    let last = later.last().copied().unwrap_or(first);
    let docs = || std::iter::once(first).chain(later.iter().copied());
    let observed = first.context == v1::Context::Observed;
    let mut calls: Vec<(String, u64)> = Vec::new();
    let mut gpus = Vec::new();
    let mut backends = Vec::new();
    for backend in &first.backends {
        // An inherited call was made in segment 1, not in what's held here.
        if observed {
            calls.push((format!("{} initialization", backend.name), backend.initialization.duration_ns));
            if let Some(d) = &backend.discovery {
                calls.push((format!("{} discovery", backend.name), d.duration_ns));
            }
        }
        backends.push(BackendSummary {
            name: backend.name.clone(),
            initialization: backend.initialization.value.map_err(RuntimeFailure::describe),
            discovery: backend.discovery.as_ref().map(|d| d.value.map_err(RuntimeFailure::describe)),
            rediscoveries: Vec::new(),
        });
        for card in &backend.devices {
            let info = &card.info.value;
            let n = gpus.len() + 1;
            if observed {
                calls.push((format!("GPU {n} info"), card.info.duration_ns));
                calls.push((format!("GPU {n} capabilities"), card.capabilities.duration_ns));
            }
            gpus.push(GpuSummary {
                id: info.id.clone(),
                backend: backend.name.clone(),
                vendor: info.vendor,
                name: info.name.clone(),
                architecture: info.architecture.clone(),
                driver_version: info.driver_version.clone(),
                vbios_version: info.vbios_version.clone(),
                capabilities: card.capabilities.value.as_ref().map(|_| ()).map_err(|f| f.describe()),
                reads: Vec::new(),
            });
        }
    }
    let samples = || docs().flat_map(|doc| &doc.samples);
    let frames = || samples().map(|poll| &poll.readings);
    for retry in samples().flat_map(|poll| &poll.rediscoveries) {
        // Validation names a backend that discovered, so it's summarised.
        let Some(backend) = backends.iter_mut().find(|b| b.name == retry.backend) else { continue };
        let d = &retry.discovery;
        backend.rediscoveries.push(d.value.as_ref().map(Vec::len).map_err(|f| f.describe()));
        calls.push((format!("{} discovery run again", retry.backend), d.duration_ns));
        for card in &retry.refreshed {
            calls.push((format!("{} refreshed GPU info", retry.backend), card.info.duration_ns));
            calls.push((
                format!("{} refreshed GPU capabilities", retry.backend),
                card.capabilities.duration_ns,
            ));
        }
    }
    let mut tallies = vec![[Tally::default(), Tally::default(), Tally::default()]; gpus.len()];
    for frame in frames() {
        for reading in frame {
            let Some(n) = gpus.iter().position(|g| g.id == reading.id) else { continue };
            let label = |op: &str| format!("GPU {} {op}", n + 1);
            tallies[n][0].add(&reading.telemetry.value);
            tallies[n][1].add(&reading.tuning_state.value);
            tallies[n][2].add(&reading.fan_targets.value);
            calls.push((label("telemetry"), reading.telemetry.duration_ns));
            calls.push((label("tuning state"), reading.tuning_state.duration_ns));
            calls.push((label("fan targets"), reading.fan_targets.duration_ns));
        }
    }
    for (gpu, tally) in gpus.iter_mut().zip(tallies) {
        gpu.reads = ["telemetry", "tuning state", "fan targets"]
            .into_iter()
            .zip(tally)
            .map(|(operation, t)| t.summary(operation))
            .collect();
    }
    // Validation put every call after the one before it, within a segment and across a
    // sequence, so these differences can't underflow.
    let starts: Vec<u64> = samples().filter_map(poll_start).collect();
    let polls = (starts.len() >= 2).then(|| {
        let gaps = starts.windows(2).map(|w| w[1] - w[0]);
        Polls {
            mean: Duration::from_nanos((starts[starts.len() - 1] - starts[0]) / (starts.len() as u64 - 1)),
            longest: Duration::from_nanos(gaps.max().unwrap_or_default()),
        }
    });
    let slowest = calls
        .into_iter()
        .max_by_key(|(_, ns)| *ns)
        .map(|(call, ns)| SlowCall { call, duration: Duration::from_nanos(ns) });
    let starts_at = if observed { 0 } else { starts.first().copied().unwrap_or_else(|| last_end(first)) };
    Summary {
        schema: first.recording_schema,
        recording_id: first.recording_id.clone(),
        segments: first.segment..=last.segment,
        context: first.context.into(),
        // Validation refuses a file with no backends.
        origin: if first.backends.iter().all(|b| b.name == SIMULATED) {
            Origin::Simulated
        } else {
            Origin::Hardware
        },
        stop: last.stop.into(),
        samples: samples().count(),
        starts_at: Duration::from_nanos(starts_at),
        span: Duration::from_nanos(last_end(last).saturating_sub(starts_at)),
        polls,
        slowest,
        backends,
        gpus,
    }
}

/// Build one script per backend that discovered, from consecutive segments already checked.
fn scripts(first: &v1::Timed, later: &[&v1::Timed]) -> Result<Vec<BackendScript>, ScriptError> {
    let observed = first.context == v1::Context::Observed;
    let at = Duration::from_nanos;
    let mut out = Vec::new();
    // Each GPU's pseudonym, with the script and the place in it that answers for it.
    let mut gpus = Vec::new();
    for backend in &first.backends {
        let Some(discovery) = &backend.discovery else { continue };
        let mut script = Script::default();
        let mut found = Vec::new();
        for card in &backend.devices {
            let gpu = script.add_device(card.info.value.clone().into())?;
            gpus.push((card.info.value.id.as_str(), out.len(), gpu));
            found.push(gpu);
        }
        let outcome = discovery.value.map(|_| found.clone()).map_err(BackendError::from);
        script.discover(at(discovery.start_ns), at(discovery.duration_ns), outcome)?;
        // Inherited, these come before the selection below, so they answer only as context.
        for (card, gpu) in backend.devices.iter().zip(&found) {
            let caps = &card.capabilities;
            let value = caps.value.clone().map(Into::into).map_err(Into::into);
            script.observe(*gpu, at(caps.start_ns), at(caps.duration_ns), Operation::Capabilities(value))?;
        }
        out.push(BackendScript { backend: backend.name.clone(), script });
    }
    let mut first_sample = None;
    let docs = std::iter::once(first).chain(later.iter().copied());
    for poll in docs.flat_map(|doc| &doc.samples) {
        first_sample = first_sample.or_else(|| poll_start(poll));
        for retry in &poll.rediscoveries {
            // Validation names a backend that discovered, so it has a script.
            let Some(i) = out.iter().position(|b| b.backend == retry.backend) else { continue };
            let script = &mut out[i].script;
            // A GPU first listed here joins the script, so replay can hand it out.
            for card in &retry.refreshed {
                let id = card.info.value.id.as_str();
                if !gpus.iter().any(|&(known, b, _)| known == id && b == i) {
                    gpus.push((id, i, script.add_device(card.info.value.clone().into())?));
                }
            }
            let gpu =
                |id: &str| gpus.iter().find(|&&(known, b, _)| known == id && b == i).map(|&(_, _, gpu)| gpu);
            let d = &retry.discovery;
            let outcome = match &d.value {
                Ok(listed) => Ok(listed.iter().filter_map(|id| gpu(id)).collect()),
                Err(failure) => Err(BackendError::from(*failure)),
            };
            script.discover(at(d.start_ns), at(d.duration_ns), outcome)?;
            for card in &retry.refreshed {
                let Some(gpu) = gpu(&card.info.value.id) else { continue };
                let caps = &card.capabilities;
                let value = caps.value.clone().map(Into::into).map_err(Into::into);
                script.observe(
                    gpu,
                    at(caps.start_ns),
                    at(caps.duration_ns),
                    Operation::Capabilities(value),
                )?;
            }
        }
        for reading in &poll.readings {
            // Validation ties every reading to a discovered GPU.
            let Some(&(_, i, gpu)) = gpus.iter().find(|(id, ..)| *id == reading.id) else { continue };
            let script = &mut out[i].script;
            let (t, s, f) = (&reading.telemetry, &reading.tuning_state, &reading.fan_targets);
            let telemetry = Operation::Telemetry(t.value.clone().map(Into::into).map_err(Into::into));
            script.observe(gpu, at(t.start_ns), at(t.duration_ns), telemetry)?;
            let state = Operation::TuningState(s.value.clone().map(Into::into).map_err(Into::into));
            script.observe(gpu, at(s.start_ns), at(s.duration_ns), state)?;
            let targets = Operation::FanTargets(f.value.clone().map_err(Into::into));
            script.observe(gpu, at(f.start_ns), at(f.duration_ns), targets)?;
        }
    }
    if !observed {
        // Inherited discovery is context: answered, but neither required nor on the clock.
        let start = at(first_sample.unwrap_or_else(|| last_end(first)));
        for backend in &mut out {
            backend.script.select(start..Duration::MAX)?;
        }
    }
    Ok(out)
}

/// A segment says what it is: segment 1 alone observes discovery and links to nothing; each
/// later one inherits discovery and links to the one before.
fn check_segment(doc: &v1::Timed, problems: &mut Vec<String>) {
    let id = doc.recording_id.strip_prefix("rec:");
    if !id.is_some_and(|hex| super::capture::lower_hex(hex, 16)) {
        problems.push("the `recording_id` isn't a recording identifier `sol record` writes".into());
    }
    let n = doc.segment;
    if n == 0 {
        problems.push("segment 0: segments are numbered from 1".into());
        return;
    }
    let first = n == 1;
    match (first, &doc.previous_sha256) {
        (true, Some(_)) => problems.push("segment 1 links to a segment before it".into()),
        (false, None) => problems.push(format!("segment {n} doesn't link to segment {}", n - 1)),
        _ => {}
    }
    match (first, doc.context) {
        (true, v1::Context::Inherited) => problems
            .push("segment 1 marks its discovery inherited, but it's where discovery is observed".into()),
        (false, v1::Context::Observed) => {
            problems.push(format!("segment {n} marks its discovery observed, but only segment 1 observes it"))
        }
        _ => {}
    }
    if doc.previous_sha256.as_deref().is_some_and(|sha| !super::capture::lower_hex(sha, 64)) {
        problems
            .push("the `previous_sha256` field isn't a SHA-256 checksum (64 lowercase hex digits)".into());
    }
}

/// A JSON or structure error, located by line and column. serde quotes the offending text (an
/// unknown field's name, a string of the wrong type); that text may be anything, so it's
/// withheld. What serde expected comes from the schema and stays.
fn json_problem(e: &serde_json::Error) -> String {
    let message = e.to_string();
    let message = message.rfind(" at line ").map_or(message.as_str(), |i| &message[..i]);
    let named_by_schema = message.starts_with("missing field") || message.starts_with("duplicate field");
    let detail = match e.classify() {
        serde_json::error::Category::Data if !named_by_schema => {
            let (head, tail) = message.rfind(", expected").map_or((message, ""), |i| message.split_at(i));
            match head.find(['"', '`']) {
                Some(i) => format!("{}(withheld){tail}", &head[..i]),
                None => message.to_owned(),
            }
        }
        _ => message.to_owned(),
    };
    format!("line {}, column {}: {detail}", e.line(), e.column())
}

fn check_checksum(doc: &v1::Timed, problems: &mut Vec<String>) {
    let sha = &doc.sha256;
    if !super::capture::lower_hex(sha, 64) {
        problems.push("the `sha256` field isn't a SHA-256 checksum (64 lowercase hex digits)".into());
        return;
    }
    let computed = v1::Checksum::new(&doc.header()).and_then(|mut checksum| {
        doc.samples.iter().try_for_each(|frame| checksum.sample(frame))?;
        checksum.finish(doc.stop)
    });
    if computed.ok().as_ref() != Some(sha) {
        problems.push(
            "the content doesn't match its SHA-256 checksum: something changed it after `sol record` \
             wrote it"
                .into(),
        );
    }
}

/// How a problem names a backend: its label when it's one `sol record` writes, else its place.
fn backend_label(index: usize, backend: &v1::Runtime) -> String {
    if super::BACKEND_LABELS.contains(&backend.name.as_str()) {
        backend.name.clone()
    } else {
        format!("backend {}", index + 1)
    }
}

/// Discovery agrees with the GPUs listed, and every sample reads each of them exactly once.
/// GPUs are numbered from 1 in discovery order, which is how problems and summaries name them.
fn check_references(doc: &v1::Timed, problems: &mut Vec<String>) {
    if doc.backends.is_empty() {
        problems.push("the file lists no backends, but `sol record` lists every one it tries".into());
    }
    let mut ids: Vec<&str> = Vec::new();
    for (i, backend) in doc.backends.iter().enumerate() {
        let label = backend_label(i, backend);
        let listed = backend.devices.len();
        match (&backend.initialization.value, &backend.discovery) {
            (Ok(()), None) => problems.push(format!("{label} started but has no discovery")),
            (Err(_), Some(_)) => problems.push(format!("{label} failed to start but has a discovery")),
            (Ok(()), Some(Observation { value: Ok(found), .. })) if *found != listed => {
                problems.push(format!("{label} discovered {found} GPUs but lists {listed}"))
            }
            (_, Some(Observation { value: Err(_), .. })) | (Err(_), None) if listed > 0 => {
                problems.push(format!("{label} discovered nothing but lists {listed} GPUs"))
            }
            _ => {}
        }
        for card in &backend.devices {
            let id = card.info.value.id.as_str();
            let n = ids.len() + 1;
            if let Some(first) = ids.iter().position(|seen| *seen == id) {
                problems.push(format!("GPU {n} has the same identifier as GPU {}", first + 1));
            }
            ids.push(id);
        }
    }
    // Each GPU with the backend that found it, as discovery finds more when it runs again.
    let mut found: Vec<(usize, &str)> = Vec::new();
    for (i, backend) in doc.backends.iter().enumerate() {
        found.extend(backend.devices.iter().map(|c| (i, c.info.value.id.as_str())));
    }
    for (k, frame) in doc.samples.iter().enumerate() {
        let k = k + 1;
        for retry in &frame.rediscoveries {
            check_rediscovery(doc, k, retry, &mut found, problems);
        }
        let mut reads = vec![0usize; ids.len()];
        for reading in &frame.readings {
            // The first GPU with this identifier; a duplicate identifier is reported above.
            match ids.iter().position(|id| *id == reading.id) {
                Some(n) => reads[n] += 1,
                None => problems.push(format!("sample {k} names a GPU that no backend discovered")),
            }
        }
        for (n, count) in reads.into_iter().enumerate() {
            match count {
                0 => problems.push(format!("sample {k} has no reading for GPU {}", n + 1)),
                1 => {}
                _ => problems.push(format!("sample {k} reads GPU {} more than once", n + 1)),
            }
        }
    }
}

/// The backend discovery ran again on, with its place: one that discovered when it opened.
fn rediscovered<'a>(doc: &'a v1::Timed, retry: &v1::Rediscovery) -> Option<(usize, &'a v1::Runtime)> {
    let discovered = |b: &v1::Runtime| b.discovery.as_ref().is_some_and(|d| d.value.is_ok());
    doc.backends.iter().enumerate().find(|(_, b)| b.name == retry.backend && discovered(b))
}

/// How a problem names the backend discovery ran again on: as the file lists it, else by its
/// label when it's one `sol record` writes. `None` for a name that's neither.
fn rediscovered_label(doc: &v1::Timed, retry: &v1::Rediscovery) -> Option<String> {
    match doc.backends.iter().enumerate().find(|(_, b)| b.name == retry.backend) {
        Some((i, backend)) => Some(backend_label(i, backend)),
        None => super::BACKEND_LABELS.contains(&retry.backend.as_str()).then(|| retry.backend.clone()),
    }
}

/// Discovery run again lists only its own backend's GPUs and the ones it read again, each once,
/// and reads again only what it lists. `found` holds each GPU already found with its backend's
/// place, and gains the ones this run finds first.
fn check_rediscovery<'a>(
    doc: &v1::Timed,
    k: usize,
    retry: &'a v1::Rediscovery,
    found: &mut Vec<(usize, &'a str)>,
    problems: &mut Vec<String>,
) {
    let Some((i, backend)) = rediscovered(doc, retry) else {
        problems.push(match rediscovered_label(doc, retry) {
            Some(label) => format!("sample {k} runs discovery again on {label}, which didn't discover"),
            None => format!("sample {k} runs discovery again on a backend the file doesn't list"),
        });
        return;
    };
    let label = backend_label(i, backend);
    let at = format!("sample {k}: discovery run again on {label}");
    let own: Vec<&str> = backend.devices.iter().map(|c| c.info.value.id.as_str()).collect();
    let read: Vec<&str> = retry.refreshed.iter().map(|c| c.info.value.id.as_str()).collect();
    let listed: Vec<&str> = match &retry.discovery.value {
        Ok(listed) => listed.iter().map(String::as_str).collect(),
        Err(_) => Vec::new(),
    };
    let twice = |ids: &[&str]| ids.iter().enumerate().any(|(j, id)| ids[..j].contains(id));
    if twice(&listed) {
        problems.push(format!("{at} lists a GPU twice"));
    }
    if twice(&read) {
        problems.push(format!("{at} reads a GPU again twice"));
    }
    if listed.iter().any(|id| !own.contains(id) && !read.contains(id)) {
        problems.push(format!("{at} lists a GPU that is neither one of its own nor read again"));
    }
    if read.iter().any(|id| !listed.contains(id)) {
        problems.push(format!("{at} reads a GPU it doesn't list"));
    }
    if found.iter().any(|&(j, id)| j != i && read.contains(&id)) {
        problems.push(format!("{at} reads again a GPU another backend found"));
    }
    for id in read {
        if !found.contains(&(i, id)) {
            found.push((i, id));
        }
    }
}

/// Only what redaction would have written: fixed backend labels, pseudonyms, and device text
/// that passes the same allowlists, or redaction's placeholder. The text itself is never quoted.
/// Simulated GPUs come only from the simulator, and a file never mixes it with hardware.
fn check_privacy(doc: &v1::Timed, problems: &mut Vec<String>) {
    let simulated = |b: &v1::Runtime| b.name == SIMULATED;
    if doc.backends.iter().any(simulated) && !doc.backends.iter().all(simulated) {
        problems.push("the file mixes the simulator with hardware backends".into());
    }
    let mut n = 0;
    for (i, backend) in doc.backends.iter().enumerate() {
        let label = backend_label(i, backend);
        if !super::BACKEND_LABELS.contains(&backend.name.as_str()) {
            problems.push(format!("{label} isn't one `sol record` writes"));
        }
        for card in &backend.devices {
            n += 1;
            check_info(&format!("GPU {n}"), &card.info.value, Some((i, backend)), problems);
        }
    }
    for (k, poll) in doc.samples.iter().enumerate() {
        for retry in &poll.rediscoveries {
            for (j, card) in retry.refreshed.iter().enumerate() {
                let name = format!("sample {}, refreshed GPU {}", k + 1, j + 1);
                check_info(&name, &card.info.value, rediscovered(doc, retry), problems);
            }
        }
    }
}

/// One GPU's info, named `name`, as redaction would have written it for its backend, when that
/// is known.
fn check_info(
    name: &str,
    info: &v1::Info,
    backend: Option<(usize, &v1::Runtime)>,
    problems: &mut Vec<String>,
) {
    use super::capture::{REDACTED, architecture, model_name, pseudonym, version};
    let allowed = |s: &str, ok: fn(&str) -> bool| s == REDACTED || ok(s);
    if !pseudonym(&info.id) {
        problems.push(format!("{name}'s identifier isn't a recording pseudonym"));
    }
    if !allowed(&info.name, model_name) {
        problems.push(format!("{name}'s name isn't a model name"));
    }
    if !info.architecture.as_deref().is_none_or(|s| allowed(s, architecture)) {
        problems.push(format!("{name}'s architecture isn't one sol knows"));
    }
    if !info.driver_version.as_deref().is_none_or(|s| allowed(s, version)) {
        problems.push(format!("{name}'s driver version isn't a version number"));
    }
    if !info.vbios_version.as_deref().is_none_or(|s| allowed(s, version)) {
        problems.push(format!("{name}'s VBIOS version isn't a version number"));
    }
    let Some((i, backend)) = backend else { return };
    let label = backend_label(i, backend);
    match (info.vendor == Vendor::Simulated, backend.name == SIMULATED) {
        (true, false) => problems.push(format!("{name} is simulated but {label} is a hardware backend")),
        (false, true) => problems.push(format!("{name} isn't simulated but {label} is the simulator")),
        _ => {}
    }
}

/// Every call starts after the one written before it ended: the recorder makes one call at a
/// time, so overlapping or reordered timings mean the file was edited or damaged.
fn check_timings(doc: &v1::Timed, problems: &mut Vec<String>) {
    if let Some(first) = doc.backends.first() {
        let start = Duration::from_nanos(first.initialization.start_ns);
        if start > FIRST_CALL_WITHIN {
            problems.push(format!(
                "the first call starts {} s after capture began, which starts at zero: the file may \
                 hold an absolute time",
                start.as_secs()
            ));
        }
    }
    let mut last_end = 0u64;
    let mut step = |call: &dyn Fn() -> String, start: u64, duration: u64| {
        let Some(end) = start.checked_add(duration) else {
            problems.push(format!("{} ends past the largest time a recording can hold", call()));
            return;
        };
        if start < last_end {
            problems.push(format!("{} starts before the previous call ended", call()));
        }
        last_end = last_end.max(end);
    };
    let mut n = 0;
    for (i, backend) in doc.backends.iter().enumerate() {
        let label = backend_label(i, backend);
        let init = &backend.initialization;
        step(&|| format!("{label} initialization"), init.start_ns, init.duration_ns);
        if let Some(d) = &backend.discovery {
            step(&|| format!("{label} discovery"), d.start_ns, d.duration_ns);
        }
        for card in &backend.devices {
            n += 1;
            step(&|| format!("GPU {n} info"), card.info.start_ns, card.info.duration_ns);
            step(
                &|| format!("GPU {n} capabilities"),
                card.capabilities.start_ns,
                card.capabilities.duration_ns,
            );
        }
    }
    let ids: Vec<&str> =
        doc.backends.iter().flat_map(|b| &b.devices).map(|c| c.info.value.id.as_str()).collect();
    for (k, frame) in doc.samples.iter().enumerate() {
        for retry in &frame.rediscoveries {
            let label = rediscovered_label(doc, retry).unwrap_or_else(|| "a backend".into());
            let d = &retry.discovery;
            step(&|| format!("sample {}, discovery run again on {label}", k + 1), d.start_ns, d.duration_ns);
            for (j, card) in retry.refreshed.iter().enumerate() {
                let at = |op: &str| format!("sample {}, refreshed GPU {} {op}", k + 1, j + 1);
                step(&|| at("info"), card.info.start_ns, card.info.duration_ns);
                step(&|| at("capabilities"), card.capabilities.start_ns, card.capabilities.duration_ns);
            }
        }
        for (j, reading) in frame.readings.iter().enumerate() {
            let gpu = match ids.iter().position(|id| *id == reading.id) {
                Some(n) => format!("GPU {}", n + 1),
                None => format!("reading {}", j + 1),
            };
            let at = |op: &str| format!("sample {}, {gpu} {op}", k + 1);
            let r = reading;
            step(&|| at("telemetry"), r.telemetry.start_ns, r.telemetry.duration_ns);
            step(&|| at("tuning state"), r.tuning_state.start_ns, r.tuning_state.duration_ns);
            step(&|| at("fan targets"), r.fan_targets.start_ns, r.fan_targets.duration_ns);
        }
    }
}

/// When the last call in the file ended.
fn last_end(doc: &v1::Timed) -> u64 {
    let mut last = 0;
    for backend in &doc.backends {
        last = last.max(end_of(&backend.initialization));
        if let Some(d) = &backend.discovery {
            last = last.max(end_of(d));
        }
        for card in &backend.devices {
            last = last.max(end_of(&card.info)).max(end_of(&card.capabilities));
        }
    }
    for poll in &doc.samples {
        for retry in &poll.rediscoveries {
            last = last.max(end_of(&retry.discovery));
            for card in &retry.refreshed {
                last = last.max(end_of(&card.info)).max(end_of(&card.capabilities));
            }
        }
        for reading in &poll.readings {
            last = last.max(end_of(&reading.fan_targets));
        }
    }
    last
}

fn end_of<T>(o: &Observation<T>) -> u64 {
    o.start_ns.saturating_add(o.duration_ns)
}

#[derive(Clone, Default)]
struct Tally {
    ok: usize,
    failures: Vec<(Failure, usize)>,
}

impl Tally {
    fn add<T>(&mut self, value: &Result<T, Failure>) {
        match value {
            Ok(_) => self.ok += 1,
            Err(f) => match self.failures.iter_mut().find(|(seen, _)| seen == f) {
                Some((_, n)) => *n += 1,
                None => self.failures.push((*f, 1)),
            },
        }
    }

    fn summary(mut self, operation: &'static str) -> ReadSummary {
        self.failures.sort_by(|a, b| b.1.cmp(&a.1));
        ReadSummary {
            operation,
            ok: self.ok,
            failures: self.failures.into_iter().map(|(f, n)| (f.describe(), n)).collect(),
        }
    }
}

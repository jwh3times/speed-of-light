//! Reading a timed recording file. A file is untrusted input: it may be damaged, edited or
//! made by hand, so nothing reads it before it has been checked here.

use super::{
    SIMULATED,
    v1::{self, Failure, Observation, RuntimeFailure},
};
use crate::Vendor;
use std::{fmt, time::Duration};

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
    /// The next sample would have taken the file past [`SEGMENT_LIMIT`].
    SizeLimit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Simulated,
    Hardware,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    pub schema: u32,
    pub origin: Origin,
    pub stop: Stop,
    pub samples: usize,
    /// From the start of capture to the end of the last call.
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
        }
        #[derive(serde::Deserialize)]
        struct Schema {
            recording_schema: u64,
        }
        let sealed = match serde_json::from_slice::<Probe>(bytes) {
            Err(e) => return refuse(json_problem(&e)),
            Ok(Probe { recording_schema: None, .. }) => {
                return refuse(
                    "there's no `recording_schema` field, so this isn't a recording `sol record` wrote"
                        .into(),
                );
            }
            Ok(Probe { sha256, .. }) => sha256.is_some(),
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
        let doc: v1::Timed =
            serde_json::from_slice(bytes).map_err(|e| Invalid { problems: vec![json_problem(&e)] })?;
        let mut problems = Vec::new();
        check_checksum(&doc, &mut problems);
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
        let doc = &self.0;
        let mut calls: Vec<(String, u64)> = Vec::new();
        let mut gpus = Vec::new();
        let mut backends = Vec::new();
        for backend in &doc.backends {
            calls.push((format!("{} initialization", backend.name), backend.initialization.duration_ns));
            if let Some(d) = &backend.discovery {
                calls.push((format!("{} discovery", backend.name), d.duration_ns));
            }
            backends.push(BackendSummary {
                name: backend.name.clone(),
                initialization: backend.initialization.value.map_err(RuntimeFailure::describe),
                discovery: backend.discovery.as_ref().map(|d| d.value.map_err(RuntimeFailure::describe)),
            });
            for card in &backend.devices {
                let info = &card.info.value;
                let n = gpus.len() + 1;
                calls.push((format!("GPU {n} info"), card.info.duration_ns));
                calls.push((format!("GPU {n} capabilities"), card.capabilities.duration_ns));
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
        let mut tallies = vec![[Tally::default(), Tally::default(), Tally::default()]; gpus.len()];
        for frame in &doc.samples {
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
        // Validation put every call after the one before it, so these differences can't underflow.
        let starts: Vec<u64> =
            doc.samples.iter().filter_map(|frame| frame.first().map(|r| r.telemetry.start_ns)).collect();
        let polls = (starts.len() >= 2).then(|| {
            let gaps = starts.windows(2).map(|w| w[1] - w[0]);
            Polls {
                mean: Duration::from_nanos(
                    (starts[starts.len() - 1] - starts[0]) / (starts.len() as u64 - 1),
                ),
                longest: Duration::from_nanos(gaps.max().unwrap_or_default()),
            }
        });
        let slowest = calls
            .into_iter()
            .max_by_key(|(_, ns)| *ns)
            .map(|(call, ns)| SlowCall { call, duration: Duration::from_nanos(ns) });
        Summary {
            schema: doc.recording_schema,
            // Validation refuses a file with no backends.
            origin: if doc.backends.iter().all(|b| b.name == SIMULATED) {
                Origin::Simulated
            } else {
                Origin::Hardware
            },
            stop: match doc.stop {
                v1::Stop::Complete => Stop::Complete,
                v1::Stop::SizeLimit => Stop::SizeLimit,
            },
            samples: doc.samples.len(),
            span: Duration::from_nanos(last_end(doc)),
            polls,
            slowest,
            backends,
            gpus,
        }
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
    let computed = v1::Checksum::new(&doc.backends).and_then(|mut checksum| {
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
    for (k, frame) in doc.samples.iter().enumerate() {
        let k = k + 1;
        let mut reads = vec![0usize; ids.len()];
        for reading in frame {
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

/// Only what redaction would have written: fixed backend labels, pseudonyms, and device text
/// that passes the same allowlists, or redaction's placeholder. The text itself is never quoted.
/// Simulated GPUs come only from the simulator, and a file never mixes it with hardware.
fn check_privacy(doc: &v1::Timed, problems: &mut Vec<String>) {
    use super::capture::{REDACTED, architecture, model_name, pseudonym, version};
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
            let info = &card.info.value;
            let allowed = |s: &str, ok: fn(&str) -> bool| s == REDACTED || ok(s);
            if !pseudonym(&info.id) {
                problems.push(format!("GPU {n}'s identifier isn't a recording pseudonym"));
            }
            if !allowed(&info.name, model_name) {
                problems.push(format!("GPU {n}'s name isn't a model name"));
            }
            if !info.architecture.as_deref().is_none_or(|s| allowed(s, architecture)) {
                problems.push(format!("GPU {n}'s architecture isn't one sol knows"));
            }
            if !info.driver_version.as_deref().is_none_or(|s| allowed(s, version)) {
                problems.push(format!("GPU {n}'s driver version isn't a version number"));
            }
            if !info.vbios_version.as_deref().is_none_or(|s| allowed(s, version)) {
                problems.push(format!("GPU {n}'s VBIOS version isn't a version number"));
            }
            match (info.vendor == Vendor::Simulated, simulated(backend)) {
                (true, false) => {
                    problems.push(format!("GPU {n} is simulated but {label} is a hardware backend"))
                }
                (false, true) => {
                    problems.push(format!("GPU {n} isn't simulated but {label} is the simulator"))
                }
                _ => {}
            }
        }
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
        for (j, reading) in frame.iter().enumerate() {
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
    for reading in doc.samples.iter().flatten() {
        last = last.max(end_of(&reading.fan_targets));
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

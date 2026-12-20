//! What a recording holds, summarised for `sol recording inspect`.

use super::*;

#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    pub schema: u32,
    pub recording_id: RecordingId,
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
    /// The storage budget capture kept to, and how many of the oldest segments it had
    /// discarded, as of the last segment held.
    pub retention: Option<Retention>,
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

impl Summary {
    /// Whether this is a whole recording: it starts at segment 1, and its last segment ended
    /// rather than rotating into one that isn't here.
    pub fn whole(&self) -> bool {
        *self.segments.start() == 1 && self.stop != Stop::Rotated
    }

    /// Whether the segments missing before the first one held are ones rolling retention
    /// discarded, as the last segment held says, rather than segments that simply aren't here.
    pub fn discarded_prefix(&self) -> bool {
        let first = *self.segments.start();
        first > 1 && self.retention.is_some_and(|r| r.discarded >= first - 1)
    }
}

/// Summarise consecutive segments of one recording, already checked.
pub(super) fn summarize(first: &v1::Timed, later: &[&v1::Timed]) -> Summary {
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
        recording_id: RecordingId::checked(first.recording_id.clone()),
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
        retention: last.retention.map(Into::into),
    }
}

#[derive(Clone, Default)]
pub(super) struct Tally {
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

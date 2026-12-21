//! What a recording holds, summarised for `sol recording inspect`.

use super::*;

#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    pub schema: u32,
    pub recording_id: RecordingId,
    /// The first and last segment held: one segment's number twice, or a sequence's ends.
    pub segments: RangeInclusive<u32>,
    /// Elapsed seconds selected from the source, excluding the upper bound.
    pub selection: Option<std::ops::Range<u64>>,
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
    /// Whether this is a whole recording: it starts at segment 1, and its last segment ended,
    /// rather than rotating into one that isn't here or being recovered after its end was lost.
    pub fn whole(&self) -> bool {
        self.selection.is_none()
            && *self.segments.start() == 1
            && !matches!(self.stop, Stop::Rotated | Stop::Recovered)
    }

    /// Whether the segments missing before the first one held are ones rolling retention
    /// discarded, as the last segment held says, rather than segments that simply aren't here.
    pub fn discarded_prefix(&self) -> bool {
        let first = *self.segments.start();
        first > 1 && self.retention.is_some_and(|r| r.discarded >= first - 1)
    }
}

/// Summarise checked segments of one recording, given one at a time in segment order, so a long
/// run of them needn't all be held: it keeps counts, not samples. Check their order first with
/// [`Sequence::order`].
#[derive(Debug, Default)]
pub struct Summarizer(Option<Partial>);

impl Summarizer {
    pub fn add(&mut self, segment: &Recording) {
        self.0.get_or_insert_with(|| Partial::new(&segment.0)).add(&segment.0);
    }

    /// The summary of every segment added, if there was one.
    pub fn finish(self) -> Option<Summary> {
        self.0.map(Partial::finish)
    }
}

/// A summary under way, from its first segment on.
#[derive(Debug)]
pub(super) struct Partial {
    summary: Summary,
    observed: bool,
    /// When its first segment ended, for one with no samples.
    first_end: u64,
    tallies: Vec<[Tally; 3]>,
    slowest: Option<(String, u64)>,
    first_start: Option<u64>,
    last_start: Option<u64>,
    starts: u64,
    longest_gap: u64,
    last_end: u64,
}

impl Partial {
    /// Begin with the first segment held, which says what discovery found.
    pub(super) fn new(first: &v1::Timed) -> Self {
        let observed = first.context == v1::Context::Observed;
        let mut partial = Self {
            summary: Summary {
                schema: first.recording_schema,
                recording_id: RecordingId::checked(first.recording_id.clone()),
                segments: first.segment..=first.segment,
                selection: first.selection.as_ref().map(|s| s.from_seconds..s.to_seconds),
                context: first.context.into(),
                // Validation refuses a file with no backends.
                origin: if first.backends.iter().all(|b| b.name == SIMULATED) {
                    Origin::Simulated
                } else {
                    Origin::Hardware
                },
                stop: first.stop.into(),
                samples: 0,
                starts_at: Duration::ZERO,
                span: Duration::ZERO,
                polls: None,
                slowest: None,
                backends: Vec::new(),
                gpus: Vec::new(),
                retention: first.retention.map(Into::into),
            },
            observed,
            first_end: last_end(first),
            tallies: Vec::new(),
            slowest: None,
            first_start: None,
            last_start: None,
            starts: 0,
            longest_gap: 0,
            last_end: 0,
        };
        for backend in &first.backends {
            // An inherited call was made in segment 1, not in what's held here.
            if observed {
                partial.call(format!("{} initialization", backend.name), backend.initialization.duration_ns);
                if let Some(d) = &backend.discovery {
                    partial.call(format!("{} discovery", backend.name), d.duration_ns);
                }
            }
            partial.summary.backends.push(BackendSummary {
                name: backend.name.clone(),
                initialization: backend.initialization.value.map_err(RuntimeFailure::describe),
                discovery: backend.discovery.as_ref().map(|d| d.value.map_err(RuntimeFailure::describe)),
                rediscoveries: Vec::new(),
            });
            for card in &backend.devices {
                let info = &card.info.value;
                let n = partial.summary.gpus.len() + 1;
                if observed {
                    partial.call(format!("GPU {n} info"), card.info.duration_ns);
                    partial.call(format!("GPU {n} capabilities"), card.capabilities.duration_ns);
                }
                partial.summary.gpus.push(GpuSummary {
                    id: info.id.clone(),
                    backend: backend.name.clone(),
                    vendor: info.vendor,
                    name: info.name.clone(),
                    architecture: info.architecture.clone(),
                    driver_version: info.driver_version.clone(),
                    vbios_version: info.vbios_version.clone(),
                    capabilities: first
                        .capabilities(card)
                        .value
                        .as_ref()
                        .map(|_| ())
                        .map_err(|f| f.describe()),
                    reads: Vec::new(),
                });
            }
        }
        partial.tallies =
            vec![[Tally::default(), Tally::default(), Tally::default()]; partial.summary.gpus.len()];
        partial
    }

    /// A call that took `ns`. Of calls equally slow, the later one is named.
    fn call(&mut self, call: String, ns: u64) {
        if self.slowest.as_ref().is_none_or(|(_, slowest)| ns >= *slowest) {
            self.slowest = Some((call, ns));
        }
    }

    /// Add the next segment, in order: the first, then each one after it.
    pub(super) fn add(&mut self, doc: &v1::Timed) {
        self.summary.segments =
            *self.summary.segments.start()..=doc.selection.as_ref().map_or(doc.segment, |s| s.last_segment);
        self.summary.stop = doc.stop.into();
        self.summary.retention = doc.retention.map(Into::into);
        for poll in &doc.samples {
            self.summary.samples += 1;
            for retry in &poll.rediscoveries {
                // Validation names a backend that discovered, so it's summarised.
                let Some(backend) = self.summary.backends.iter_mut().find(|b| b.name == retry.backend) else {
                    continue;
                };
                let d = &retry.discovery;
                backend.rediscoveries.push(d.value.as_ref().map(Vec::len).map_err(|f| f.describe()));
                self.call(format!("{} discovery run again", retry.backend), d.duration_ns);
                for card in &retry.refreshed {
                    self.call(format!("{} refreshed GPU info", retry.backend), card.info.duration_ns);
                    self.call(
                        format!("{} refreshed GPU capabilities", retry.backend),
                        card.capabilities.duration_ns,
                    );
                }
            }
            for reading in &poll.readings {
                let Some(n) = self.summary.gpus.iter().position(|g| g.id == reading.id) else { continue };
                let tally = &mut self.tallies[n];
                tally[0].add(&reading.telemetry.value);
                tally[1].add(&reading.tuning_state.value);
                tally[2].add(&reading.fan_targets.value);
                let label = |op: &str| format!("GPU {} {op}", n + 1);
                self.call(label("telemetry"), reading.telemetry.duration_ns);
                self.call(label("tuning state"), reading.tuning_state.duration_ns);
                self.call(label("fan targets"), reading.fan_targets.duration_ns);
            }
            // Validation put every call after the one before it, within a segment and across a
            // sequence, so this difference can't underflow.
            if let Some(start) = poll_start(poll) {
                if let Some(last) = self.last_start {
                    self.longest_gap = self.longest_gap.max(start - last);
                }
                self.first_start.get_or_insert(start);
                self.last_start = Some(start);
                self.starts += 1;
            }
        }
        self.last_end = last_end(doc);
    }

    pub(super) fn finish(self) -> Summary {
        let mut summary = self.summary;
        for (gpu, tally) in summary.gpus.iter_mut().zip(self.tallies) {
            gpu.reads = ["telemetry", "tuning state", "fan targets"]
                .into_iter()
                .zip(tally)
                .map(|(operation, t)| t.summary(operation))
                .collect();
        }
        if let (Some(first), Some(last), true) = (self.first_start, self.last_start, self.starts >= 2) {
            summary.polls = Some(Polls {
                mean: Duration::from_nanos((last - first) / (self.starts - 1)),
                longest: Duration::from_nanos(self.longest_gap),
            });
        }
        summary.slowest =
            self.slowest.map(|(call, ns)| SlowCall { call, duration: Duration::from_nanos(ns) });
        let starts_at = if self.observed { 0 } else { self.first_start.unwrap_or(self.first_end) };
        summary.starts_at = Duration::from_nanos(starts_at);
        summary.span = Duration::from_nanos(self.last_end.saturating_sub(starts_at));
        summary
    }
}

#[derive(Debug, Clone, Default)]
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

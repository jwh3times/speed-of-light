//! A recording of one authorised selftest: every call `sol selftest --write --record` made to the
//! GPU under test, with its exact arguments, what the driver returned and when, sealed into one
//! redacted file. Recording observes the calls the selftest makes; it never makes one.

use super::{FIRST_CALL_WITHIN, Invalid, Origin, SEGMENT_LIMIT, SEGMENT_LIMIT_MIB, capped, check::*};
use crate::recording::{
    BACKEND_LABELS, RecordingId, SIMULATED, capture,
    replay::{Call, Operation, Script, ScriptError},
    v1::{self, Observation},
};
use crate::{DeviceInfo, Vendor};
use std::time::{Duration, Instant};

/// The most calls one selftest recording holds: about thirty times what a selftest makes, so
/// only a runaway fills it.
pub const SELFTEST_CALLS: usize = 1000;

/// How the selftest a recording observed ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelftestEnd {
    /// It ran every step it planned.
    Finished,
    /// It was cancelled, as by Ctrl+C, once the step under way had put its setting back.
    Cancelled,
    /// It stopped before its first step, because reading the GPU's capabilities or settings
    /// failed. It changed nothing; the failed read is the last call recorded.
    Aborted,
}

/// How a selftest recording ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelftestStop {
    /// The selftest ran every step it planned.
    Complete,
    /// The selftest was cancelled, as by Ctrl+C, once the step under way had put its setting back.
    Interrupted,
    /// The recording reached its most, [`SELFTEST_CALLS`] calls, so the selftest's later calls
    /// aren't in it.
    SizeLimit,
    /// The selftest stopped before its first step, because reading the GPU failed. It changed
    /// nothing; the failed read is the last call recorded.
    Aborted,
}

/// The recorder refused a call: it already holds [`SELFTEST_CALLS`]. The call itself went ahead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the recording holds its most, {SELFTEST_CALLS} calls, so later calls aren't in it")]
pub struct Full;

/// Records the calls a selftest makes to one GPU, redacted as they arrive and held in memory, at
/// most [`SELFTEST_CALLS`] of them, until [`SelftestRecorder::finish`] seals them into a file.
#[derive(Debug)]
pub struct SelftestRecorder {
    id: RecordingId,
    backend: &'static str,
    gpu: v1::Info,
    origin: Instant,
    operations: Vec<Observation<v1::Call>>,
    full: bool,
}

impl SelftestRecorder {
    /// Start recording the selftest of `gpu`. Times in the file count from `origin`.
    pub fn new(gpu: &DeviceInfo, origin: Instant) -> Self {
        Self {
            id: RecordingId::new(),
            backend: backend_label(gpu.vendor),
            gpu: capture::redact(gpu),
            origin,
            operations: Vec::new(),
            full: false,
        }
    }

    /// Record one call, which started at `started` and took `took`. Driver messages are dropped
    /// here, before anything is kept.
    pub fn record(&mut self, operation: &Operation, started: Instant, took: Duration) -> Result<(), Full> {
        if self.operations.len() >= SELFTEST_CALLS {
            self.full = true;
            return Err(Full);
        }
        let nanos = |d: Duration| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX);
        self.operations.push(Observation {
            start_ns: nanos(started.saturating_duration_since(self.origin)),
            duration_ns: nanos(took),
            value: operation.into(),
        });
        Ok(())
    }

    /// How many calls it holds so far.
    pub fn calls(&self) -> usize {
        self.operations.len()
    }

    /// Whether it refused a call for holding its most.
    pub fn is_full(&self) -> bool {
        self.full
    }

    /// The sealed recording, as the bytes of its file.
    pub fn finish(self, end: SelftestEnd) -> serde_json::Result<Vec<u8>> {
        let stop = match end {
            _ if self.full => v1::SelftestStop::SizeLimit,
            SelftestEnd::Finished => v1::SelftestStop::Complete,
            SelftestEnd::Cancelled => v1::SelftestStop::Interrupted,
            SelftestEnd::Aborted => v1::SelftestStop::Aborted,
        };
        let mut doc = v1::Selftest {
            recording_schema: v1::SCHEMA,
            kind: v1::Kind::Selftest,
            recording_id: self.id.as_str().to_owned(),
            backend: self.backend.to_owned(),
            gpu: self.gpu,
            operations: self.operations,
            stop,
            sha256: String::new(),
        };
        doc.sha256 = doc.checksum()?;
        // Pretty-printed, like every recording, so a tester can read it before sharing it.
        serde_json::to_vec_pretty(&doc)
    }
}

/// The label of the backend that serves `vendor`'s GPUs, as `sol record` writes it.
fn backend_label(vendor: Vendor) -> &'static str {
    match vendor {
        Vendor::Simulated => SIMULATED,
        Vendor::Nvidia => "nvidia-nvml",
        Vendor::Amd => "amd-adlx",
        Vendor::Intel => "intel-igcl",
    }
}

/// Whether `bytes` say they hold a selftest recording, which [`SelftestRecording::from_json`]
/// reads rather than [`super::Recording::from_json`].
pub fn is_selftest(bytes: &[u8]) -> bool {
    #[derive(serde::Deserialize)]
    struct Probe {
        kind: Option<v1::Kind>,
    }
    matches!(serde_json::from_slice::<Probe>(bytes), Ok(Probe { kind: Some(v1::Kind::Selftest) }))
}

/// A selftest recording that passed every check.
#[derive(Debug)]
pub struct SelftestRecording(v1::Selftest);

/// What a selftest recording holds, for `sol recording inspect`.
#[derive(Debug, Clone, PartialEq)]
pub struct SelftestSummary {
    pub recording_id: RecordingId,
    pub schema: u32,
    pub origin: Origin,
    pub stop: SelftestStop,
    pub backend: String,
    pub vendor: Vendor,
    pub name: String,
    pub architecture: Option<String>,
    pub driver_version: Option<String>,
    pub vbios_version: Option<String>,
    /// Every call recorded, reads and writes.
    pub calls: usize,
    /// From the start of the first call to the end of the last.
    pub span: Duration,
    /// Each change the selftest asked for, in order, with what the driver said.
    pub writes: Vec<WriteSummary>,
    /// Each read that failed, in order, with why.
    pub failed_reads: Vec<(Call, &'static str)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WriteSummary {
    pub call: Call,
    pub outcome: Result<(), &'static str>,
    pub took: Duration,
}

impl SelftestRecording {
    /// Check a selftest recording as `sol selftest --record` writes it.
    pub fn from_json(bytes: &[u8]) -> Result<Self, Invalid> {
        let refuse = |problem: String| Err(Invalid { problems: vec![problem] });
        if bytes.len() > SEGMENT_LIMIT {
            return refuse(format!(
                "the file is {} bytes, over the {SEGMENT_LIMIT_MIB} MiB ({SEGMENT_LIMIT} bytes) limit for a \
                 recording",
                bytes.len()
            ));
        }
        if bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
            return refuse("the file isn't a JSON object, so it isn't a recording sol wrote".into());
        }
        #[derive(serde::Deserialize)]
        struct Schema {
            recording_schema: u64,
        }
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
        if !is_selftest(bytes) {
            return refuse("this isn't a selftest recording: check it as a timed recording".into());
        }
        let doc: v1::Selftest =
            serde_json::from_slice(bytes).map_err(|e| Invalid { problems: vec![json_problem(&e)] })?;
        let problems = problems(&doc);
        if problems.is_empty() { Ok(Self(doc)) } else { Err(Invalid { problems }) }
    }

    pub fn summary(&self) -> SelftestSummary {
        let doc = &self.0;
        let why = |e: &v1::Failure| e.describe();
        let mut writes = Vec::new();
        let mut failed_reads = Vec::new();
        for op in &doc.operations {
            let operation = Operation::from(op.value.clone());
            let call = operation.call();
            let took = Duration::from_nanos(op.duration_ns);
            let outcome = |r: &Result<(), v1::Failure>| r.as_ref().map(|_| ()).map_err(why);
            match &op.value {
                v1::Call::SetPowerLimit { result, .. }
                | v1::Call::SetClockOffset { result, .. }
                | v1::Call::SetFanDuty { result, .. }
                | v1::Call::SetFansAuto { result } => {
                    writes.push(WriteSummary { call, outcome: outcome(result), took });
                }
                v1::Call::Capabilities { result: Err(e) }
                | v1::Call::Telemetry { result: Err(e) }
                | v1::Call::TuningState { result: Err(e) }
                | v1::Call::FanTargets { result: Err(e) } => failed_reads.push((call, why(e))),
                _ => {}
            }
        }
        let span = match (doc.operations.first(), doc.operations.last()) {
            (Some(first), Some(last)) => {
                Duration::from_nanos((last.start_ns + last.duration_ns).saturating_sub(first.start_ns))
            }
            _ => Duration::ZERO,
        };
        SelftestSummary {
            recording_id: RecordingId::checked(doc.recording_id.clone()),
            schema: doc.recording_schema,
            origin: if doc.backend == SIMULATED { Origin::Simulated } else { Origin::Hardware },
            stop: match doc.stop {
                v1::SelftestStop::Complete => SelftestStop::Complete,
                v1::SelftestStop::Interrupted => SelftestStop::Interrupted,
                v1::SelftestStop::SizeLimit => SelftestStop::SizeLimit,
                v1::SelftestStop::Aborted => SelftestStop::Aborted,
            },
            backend: doc.backend.clone(),
            vendor: doc.gpu.vendor,
            name: doc.gpu.name.clone(),
            architecture: doc.gpu.architecture.clone(),
            driver_version: doc.gpu.driver_version.clone(),
            vbios_version: doc.gpu.vbios_version.clone(),
            calls: doc.operations.len(),
            span,
            writes,
            failed_reads,
        }
    }

    /// Replay the selftest: discovery finds its one GPU, at the start, and every call it made must
    /// then be made again, in order, with the same arguments. The selftest's discovery isn't in
    /// the recording, so this one is the replay's own: it finds the recorded GPU at once and says
    /// nothing about the driver.
    pub fn script(&self) -> Result<Script, ScriptError> {
        let mut script = Script::default();
        let gpu = script.add_device(self.0.gpu.clone().into())?;
        script.discover(Duration::ZERO, Duration::ZERO, Ok(vec![gpu]))?;
        for op in &self.0.operations {
            script.observe(
                gpu,
                Duration::from_nanos(op.start_ns),
                Duration::from_nanos(op.duration_ns),
                op.value.clone().into(),
            )?;
        }
        Ok(script)
    }
}

/// Every check a selftest recording must pass.
fn problems(doc: &v1::Selftest) -> Vec<String> {
    let mut problems = Vec::new();
    if !capture::lower_hex(&doc.sha256, 64) {
        problems.push("the `sha256` field isn't a SHA-256 checksum (64 lowercase hex digits)".into());
    } else if doc.checksum().ok().as_ref() != Some(&doc.sha256) {
        problems.push(
            "the content doesn't match its SHA-256 checksum: something changed it after sol wrote it".into(),
        );
    }
    if RecordingId::parse(&doc.recording_id).is_none() {
        problems.push("the `recording_id` isn't one sol writes".into());
    }
    if !BACKEND_LABELS.contains(&doc.backend.as_str()) {
        problems.push("the backend isn't one sol records".into());
    } else if backend_label(doc.gpu.vendor) != doc.backend {
        problems.push("the GPU's vendor isn't the one its backend serves".into());
    }
    check_info("the GPU", &doc.gpu, None, &mut problems);
    let calls = doc.operations.len();
    if calls > SELFTEST_CALLS {
        problems.push(format!(
            "the file holds {calls} calls, over the {SELFTEST_CALLS} a selftest recording may"
        ));
    }
    if doc.stop == v1::SelftestStop::SizeLimit && calls != SELFTEST_CALLS {
        problems.push(format!("it says it stopped at its cap of {SELFTEST_CALLS} calls, but holds {calls}"));
    }
    if let Some(first) = doc.operations.first()
        && Duration::from_nanos(first.start_ns) > FIRST_CALL_WITHIN
    {
        problems.push(format!(
            "the first call starts {} s after recording began, which starts at zero: the file may hold \
             an absolute time",
            Duration::from_nanos(first.start_ns).as_secs()
        ));
    }
    let mut last_end = 0u64;
    for (n, op) in doc.operations.iter().enumerate() {
        let Some(end) = op.start_ns.checked_add(op.duration_ns) else {
            problems.push(format!("call {} ends past the largest time a recording can hold", n + 1));
            continue;
        };
        if op.start_ns < last_end {
            problems.push(format!("call {} starts before the previous call ended", n + 1));
        }
        last_end = last_end.max(end);
    }
    capped(problems)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::{DeviceId, Milliwatts, TuningState};

    /// A sealed recording of a few calls to an NVIDIA GPU, as the recorder writes it.
    fn sealed() -> v1::Selftest {
        let origin = Instant::now();
        let info = DeviceInfo {
            id: DeviceId("nvml:GPU-8d1c6f0e".into()),
            vendor: Vendor::Nvidia,
            name: "NVIDIA GeForce RTX 3080".into(),
            architecture: Some("Ampere".into()),
            driver_version: Some("566.36".into()),
            vbios_version: None,
            pci_bus_id: None,
        };
        let mut recorder = SelftestRecorder::new(&info, origin);
        let read = Operation::TuningState(Ok(TuningState::default()));
        recorder.record(&read, origin + Duration::from_millis(1), Duration::from_millis(2)).unwrap();
        let write = Operation::SetPowerLimit(Milliwatts(288_000), Ok(()));
        recorder.record(&write, origin + Duration::from_millis(4), Duration::from_millis(2)).unwrap();
        serde_json::from_slice(&recorder.finish(SelftestEnd::Finished).unwrap()).unwrap()
    }

    /// One way to change a recording.
    type Change = Box<dyn FnOnce(&mut v1::Selftest)>;

    /// `doc` changed in one way and sealed again, so only that change can be refused.
    fn resealed(mut doc: v1::Selftest, change: impl FnOnce(&mut v1::Selftest)) -> Vec<String> {
        change(&mut doc);
        doc.sha256 = doc.checksum().unwrap();
        match SelftestRecording::from_json(&serde_json::to_vec(&doc).unwrap()) {
            Ok(_) => Vec::new(),
            Err(invalid) => invalid.problems,
        }
    }

    #[test]
    fn a_resealed_recording_that_is_wrong_in_one_way_is_refused_for_that() {
        assert_eq!(resealed(sealed(), |_| {}), Vec::<String>::new());
        let cases: Vec<(&str, Change)> = vec![
            (
                "the GPU's identifier isn't a recording pseudonym",
                Box::new(|d| d.gpu.id = "nvml:GPU-8d1c6f0e".into()),
            ),
            ("the GPU's name isn't a model name", Box::new(|d| d.gpu.name = r"C:\Users\someone".into())),
            (
                "call 2 starts before the previous call ended",
                Box::new(|d| d.operations[1].start_ns = 2_000_000),
            ),
            ("the GPU's vendor isn't the one its backend serves", Box::new(|d| d.gpu.vendor = Vendor::Amd)),
            ("the backend isn't one sol records", Box::new(|d| d.backend = "my-workstation".into())),
            ("the `recording_id` isn't one sol writes", Box::new(|d| d.recording_id = "rec:not-hex".into())),
            (
                "it says it stopped at its cap of 1000 calls, but holds 2",
                Box::new(|d| d.stop = v1::SelftestStop::SizeLimit),
            ),
            (
                "the first call starts 61 s after recording began",
                Box::new(|d| {
                    for op in &mut d.operations {
                        op.start_ns += 61_000_000_000;
                    }
                }),
            ),
            (
                "the file holds 1001 calls, over the 1000 a selftest recording may",
                Box::new(|d| {
                    let last = d.operations.last().unwrap().clone();
                    for n in 0..999 {
                        let mut op = last.clone();
                        op.start_ns += 10_000_000 * (n + 1);
                        d.operations.push(op);
                    }
                }),
            ),
        ];
        for (expected, change) in cases {
            let problems = resealed(sealed(), change);
            assert!(problems.iter().any(|p| p.starts_with(expected)), "{expected:?} not in {problems:?}");
        }
    }

    #[test]
    fn a_recording_wrong_in_many_ways_lists_twenty_problems_and_counts_the_rest() {
        // Twenty-five calls at the same moment: each after the first overlaps the one before.
        let problems = resealed(sealed(), |d| {
            let first = d.operations[0].clone();
            d.operations = vec![first; 25];
        });
        assert_eq!(problems.len(), 21, "{problems:?}");
        assert!(problems[..20].iter().all(|p| p.contains("starts before the previous call ended")));
        assert_eq!(problems[20], "and 4 more problems");
    }
}

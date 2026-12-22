//! Schema 1. Keep domain aggregates and free-form driver messages off the wire.
use super::replay::Operation;
use crate::{
    BackendError, Capabilities, Celsius, ClockDomain, DeviceError, DeviceId, DeviceInfo, FanCaps, FanReading,
    Mhz, MhzOffset, Milliwatts, OffsetCaps, Percent, PerfLimiter, PowerLimitCaps, Rpm, Telemetry,
    TuningState, Vendor,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Write;

pub(super) const SCHEMA: u32 = 1;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Document {
    pub recording_schema: u32,
    pub discovery: Observation<usize>,
    pub info: Observation<Info>,
    pub capabilities: Observation<Result<Limits, Failure>>,
    pub telemetry: Observation<Result<Sample, Failure>>,
}

/// One segment of a timed recording, as `sol record` writes it. The writer and the reader share
/// these types, so the checksum both compute covers the same serialization.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Timed {
    pub recording_schema: u32,
    /// Shared by every segment of one capture, and by no other capture.
    pub recording_id: String,
    /// From 1, in the order the segments were written.
    pub segment: u32,
    /// The checksum of the segment before this one; `None` only for segment 1.
    pub previous_sha256: Option<String>,
    /// Whether `backends` was observed in this segment or copied from segment 1.
    pub context: Context,
    /// Present when capture kept to a storage budget.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retention: Option<Retention>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<Selection>,
    pub backends: Vec<Runtime>,
    pub samples: Vec<Poll>,
    pub stop: Stop,
    pub sha256: String,
}

impl Timed {
    pub fn capabilities<'a>(&'a self, card: &'a Card) -> &'a Observation<Result<Limits, Failure>> {
        self.selection
            .as_ref()
            .and_then(|s| s.refreshed.get(&card.info.value.id))
            .unwrap_or(&card.capabilities)
    }

    pub fn checksum(&self) -> serde_json::Result<String> {
        let mut checksum = Checksum::new(&self.header())?;
        self.samples.iter().try_for_each(|poll| checksum.sample(poll))?;
        checksum.finish(self.stop)
    }

    pub fn header(&self) -> Header<'_> {
        Header {
            recording_schema: self.recording_schema,
            recording_id: &self.recording_id,
            segment: self.segment,
            previous_sha256: self.previous_sha256.as_deref(),
            context: self.context,
            retention: self.retention,
            selection: self.selection.as_ref(),
            backends: &self.backends,
        }
    }
}

/// The fields of a segment before its samples, in the order they are written and hashed.
#[derive(Debug, Serialize)]
pub(super) struct Header<'a> {
    pub recording_schema: u32,
    pub recording_id: &'a str,
    pub segment: u32,
    pub previous_sha256: Option<&'a str>,
    pub context: Context,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retention: Option<Retention>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection: Option<&'a Selection>,
    pub backends: &'a [Runtime],
}

/// The source chain ends at this checksum, before the selection was sealed.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Selection {
    /// Last capability read before the selection, for sampled GPUs rediscovered since opening.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub refreshed: std::collections::BTreeMap<String, Observation<Result<Limits, Failure>>>,
    pub from_seconds: u64,
    pub to_seconds: u64,
    pub last_segment: u32,
    pub source_sha256: String,
}

/// Rolling retention, as of when a segment began: the storage budget the capture keeps to, and
/// how many of its oldest segments it had discarded to stay within it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Retention {
    pub max_storage_bytes: u64,
    pub discarded: u32,
}

/// Segment 1 observes discovery. Each later segment carries a copy, so it can be read and
/// replayed on its own, marked so nothing counts it as a fresh observation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Context {
    Observed,
    Inherited,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Runtime {
    pub name: String,
    pub initialization: Observation<Result<(), RuntimeFailure>>,
    pub discovery: Option<Observation<Result<usize, RuntimeFailure>>>,
    pub devices: Vec<Card>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Card {
    pub info: Observation<Info>,
    pub capabilities: Observation<Result<Limits, Failure>>,
}

/// One poll: discovery run again where it was due, then a reading of every GPU sampled.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Poll {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rediscoveries: Vec<Rediscovery>,
    pub readings: Vec<Reading>,
}

/// Discovery run again on a backend while one of its GPUs is lost.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Rediscovery {
    pub backend: String,
    /// The pseudonym of each GPU the backend listed, in its order.
    pub discovery: Observation<Result<Vec<String>, RuntimeFailure>>,
    /// Each GPU listed that capture doesn't read through a working handle, with its info and
    /// capabilities read again, in the order the backend listed them: a lost GPU, under its
    /// pseudonym, and one discovery didn't list when it opened, which isn't sampled, under the
    /// pseudonym it got the first time discovery ran again listed it.
    pub refreshed: Vec<Card>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Reading {
    pub id: String,
    pub telemetry: Observation<Result<Sample, Failure>>,
    pub tuning_state: Observation<Result<Settings, Failure>>,
    pub fan_targets: Observation<Result<Vec<Option<Percent>>, Failure>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Stop {
    Complete,
    /// Capture was asked to stop early, as by Ctrl+C.
    Interrupted,
    /// The next sample didn't fit, so it opens the next segment.
    Rotated,
    /// A sample wouldn't fit even an empty segment, so capture couldn't go on.
    SizeLimit,
    /// Copied from an unfinished segment after capture stopped unexpectedly: the samples
    /// before the point it stopped, and nothing after.
    Recovered,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RuntimeFailure {
    NotPresent,
    NotReady,
    Unavailable,
    Init,
}

impl From<&BackendError> for RuntimeFailure {
    fn from(error: &BackendError) -> Self {
        match error {
            BackendError::NotPresent(_) => Self::NotPresent,
            BackendError::NotReady(_) => Self::NotReady,
            BackendError::Unavailable(_) => Self::Unavailable,
            BackendError::Init(_) => Self::Init,
        }
    }
}

impl From<RuntimeFailure> for BackendError {
    fn from(failure: RuntimeFailure) -> Self {
        let redacted = "redacted".to_owned();
        match failure {
            RuntimeFailure::NotPresent => Self::NotPresent(redacted),
            RuntimeFailure::NotReady => Self::NotReady(redacted),
            RuntimeFailure::Unavailable => Self::Unavailable(redacted),
            RuntimeFailure::Init => Self::Init(redacted),
        }
    }
}

impl RuntimeFailure {
    pub fn describe(self) -> &'static str {
        match self {
            Self::NotPresent => "not present",
            Self::NotReady => "not ready",
            Self::Unavailable => "unavailable",
            Self::Init => "failed to initialise",
        }
    }
}

/// A recording of one authorised selftest, as `sol selftest --record` writes it: every call the
/// selftest made to its one GPU, in order. The writer and the reader both seal it through
/// [`Selftest::checksum`].
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Selftest {
    pub recording_schema: u32,
    pub kind: Kind,
    pub recording_id: String,
    pub backend: String,
    pub gpu: Info,
    pub operations: Vec<Observation<Call>>,
    pub stop: SelftestStop,
    pub sha256: String,
}

/// The fields of a selftest recording that its checksum covers: all but `sha256`.
#[derive(Serialize)]
struct Unsealed<'a> {
    recording_schema: u32,
    kind: Kind,
    recording_id: &'a str,
    backend: &'a str,
    gpu: &'a Info,
    operations: &'a [Observation<Call>],
    stop: SelftestStop,
}

impl Selftest {
    /// The SHA-256 of the recording's compact JSON without its `sha256` field.
    pub fn checksum(&self) -> serde_json::Result<String> {
        // Every field but the checksum itself, named so a field added later can't go unsealed.
        let Self { recording_schema, kind, recording_id, backend, gpu, operations, stop, sha256: _ } = self;
        let unsealed = Unsealed {
            recording_schema: *recording_schema,
            kind: *kind,
            recording_id,
            backend,
            gpu,
            operations,
            stop: *stop,
        };
        let mut hash = Hasher::default();
        serde_json::to_writer(&mut hash, &unsealed)?;
        Ok(hash.hex())
    }
}

/// What a recording holds, where it isn't a timed recording's segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Kind {
    Selftest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum SelftestStop {
    /// The selftest ran every step it planned.
    Complete,
    /// The selftest was cancelled, as by Ctrl+C, after the step under way.
    Interrupted,
    /// The recording reached its cap of calls, so the selftest's later calls aren't in it.
    SizeLimit,
    /// The selftest stopped before its first step, because reading the GPU failed.
    Aborted,
}

/// One call to the GPU, with its exact arguments and what the driver returned.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "call", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Call {
    Capabilities { result: Result<Limits, Failure> },
    Telemetry { result: Result<Sample, Failure> },
    TuningState { result: Result<Settings, Failure> },
    FanTargets { result: Result<Vec<Option<Percent>>, Failure> },
    SetPowerLimit { limit: Milliwatts, result: Result<(), Failure> },
    SetClockOffset { domain: ClockDomain, offset: MhzOffset, result: Result<(), Failure> },
    SetFanDuty { duty: Percent, result: Result<(), Failure> },
    SetFansAuto { result: Result<(), Failure> },
}

impl From<&Operation> for Call {
    fn from(operation: &Operation) -> Self {
        fn wire<T: Clone, W: From<T>>(r: &crate::DeviceResult<T>) -> Result<W, Failure> {
            r.clone().map(Into::into).map_err(Into::into)
        }
        let done = |r: &crate::DeviceResult<()>| r.clone().map_err(Failure::from);
        match operation {
            Operation::Capabilities(r) => Self::Capabilities { result: wire(r) },
            Operation::Telemetry(r) => Self::Telemetry { result: wire(r) },
            Operation::TuningState(r) => Self::TuningState { result: wire(r) },
            Operation::FanTargets(r) => Self::FanTargets { result: r.clone().map_err(Into::into) },
            Operation::SetPowerLimit(limit, r) => Self::SetPowerLimit { limit: *limit, result: done(r) },
            Operation::SetClockOffset(domain, offset, r) => {
                Self::SetClockOffset { domain: *domain, offset: *offset, result: done(r) }
            }
            Operation::SetFanDuty(duty, r) => Self::SetFanDuty { duty: *duty, result: done(r) },
            Operation::SetFansAuto(r) => Self::SetFansAuto { result: done(r) },
        }
    }
}

impl From<Call> for Operation {
    fn from(call: Call) -> Self {
        fn domain<W, T: From<W>>(r: Result<W, Failure>) -> crate::DeviceResult<T> {
            r.map(Into::into).map_err(Into::into)
        }
        match call {
            Call::Capabilities { result } => Self::Capabilities(domain(result)),
            Call::Telemetry { result } => Self::Telemetry(domain(result)),
            Call::TuningState { result } => Self::TuningState(domain(result)),
            Call::FanTargets { result } => Self::FanTargets(result.map_err(Into::into)),
            Call::SetPowerLimit { limit, result } => Self::SetPowerLimit(limit, result.map_err(Into::into)),
            Call::SetClockOffset { domain: d, offset, result } => {
                Self::SetClockOffset(d, offset, result.map_err(Into::into))
            }
            Call::SetFanDuty { duty, result } => Self::SetFanDuty(duty, result.map_err(Into::into)),
            Call::SetFansAuto { result } => Self::SetFansAuto(result.map_err(Into::into)),
        }
    }
}

/// A SHA-256 that JSON can be written into: `sha2`'s hasher isn't an `io::Write`.
#[derive(Default)]
struct Hasher(Sha256);

impl Hasher {
    /// The digest as 64 lowercase hex digits.
    fn hex(self) -> String {
        self.0.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
    }
}

impl Write for Hasher {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.update(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The SHA-256 of a segment's compact JSON without its `sha256` field. The writer feeds it as
/// it streams; the reader feeds it the parsed document.
pub(super) struct Checksum {
    hash: Hasher,
    samples: usize,
}

impl Checksum {
    pub fn new(header: &Header<'_>) -> serde_json::Result<Self> {
        let mut hash = Hasher::default();
        let head = serde_json::to_vec(header)?;
        // The header's closing brace gives way to the samples.
        let fields = head.strip_suffix(b"}").ok_or_else(|| {
            serde_json::Error::io(std::io::Error::other("the segment header isn't a JSON object"))
        })?;
        hash.0.update(fields);
        write!(hash, ",\"samples\":[").map_err(serde_json::Error::io)?;
        Ok(Self { hash, samples: 0 })
    }

    pub fn sample(&mut self, poll: &Poll) -> serde_json::Result<()> {
        if self.samples > 0 {
            self.hash.0.update(b",");
        }
        self.samples += 1;
        serde_json::to_writer(&mut self.hash, poll)
    }

    pub fn finish(mut self, stop: Stop) -> serde_json::Result<String> {
        self.hash.0.update(b"],\"stop\":");
        serde_json::to_writer(&mut self.hash, &stop)?;
        self.hash.0.update(b"}");
        Ok(self.hash.hex())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Observation<T> {
    pub start_ns: u64,
    pub duration_ns: u64,
    pub value: T,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Info {
    pub id: String,
    pub vendor: Vendor,
    pub name: String,
    pub architecture: Option<String>,
    pub driver_version: Option<String>,
    pub vbios_version: Option<String>,
}

impl From<Info> for DeviceInfo {
    fn from(info: Info) -> Self {
        Self {
            id: DeviceId(info.id),
            vendor: info.vendor,
            name: info.name,
            architecture: info.architecture,
            driver_version: info.driver_version,
            vbios_version: info.vbios_version,
            pci_bus_id: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Failure {
    NotSupported,
    NoPermission,
    InvalidValue,
    Lost,
    Other,
}

impl From<DeviceError> for Failure {
    fn from(e: DeviceError) -> Self {
        match e {
            DeviceError::NotSupported => Self::NotSupported,
            DeviceError::NoPermission => Self::NoPermission,
            DeviceError::InvalidValue(_) => Self::InvalidValue,
            DeviceError::Lost => Self::Lost,
            DeviceError::Other(_) => Self::Other,
        }
    }
}

impl Failure {
    pub fn describe(self) -> &'static str {
        match self {
            Self::NotSupported => "not supported",
            Self::NoPermission => "no permission",
            Self::InvalidValue => "invalid value",
            Self::Lost => "lost",
            Self::Other => "other error",
        }
    }
}

impl From<Failure> for DeviceError {
    fn from(e: Failure) -> Self {
        match e {
            Failure::NotSupported => Self::NotSupported,
            Failure::NoPermission => Self::NoPermission,
            Failure::InvalidValue => Self::InvalidValue("redacted".into()),
            Failure::Lost => Self::Lost,
            Failure::Other => Self::Other("redacted".into()),
        }
    }
}

// List the schema's fields explicitly. New domain fields must be considered
// when reconstructing a device and cannot silently enter an existing fixture.
macro_rules! snapshot_fields {
    (@field $v:expr, optional) => { $v.map(Into::into) };
    (@field $v:expr, list) => { $v.into_iter().map(Into::into).collect() };
    (@field $v:expr) => { $v };
    ($wire:ident, $domain:ident, { $($field:ident: $ty:ty $(=> $kind:ident)?),* $(,)? }) => {
        #[derive(Clone, Debug, Serialize, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub(super) struct $wire { $($field: $ty),* }

        impl From<$domain> for $wire {
            fn from(value: $domain) -> Self {
                Self { $($field: snapshot_fields!(@field value.$field $(, $kind)?)),* }
            }
        }

        impl From<$wire> for $domain {
            fn from(value: $wire) -> Self {
                Self { $($field: snapshot_fields!(@field value.$field $(, $kind)?)),* }
            }
        }
    };
}

snapshot_fields!(PowerRange, PowerLimitCaps, {
    min: Milliwatts, max: Milliwatts, default: Milliwatts,
});
snapshot_fields!(OffsetRange, OffsetCaps, {
    min: MhzOffset, max: MhzOffset,
});
snapshot_fields!(FanRange, FanCaps, {
    count: u32, min_duty: Percent, max_duty: Percent,
});
snapshot_fields!(FanSample, FanReading, {
    index: u32, duty: Option<Percent>, rpm: Option<Rpm>,
});
snapshot_fields!(Settings, TuningState, {
    power_limit: Option<Milliwatts>,
    core_offset: Option<MhzOffset>,
    memory_offset: Option<MhzOffset>,
});

snapshot_fields!(Limits, Capabilities, {
    power_limit: Option<PowerRange> => optional,
    core_offset: Option<OffsetRange> => optional,
    memory_offset: Option<OffsetRange> => optional,
    fans: Option<FanRange> => optional,
    slowdown_temp: Option<Celsius>,
    shutdown_temp: Option<Celsius>,
});

snapshot_fields!(Sample, Telemetry, {
    gpu_temp: Option<Celsius>,
    core_clock: Option<Mhz>,
    memory_clock: Option<Mhz>,
    power_draw: Option<Milliwatts>,
    power_limit: Option<Milliwatts>,
    gpu_utilization: Option<Percent>,
    memory_utilization: Option<Percent>,
    vram_used_bytes: Option<u64>,
    vram_total_bytes: Option<u64>,
    fans: Vec<FanSample> => list,
    limiters: Vec<PerfLimiter>,
    pstate: Option<u8>,
});

//! Schema 1. Keep domain aggregates and free-form driver messages off the wire.
use crate::{
    BackendError, Capabilities, Celsius, DeviceError, DeviceId, DeviceInfo, FanCaps, FanReading, Mhz,
    MhzOffset, Milliwatts, OffsetCaps, Percent, PerfLimiter, PowerLimitCaps, Rpm, Telemetry, TuningState,
    Vendor,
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

/// A timed recording, as `sol record` writes it. The writer and the reader share these types,
/// so the checksum both compute covers the same serialization.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Timed {
    pub recording_schema: u32,
    pub backends: Vec<Runtime>,
    pub samples: Vec<Vec<Reading>>,
    pub stop: Stop,
    pub sha256: String,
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
    SizeLimit,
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

/// The SHA-256 of a timed document's compact JSON without its `sha256` field. The writer
/// feeds it as it streams; the reader feeds it the parsed document.
pub(super) struct Checksum {
    hash: Sha256,
    samples: usize,
}

impl Checksum {
    pub fn new(backends: &[Runtime]) -> serde_json::Result<Self> {
        let mut hash = Sha256::new();
        write!(hash, "{{\"recording_schema\":{SCHEMA},\"backends\":").map_err(serde_json::Error::io)?;
        serde_json::to_writer(&mut hash, backends)?;
        hash.update(b",\"samples\":[");
        Ok(Self { hash, samples: 0 })
    }

    pub fn sample(&mut self, frame: &[Reading]) -> serde_json::Result<()> {
        if self.samples > 0 {
            self.hash.update(b",");
        }
        self.samples += 1;
        serde_json::to_writer(&mut self.hash, frame)
    }

    pub fn finish(mut self, stop: Stop) -> serde_json::Result<String> {
        self.hash.update(b"],\"stop\":");
        serde_json::to_writer(&mut self.hash, &stop)?;
        self.hash.update(b"}");
        Ok(format!("{:x}", self.hash.finalize()))
    }
}

#[derive(Debug, Serialize, Deserialize)]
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

//! Schema 1. Keep domain aggregates and free-form driver messages off the wire.
use crate::{
    Capabilities, Celsius, DeviceError, DeviceId, DeviceInfo, FanCaps, FanReading, Mhz, MhzOffset,
    Milliwatts, OffsetCaps, Percent, PerfLimiter, PowerLimitCaps, Rpm, Telemetry, TuningState, Vendor,
};
use serde::{Deserialize, Serialize};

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

#[derive(Debug, Clone, Serialize, Deserialize)]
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

//! A read-only, single-GPU recording. Capture observes one discovery and one
//! set of reads. Replay presents those observations through the backend API.

mod capture;
mod timed;
mod v1;

pub use timed::TimedCapture;
pub const RECORDING_SCHEMA: u32 = v1::SCHEMA;

use crate::{
    Backend, BackendError, Capabilities, ClockDomain, DeviceError, DeviceInfo, DeviceResult, GpuDevice,
    MhzOffset, Milliwatts, Percent, Telemetry, TuningState,
};

/// A portable snapshot. Only the versioned representation crosses the JSON boundary.
#[derive(Debug)]
pub struct Snapshot(v1::Document);

#[derive(Debug, thiserror::Error)]
pub enum SnapshotError {
    #[error(transparent)]
    Discovery(#[from] BackendError),
    #[error("expected one GPU, discovered {0}")]
    DeviceCount(usize),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("unsupported recording schema {0}")]
    Schema(u32),
}

impl Snapshot {
    pub fn to_json(&self) -> Result<String, SnapshotError> {
        Ok(serde_json::to_string_pretty(&self.0)?)
    }

    pub fn from_json(json: &str) -> Result<Self, SnapshotError> {
        let doc: v1::Document = serde_json::from_str(json)?;
        if doc.recording_schema != v1::SCHEMA {
            return Err(SnapshotError::Schema(doc.recording_schema));
        }
        if doc.discovery.value != 1 {
            return Err(SnapshotError::DeviceCount(doc.discovery.value));
        }
        Ok(Self(doc))
    }
}

impl Backend for Snapshot {
    fn name(&self) -> &'static str {
        "replay"
    }

    fn devices(&mut self) -> Result<Vec<Box<dyn GpuDevice>>, BackendError> {
        Ok(vec![Box::new(ReplayDevice {
            info: self.0.info.value.clone().into(),
            caps: self.0.capabilities.value.clone().map(Into::into).map_err(Into::into),
            sample: self.0.telemetry.value.clone().map(Into::into).map_err(Into::into),
        })])
    }
}

#[derive(Debug)]
struct ReplayDevice {
    info: DeviceInfo,
    caps: DeviceResult<Capabilities>,
    sample: DeviceResult<Telemetry>,
}

impl GpuDevice for ReplayDevice {
    fn info(&self) -> &DeviceInfo {
        &self.info
    }
    fn capabilities(&self) -> DeviceResult<Capabilities> {
        self.caps.clone()
    }
    fn telemetry(&self) -> DeviceResult<Telemetry> {
        self.sample.clone()
    }
    fn tuning_state(&self) -> DeviceResult<TuningState> {
        Err(DeviceError::NotSupported)
    }
    fn set_power_limit(&mut self, _: Milliwatts) -> DeviceResult<()> {
        Err(DeviceError::NotSupported)
    }
    fn set_clock_offset(&mut self, _: ClockDomain, _: MhzOffset) -> DeviceResult<()> {
        Err(DeviceError::NotSupported)
    }
    fn set_fan_duty(&mut self, _: Percent) -> DeviceResult<()> {
        Err(DeviceError::NotSupported)
    }
    fn set_fans_auto(&mut self) -> DeviceResult<()> {
        Err(DeviceError::NotSupported)
    }
}

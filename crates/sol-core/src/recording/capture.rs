use super::{
    Snapshot, SnapshotError,
    v1::{self, Observation},
};
use crate::{
    Backend, BackendError, Capabilities, ClockDomain, DeviceInfo, DeviceResult, GpuDevice, MhzOffset,
    Milliwatts, Percent, Telemetry, TuningState,
};
use std::{
    hash::{BuildHasher, RandomState},
    sync::{Arc, Mutex},
    time::Instant,
};

impl Snapshot {
    /// Read a single device once. Discovery errors are returned to the caller.
    /// Device errors are themselves observations and survive replay.
    pub fn capture(source: &mut dyn Backend) -> Result<Self, SnapshotError> {
        let clock = Clock::new();
        let mut backend = Measured { inner: source, clock: clock.clone() };
        let devices = backend.devices()?;
        let discovery = clock.observation(devices.len());
        let [gpu] = devices.as_slice() else {
            return Err(SnapshotError::DeviceCount(devices.len()));
        };
        let info = gpu.info();
        // Even a model or version can contain a backend's fallback identifier.
        let public = |s: &str| {
            let identifier = info.id.0.strip_prefix("nvidia:").unwrap_or(&info.id.0);
            let safe =
                s.chars().all(|c| c.is_alphanumeric() || " ._()-+".contains(c)) && !s.contains(identifier);
            if safe { s.to_owned() } else { "redacted".to_owned() }
        };
        let info = clock.observation(v1::Info {
            id: format!("gpu:{:016x}", RandomState::new().hash_one(())),
            vendor: info.vendor,
            name: public(&info.name),
            architecture: info.architecture.as_deref().map(public),
            driver_version: info.driver_version.as_deref().map(public),
            vbios_version: info.vbios_version.as_deref().map(public),
        });
        let capabilities = clock.observation(gpu.capabilities().map(Into::into).map_err(Into::into));
        let telemetry = clock.observation(gpu.telemetry().map(Into::into).map_err(Into::into));
        Ok(Self(v1::Document { recording_schema: v1::SCHEMA, discovery, info, capabilities, telemetry }))
    }
}

// Snapshot capture is synchronous: read each timing before the next call.
// The boxed device outlives the discovery call, so both wrappers share the clock.
#[derive(Debug, Clone)]
struct Clock {
    origin: Instant,
    last: Arc<Mutex<(u64, u64)>>,
}

impl Clock {
    fn new() -> Self {
        Self { origin: Instant::now(), last: Arc::default() }
    }
    fn measure<T>(&self, read: impl FnOnce() -> T) -> T {
        let start = Instant::now();
        let value = read();
        let duration = start.elapsed();
        *self.last.lock().unwrap_or_else(|e| e.into_inner()) =
            ((start - self.origin).as_nanos() as u64, duration.as_nanos() as u64);
        value
    }
    fn observation<T>(&self, value: T) -> Observation<T> {
        let (start_ns, duration_ns) = *self.last.lock().unwrap_or_else(|e| e.into_inner());
        Observation { start_ns, duration_ns, value }
    }
}

#[derive(Debug)]
struct Measured<T> {
    inner: T,
    clock: Clock,
}

impl Backend for Measured<&mut dyn Backend> {
    fn name(&self) -> &'static str {
        self.inner.name()
    }
    fn devices(&mut self) -> Result<Vec<Box<dyn GpuDevice>>, BackendError> {
        let devices = self.clock.measure(|| self.inner.devices())?;
        Ok(devices
            .into_iter()
            .map(|inner| Box::new(Measured { inner, clock: self.clock.clone() }) as Box<dyn GpuDevice>)
            .collect())
    }
}

impl GpuDevice for Measured<Box<dyn GpuDevice>> {
    fn info(&self) -> &DeviceInfo {
        self.clock.measure(|| self.inner.info())
    }
    fn capabilities(&self) -> DeviceResult<Capabilities> {
        self.clock.measure(|| self.inner.capabilities())
    }
    fn telemetry(&self) -> DeviceResult<Telemetry> {
        self.clock.measure(|| self.inner.telemetry())
    }
    fn tuning_state(&self) -> DeviceResult<TuningState> {
        self.inner.tuning_state()
    }
    fn fan_targets(&self) -> DeviceResult<Vec<Option<Percent>>> {
        self.inner.fan_targets()
    }
    fn set_power_limit(&mut self, limit: Milliwatts) -> DeviceResult<()> {
        self.inner.set_power_limit(limit)
    }
    fn set_clock_offset(&mut self, domain: ClockDomain, offset: MhzOffset) -> DeviceResult<()> {
        self.inner.set_clock_offset(domain, offset)
    }
    fn set_fan_duty(&mut self, duty: Percent) -> DeviceResult<()> {
        self.inner.set_fan_duty(duty)
    }
    fn set_fans_auto(&mut self) -> DeviceResult<()> {
        self.inner.set_fans_auto()
    }
}

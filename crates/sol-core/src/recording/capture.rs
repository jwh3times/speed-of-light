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
        let info = clock.observation(redact(info));
        let capabilities = clock.observation(gpu.capabilities().map(Into::into).map_err(Into::into));
        let telemetry = clock.observation(gpu.telemetry().map(Into::into).map_err(Into::into));
        Ok(Self(v1::Document { recording_schema: v1::SCHEMA, discovery, info, capabilities, telemetry }))
    }
}

// Prefer dropping unfamiliar metadata to publishing arbitrary driver text.
pub(super) fn redact(info: &DeviceInfo) -> v1::Info {
    let identifier = info.id.0.split_once(':').map_or(info.id.0.as_str(), |(_, id)| id);
    let public = |s: &str, allowed: bool| {
        // A short numeric simulator index also occurs in ordinary version numbers.
        let embeds_id = !identifier.chars().all(|c| c.is_ascii_digit())
            && s.to_lowercase().contains(&identifier.to_lowercase());
        if allowed && !embeds_id { s.to_owned() } else { REDACTED.to_owned() }
    };
    let public_version = |s: &str| public(s, version(s));
    v1::Info {
        id: format!("gpu:{:016x}", RandomState::new().hash_one(())),
        vendor: info.vendor,
        name: public(&info.name, model_name(&info.name)),
        architecture: info.architecture.as_deref().map(|s| public(s, architecture(s))),
        driver_version: info.driver_version.as_deref().map(public_version),
        vbios_version: info.vbios_version.as_deref().map(public_version),
    }
}

/// What redaction writes in place of a value it won't publish.
pub(super) const REDACTED: &str = "redacted";

/// A pseudonym as `redact` writes it.
pub(super) fn pseudonym(id: &str) -> bool {
    id.strip_prefix("gpu:").is_some_and(|hex| lower_hex(hex, 16))
}

/// Exactly `digits` lowercase hexadecimal digits, as `{:x}` writes them.
pub(super) fn lower_hex(s: &str, digits: usize) -> bool {
    s.len() == digits && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(super) fn version(s: &str) -> bool {
    s.contains('.') && s.chars().all(|c| c.is_ascii_hexdigit() || c == '.')
}

pub(super) fn architecture(s: &str) -> bool {
    matches!(
        s,
        "Simulated"
            | "Kepler"
            | "Maxwell"
            | "Pascal"
            | "Volta"
            | "Turing"
            | "Ampere"
            | "Ada"
            | "Ada Lovelace"
            | "Hopper"
            | "Blackwell"
    )
}

pub(super) fn model_name(name: &str) -> bool {
    let mut words = name.split(' ');
    matches!(
        words.next(),
        Some(
            "Simulated"
                | "Model"
                | "NVIDIA"
                | "GeForce"
                | "Quadro"
                | "Tesla"
                | "AMD"
                | "Radeon"
                | "Intel"
                | "RTX"
        )
    ) && words.all(|word| {
        // Permit paired model variants such as A/B without accepting paths.
        matches!(word.as_bytes(), [b'A'..=b'Z', b'/', b'A'..=b'Z'])
            || word.chars().all(|c| c.is_alphanumeric() || "._()-+™®".contains(c))
    })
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

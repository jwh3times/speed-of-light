//! Read-only observations for timed capture. Runtime handles stay out of the wire types.

use super::{
    capture::redact,
    v1::{self, Failure, Observation},
};
use crate::{Backend, BackendError, GpuDevice, Percent};
use serde::Serialize;
use std::time::Instant;

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum RuntimeFailure {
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

#[derive(Debug, Serialize)]
struct Runtime {
    name: &'static str,
    initialization: Observation<Result<(), RuntimeFailure>>,
    discovery: Option<Observation<Result<usize, RuntimeFailure>>>,
    devices: Vec<Card>,
}

#[derive(Debug, Serialize)]
struct Card {
    info: Observation<v1::Info>,
    capabilities: Observation<Result<v1::Limits, Failure>>,
}

#[derive(Serialize)]
struct Reading<'a> {
    id: &'a str,
    telemetry: Observation<Result<v1::Sample, Failure>>,
    tuning_state: Observation<Result<v1::Settings, Failure>>,
    fan_targets: Observation<Result<Vec<Option<Percent>>, Failure>>,
}

fn observe<T, U>(origin: Instant, read: impl FnOnce() -> T, encode: impl FnOnce(T) -> U) -> Observation<U> {
    let start = Instant::now();
    let result = read();
    let duration_ns = start.elapsed().as_nanos() as u64;
    Observation { start_ns: (start - origin).as_nanos() as u64, duration_ns, value: encode(result) }
}

/// Capture discovery once, then sample each enumerated GPU on the caller's schedule.
#[derive(Debug)]
pub struct TimedCapture {
    origin: Instant,
    backends: Vec<Runtime>,
    devices: Vec<Box<dyn GpuDevice>>,
}

impl Default for TimedCapture {
    fn default() -> Self {
        Self { origin: Instant::now(), backends: Vec::new(), devices: Vec::new() }
    }
}

impl TimedCapture {
    /// Use a fixed backend label. Raw runtime errors never enter the recording.
    pub fn open(
        &mut self,
        name: &'static str,
        open: impl FnOnce() -> Result<Box<dyn Backend>, BackendError>,
    ) {
        let init = observe(self.origin, open, |result| result);
        let mut runtime = Runtime {
            name,
            initialization: Observation {
                start_ns: init.start_ns,
                duration_ns: init.duration_ns,
                value: init.value.as_ref().map(|_| ()).map_err(Into::into),
            },
            discovery: None,
            devices: Vec::new(),
        };
        if let Ok(mut backend) = init.value {
            let found = observe(self.origin, || backend.devices(), |result| result);
            runtime.discovery = Some(Observation {
                start_ns: found.start_ns,
                duration_ns: found.duration_ns,
                value: found.value.as_ref().map(Vec::len).map_err(Into::into),
            });
            if let Ok(devices) = found.value {
                for gpu in devices {
                    runtime.devices.push(Card {
                        info: observe(self.origin, || gpu.info(), redact),
                        capabilities: observe(
                            self.origin,
                            || gpu.capabilities(),
                            |r| r.map(Into::into).map_err(Into::into),
                        ),
                    });
                    self.devices.push(gpu);
                }
            }
        }
        self.backends.push(runtime);
    }

    pub fn backends(&self) -> impl Serialize + '_ {
        &self.backends
    }

    pub fn sample(&self) -> impl Serialize + '_ {
        self.backends
            .iter()
            .flat_map(|backend| &backend.devices)
            .zip(&self.devices)
            .map(|(card, gpu)| Reading {
                id: &card.info.value.id,
                telemetry: observe(
                    self.origin,
                    || gpu.telemetry(),
                    |r| r.map(Into::into).map_err(Into::into),
                ),
                tuning_state: observe(
                    self.origin,
                    || gpu.tuning_state(),
                    |r| r.map(Into::into).map_err(Into::into),
                ),
                fan_targets: observe(self.origin, || gpu.fan_targets(), |r| r.map_err(Into::into)),
            })
            .collect::<Vec<_>>()
    }
}

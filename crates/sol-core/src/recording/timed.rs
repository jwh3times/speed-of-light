//! Read-only observations for timed capture. Runtime handles stay out of the wire types.

use super::{
    capture::redact,
    v1::{self, Failure, Observation},
};
use crate::{Backend, BackendError, GpuDevice, Percent};
use serde::Serialize;
use std::{
    io::{self, Write},
    time::Instant,
};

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
    #[serde(skip)]
    gpu: Box<dyn GpuDevice>,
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

// Retain the live handle for subsequent calls, but only its summary for the file.
fn runtime_call<T, U>(
    origin: Instant,
    call: impl FnOnce() -> Result<T, BackendError>,
    summary: impl FnOnce(&T) -> U,
) -> (Option<T>, Observation<Result<U, RuntimeFailure>>) {
    let mut handle = None;
    let observation = observe(origin, call, |result| {
        let value = result.as_ref().map(summary).map_err(Into::into);
        handle = result.ok();
        value
    });
    (handle, observation)
}

/// Capture discovery once, then sample each enumerated GPU on the caller's schedule.
#[derive(Debug)]
pub struct TimedCapture {
    origin: Instant,
    backends: Vec<Runtime>,
}

impl Default for TimedCapture {
    fn default() -> Self {
        Self { origin: Instant::now(), backends: Vec::new() }
    }
}

impl TimedCapture {
    /// Use a fixed backend label. Raw runtime errors never enter the recording.
    pub fn open(
        &mut self,
        name: &'static str,
        open: impl FnOnce() -> Result<Box<dyn Backend>, BackendError>,
    ) {
        let (backend, initialization) = runtime_call(self.origin, open, |_| ());
        let mut runtime = Runtime { name, initialization, discovery: None, devices: Vec::new() };
        if let Some(mut backend) = backend {
            let (devices, discovery) = runtime_call(self.origin, || backend.devices(), Vec::len);
            runtime.discovery = Some(discovery);
            if let Some(devices) = devices {
                for gpu in devices {
                    runtime.devices.push(Card {
                        info: observe(self.origin, || gpu.info(), redact),
                        capabilities: observe(
                            self.origin,
                            || gpu.capabilities(),
                            |r| r.map(Into::into).map_err(Into::into),
                        ),
                        gpu,
                    });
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
            .map(|card| Reading {
                id: &card.info.value.id,
                telemetry: observe(
                    self.origin,
                    || card.gpu.telemetry(),
                    |r| r.map(Into::into).map_err(Into::into),
                ),
                tuning_state: observe(
                    self.origin,
                    || card.gpu.tuning_state(),
                    |r| r.map(Into::into).map_err(Into::into),
                ),
                fan_targets: observe(self.origin, || card.gpu.fan_targets(), |r| r.map_err(Into::into)),
            })
            .collect::<Vec<_>>()
    }

    /// Encode one schema-1 document. The caller schedules each poll and owns
    /// publication. A false result means the next complete sample did not fit.
    pub fn write_to(
        &self,
        out: &mut impl Write,
        limit: usize,
        mut poll: impl FnMut() -> bool,
    ) -> io::Result<bool> {
        const FINISHED: &str = "\n  ],\n  \"stop\": \"complete\"\n}\n";
        const FULL: &str = "\n  ],\n  \"stop\": \"size_limit\"\n}\n";
        let header = format!(
            "{{\n  \"recording_schema\": {},\n  \"backends\": {},\n  \"samples\": [",
            v1::SCHEMA,
            serde_json::to_string_pretty(&self.backends)?.replace('\n', "\n  ")
        );
        let mut remaining = limit
            .checked_sub(header.len() + FULL.len())
            .ok_or_else(|| io::Error::other("discovery exceeds the recording size limit"))?;
        out.write_all(header.as_bytes())?;
        let mut separator = "\n    ";
        while poll() {
            let frame = serde_json::to_string_pretty(&self.sample())?.replace('\n', "\n    ");
            let needed = separator.len() + frame.len();
            if needed > remaining {
                out.write_all(FULL.as_bytes())?;
                return Ok(false);
            }
            out.write_all(separator.as_bytes())?;
            out.write_all(frame.as_bytes())?;
            remaining -= needed;
            separator = ",\n    ";
        }
        out.write_all(FINISHED.as_bytes())?;
        Ok(true)
    }
}

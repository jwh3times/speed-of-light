//! Read-only observations for timed capture. Runtime handles stay out of the wire types.

use super::{
    capture::redact,
    v1::{self, Card, Checksum, Observation, Reading, Runtime, RuntimeFailure, Stop},
};
use crate::{Backend, BackendError, GpuDevice};
use serde::Serialize;
use std::{
    io::{self, Write},
    time::Instant,
};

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
    /// Each discovered GPU with its pseudonym, in discovery order.
    gpus: Vec<(String, Box<dyn GpuDevice>)>,
}

impl Default for TimedCapture {
    fn default() -> Self {
        Self { origin: Instant::now(), backends: Vec::new(), gpus: Vec::new() }
    }
}

impl TimedCapture {
    /// Use a fixed backend label from [`super::BACKEND_LABELS`]. Raw runtime errors never enter
    /// the recording.
    pub fn open(
        &mut self,
        name: &'static str,
        open: impl FnOnce() -> Result<Box<dyn Backend>, BackendError>,
    ) {
        let (backend, initialization) = runtime_call(self.origin, open, |_| ());
        let mut runtime =
            Runtime { name: name.to_owned(), initialization, discovery: None, devices: Vec::new() };
        if let Some(mut backend) = backend {
            let (devices, discovery) = runtime_call(self.origin, || backend.devices(), Vec::len);
            runtime.discovery = Some(discovery);
            for gpu in devices.into_iter().flatten() {
                let card = Card {
                    info: observe(self.origin, || gpu.info(), redact),
                    capabilities: observe(
                        self.origin,
                        || gpu.capabilities(),
                        |r| r.map(Into::into).map_err(Into::into),
                    ),
                };
                self.gpus.push((card.info.value.id.clone(), gpu));
                runtime.devices.push(card);
            }
        }
        self.backends.push(runtime);
    }

    pub fn backends(&self) -> impl Serialize + '_ {
        &self.backends
    }

    pub fn sample(&self) -> impl Serialize + use<> {
        self.frame()
    }

    fn frame(&self) -> Vec<Reading> {
        self.gpus
            .iter()
            .map(|(id, gpu)| Reading {
                id: id.clone(),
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
            .collect()
    }

    /// Encode one schema-1 document, sealed with its checksum. The caller schedules each poll
    /// and owns publication. A false result means the next complete sample did not fit.
    pub fn write_to(
        &self,
        out: &mut impl Write,
        limit: usize,
        mut poll: impl FnMut() -> bool,
    ) -> io::Result<bool> {
        let header = format!(
            "{{\n  \"recording_schema\": {},\n  \"backends\": {},\n  \"samples\": [",
            v1::SCHEMA,
            serde_json::to_string_pretty(&self.backends)?.replace('\n', "\n  ")
        );
        let mut remaining = limit
            .checked_sub(header.len() + trailer(Stop::SizeLimit, &"0".repeat(64)).len())
            .ok_or_else(|| io::Error::other("discovery exceeds the recording size limit"))?;
        let mut checksum = Checksum::new(&self.backends)?;
        out.write_all(header.as_bytes())?;
        let mut separator = "\n    ";
        let mut stop = Stop::Complete;
        while poll() {
            let frame = self.frame();
            let text = serde_json::to_string_pretty(&frame)?.replace('\n', "\n    ");
            let needed = separator.len() + text.len();
            if needed > remaining {
                stop = Stop::SizeLimit;
                break;
            }
            checksum.sample(&frame)?;
            out.write_all(separator.as_bytes())?;
            out.write_all(text.as_bytes())?;
            remaining -= needed;
            separator = ",\n    ";
        }
        out.write_all(trailer(stop, &checksum.finish(stop)?).as_bytes())?;
        Ok(stop == Stop::Complete)
    }
}

fn trailer(stop: Stop, sha256: &str) -> String {
    let stop = match stop {
        Stop::Complete => "complete",
        Stop::SizeLimit => "size_limit",
    };
    format!("\n  ],\n  \"stop\": \"{stop}\",\n  \"sha256\": \"{sha256}\"\n}}\n")
}

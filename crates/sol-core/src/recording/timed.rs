//! Read-only observations for timed capture. Runtime handles stay out of the wire types.

use super::{
    Stop,
    capture::redact,
    v1::{self, Card, Checksum, Context, Header, Observation, Reading, Runtime, RuntimeFailure},
};
use crate::{Backend, BackendError, GpuDevice};
use serde::Serialize;
use std::{
    hash::{BuildHasher, RandomState},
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

/// Capture discovery once, then sample each enumerated GPU on the caller's schedule, into as
/// many segments as the samples need. Every segment shares one recording identifier and one
/// timeline, and carries discovery so it can be read on its own.
#[derive(Debug)]
pub struct TimedCapture {
    origin: Instant,
    recording_id: String,
    backends: Vec<Runtime>,
    /// Each discovered GPU with its pseudonym, in discovery order.
    gpus: Vec<(String, Box<dyn GpuDevice>)>,
    /// How many segments have been written, and the checksum of the last.
    written: u32,
    previous_sha256: Option<String>,
    /// A sample that didn't fit in the last segment, which opens the next one.
    pending: Option<Vec<Reading>>,
}

impl Default for TimedCapture {
    fn default() -> Self {
        Self {
            origin: Instant::now(),
            recording_id: format!("rec:{:016x}", RandomState::new().hash_one(())),
            backends: Vec::new(),
            gpus: Vec::new(),
            written: 0,
            previous_sha256: None,
            pending: None,
        }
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

    /// Encode the next schema-1 segment, at most `limit` bytes, sealed with its checksum. The
    /// caller schedules each poll and owns publication. A sample that would take the segment
    /// past `limit` is kept for the next one, and the segment ends [`Stop::Rotated`]; one that
    /// wouldn't fit even the next segment empty ends capture with [`Stop::SizeLimit`].
    pub fn write_segment(
        &mut self,
        out: &mut impl Write,
        limit: usize,
        mut poll: impl FnMut() -> bool,
    ) -> io::Result<Stop> {
        let header = self.header();
        let segment = header.segment;
        let head = head(&header)?;
        let mut checksum = Checksum::new(&header)?;
        let unpadded = |stop| Ok::<_, io::Error>(trailer(stop, &"0".repeat(64))?.len());
        if head.len() + unpadded(v1::Stop::SizeLimit)? > limit {
            return Err(io::Error::other("discovery exceeds the recording size limit"));
        }
        // A segment with samples ends complete or rotated, and `complete` is the longer.
        let mut remaining = limit - head.len() - unpadded(v1::Stop::Complete)?;
        // The most one sample may take to open the next segment, whose header is longer by its
        // link and perhaps a digit. A sample that can't is never carried over to be lost there.
        let zeros = "0".repeat(64);
        let next = Header {
            segment: segment.saturating_add(1),
            previous_sha256: Some(&zeros),
            context: Context::Inherited,
            ..self.header()
        };
        let alone = limit.saturating_sub(self::head(&next)?.len() + unpadded(v1::Stop::Complete)?);
        out.write_all(head.as_bytes())?;
        let mut separator = "\n    ";
        let mut samples = 0;
        let stop = loop {
            let frame = match self.pending.take() {
                Some(frame) => frame,
                None if poll() => self.frame(),
                None => break v1::Stop::Complete,
            };
            let text = sample_text(&frame)?;
            let needed = separator.len() + text.len();
            if needed > remaining {
                if samples == 0 || "\n    ".len() + text.len() > alone {
                    break v1::Stop::SizeLimit;
                }
                self.pending = Some(frame);
                break v1::Stop::Rotated;
            }
            checksum.sample(&frame)?;
            out.write_all(separator.as_bytes())?;
            out.write_all(text.as_bytes())?;
            remaining -= needed;
            samples += 1;
            separator = ",\n    ";
        };
        let sha256 = checksum.finish(stop)?;
        out.write_all(trailer(stop, &sha256)?.as_bytes())?;
        self.written = segment;
        self.previous_sha256 = Some(sha256);
        Ok(stop.into())
    }

    /// The next segment's header.
    fn header(&self) -> Header<'_> {
        let segment = self.written + 1;
        Header {
            recording_schema: v1::SCHEMA,
            recording_id: &self.recording_id,
            segment,
            previous_sha256: self.previous_sha256.as_deref(),
            context: if segment == 1 { Context::Observed } else { Context::Inherited },
            backends: &self.backends,
        }
    }
}

/// A segment's text up to its first sample: the header, its closing brace giving way to the
/// samples.
fn head(header: &Header<'_>) -> io::Result<String> {
    serde_json::to_string_pretty(header)?
        .strip_suffix("\n}")
        .map(|fields| format!("{fields},\n  \"samples\": ["))
        .ok_or_else(|| io::Error::other("the segment header isn't a JSON object"))
}

/// A sample as it's written, indented inside the samples array.
fn sample_text(frame: &[Reading]) -> serde_json::Result<String> {
    Ok(serde_json::to_string_pretty(frame)?.replace('\n', "\n    "))
}

fn trailer(stop: v1::Stop, sha256: &str) -> serde_json::Result<String> {
    let stop = serde_json::to_string(&stop)?;
    Ok(format!("\n  ],\n  \"stop\": {stop},\n  \"sha256\": \"{sha256}\"\n}}\n"))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::sim::{SimBackend, SimConfig, SimulatedGpu};

    fn opened() -> TimedCapture {
        let mut capture = TimedCapture::default();
        let gpu = SimulatedGpu::with_id(SimConfig::default(), "sim:0");
        capture.open("simulated", || Ok(Box::new(SimBackend::new(vec![gpu]))));
        capture
    }

    /// Hold a sample whose size is known, and return the length of the next segment holding
    /// only it and ending `complete`.
    fn exactly_one(capture: &mut TimedCapture) -> usize {
        let frame = capture.frame();
        let text = sample_text(&frame).unwrap();
        capture.pending = Some(frame);
        let zeros = "0".repeat(64);
        head(&capture.header()).unwrap().len()
            + "\n    ".len()
            + text.len()
            + trailer(v1::Stop::Complete, &zeros).unwrap().len()
    }

    #[test]
    fn a_sample_that_fills_a_segment_exactly_fits() {
        let mut capture = opened();
        let limit = exactly_one(&mut capture);
        let mut bytes = Vec::new();
        let stop = capture.write_segment(&mut bytes, limit, || false).unwrap();
        assert_eq!(stop, Stop::Complete);
        assert_eq!(bytes.len(), limit);
    }

    #[test]
    fn a_sample_one_byte_too_large_never_passes_the_limit() {
        let mut capture = opened();
        // Segment 2 too, whose header carries a link to segment 1.
        for segment in 1..=2 {
            let limit = exactly_one(&mut capture) - 1;
            let mut bytes = Vec::new();
            let stop = capture.write_segment(&mut bytes, limit, || false).unwrap();
            assert_eq!(stop, Stop::SizeLimit, "segment {segment}");
            assert!(bytes.len() <= limit, "segment {segment}: {} bytes over {limit}", bytes.len());
        }
    }

    /// Fill segment 1 with one sample and `spare` bytes to spare, then poll once more.
    fn after_a_full_segment_1(spare: usize) -> (TimedCapture, Stop, Vec<u8>) {
        let mut capture = opened();
        let limit = exactly_one(&mut capture) + spare;
        let mut polls = 0;
        let mut bytes = Vec::new();
        let stop = capture
            .write_segment(&mut bytes, limit, || {
                polls += 1;
                polls == 1
            })
            .unwrap();
        (capture, stop, bytes)
    }

    #[test]
    fn a_sample_too_large_for_the_next_segment_is_never_carried_over_to_be_lost() {
        // Segment 2's header is longer by its link, so a sample that only just fitted segment 1
        // alone can't open segment 2: capture stops here rather than rotate and drop it there.
        let (capture, stop, bytes) = after_a_full_segment_1(30);
        assert_eq!(stop, Stop::SizeLimit);
        assert!(capture.pending.is_none());
        let summary = super::super::Recording::from_json(&bytes).unwrap().summary();
        assert_eq!((summary.stop, summary.samples), (Stop::SizeLimit, 1));

        // With room for segment 2's link, it rotates, and the sample opens segment 2.
        let (mut capture, stop, _) = after_a_full_segment_1(200);
        assert_eq!(stop, Stop::Rotated);
        let mut bytes = Vec::new();
        let limit = exactly_one_after_pending(&capture) + 200;
        assert_eq!(capture.write_segment(&mut bytes, limit, || false).unwrap(), Stop::Complete);
        let summary = super::super::Recording::from_json(&bytes).unwrap().summary();
        assert_eq!((summary.segments, summary.samples), (2..=2, 1));
    }

    /// The length of the next segment holding only the sample already carried over.
    fn exactly_one_after_pending(capture: &TimedCapture) -> usize {
        let text = sample_text(capture.pending.as_ref().unwrap()).unwrap();
        let zeros = "0".repeat(64);
        head(&capture.header()).unwrap().len()
            + "\n    ".len()
            + text.len()
            + trailer(v1::Stop::Complete, &zeros).unwrap().len()
    }
}

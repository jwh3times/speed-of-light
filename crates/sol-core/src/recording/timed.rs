//! Read-only observations for timed capture. Runtime handles stay out of the wire types.

use super::{
    RecordingId, Stop,
    capture::redact,
    v1::{
        self, Card, Checksum, Context, Failure, Header, Observation, Poll, Reading, Rediscovery, Runtime,
        RuntimeFailure,
    },
};
use crate::{Backend, BackendError, DeviceId, DeviceInfo, GpuDevice};
use serde::Serialize;
use std::{
    fmt,
    io::{self, Write},
    time::{Duration, Instant},
};

/// Time since capture began, on whatever clock the capture keeps.
type Clock = Box<dyn Fn() -> Duration + Send>;

fn observe<T, U>(clock: &Clock, read: impl FnOnce() -> T, encode: impl FnOnce(T) -> U) -> Observation<U> {
    let start = clock();
    let result = read();
    let duration_ns = clock().saturating_sub(start).as_nanos() as u64;
    Observation { start_ns: start.as_nanos() as u64, duration_ns, value: encode(result) }
}

// Retain the live handle for subsequent calls, but only its summary for the file.
fn runtime_call<T, U>(
    clock: &Clock,
    call: impl FnOnce() -> Result<T, BackendError>,
    summary: impl FnOnce(&T) -> U,
) -> (Option<T>, Observation<Result<U, RuntimeFailure>>) {
    let mut handle = None;
    let observation = observe(clock, call, |result| {
        let value = result.as_ref().map(summary).map_err(Into::into);
        handle = result.ok();
        value
    });
    (handle, observation)
}

/// How long to wait before running discovery again after a GPU is lost, by how many times it has
/// already run since: 2, 4, 8 and 16 seconds, then every 30.
fn retry_delay(attempts: u32) -> Duration {
    Duration::from_secs(match attempts {
        0..=3 => 2 << attempts,
        _ => 30,
    })
}

/// A backend that opened, kept so discovery can run on it again.
#[derive(Debug)]
struct Opened {
    /// Its place in `backends`.
    index: usize,
    backend: Box<dyn Backend>,
    /// When to run discovery again, while one of its GPUs is lost.
    backoff: Option<Backoff>,
}

#[derive(Debug)]
struct Backoff {
    /// How many times discovery has run again since the last loss.
    attempts: u32,
    due: Duration,
}

/// A GPU capture reads at every poll, found when its backend opened.
#[derive(Debug)]
struct Sampled {
    pseudonym: String,
    /// The driver's identifier, held only to know the GPU when discovery lists it again.
    raw: DeviceId,
    /// Its backend's place in `backends`.
    backend: usize,
    device: Box<dyn GpuDevice>,
    /// Whether its last reading found it lost.
    lost: bool,
}

/// A GPU discovery listed only when it ran again. It is recorded, but not read.
#[derive(Debug)]
struct Unsampled {
    pseudonym: String,
    raw: DeviceId,
    backend: usize,
}

/// Capture discovery once, then sample each enumerated GPU on the caller's schedule, into as
/// many segments as the samples need. Every segment shares one recording identifier and one
/// timeline, and carries discovery so it can be read on its own.
///
/// A capture that keeps to a storage budget by discarding its oldest segments, as each segment
/// records it: the budget, and how many of the oldest segments were discarded when it began.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Retention {
    pub max_storage_bytes: u64,
    pub discarded: u32,
}

impl From<Retention> for v1::Retention {
    fn from(Retention { max_storage_bytes, discarded }: Retention) -> Self {
        Self { max_storage_bytes, discarded }
    }
}

impl From<v1::Retention> for Retention {
    fn from(v1::Retention { max_storage_bytes, discarded }: v1::Retention) -> Self {
        Self { max_storage_bytes, discarded }
    }
}

/// What a capture's schedule says at each poll.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Due {
    /// Take a sample.
    Sample,
    /// Capture ran for as long as it was asked to.
    Complete,
    /// Capture was asked to stop before then, as by Ctrl+C.
    Interrupted,
}

/// A GPU stays in every sample once discovered. When a reading finds it lost, discovery runs
/// again on its backend, at the first poll 2, 4, 8 and 16 seconds and then every 30 seconds after
/// the last try, until no GPU of that backend is lost; each new loss starts it again from 2
/// seconds. A GPU discovery lists again is read through the new handle, under its pseudonym.
/// One it didn't list when it opened is recorded but not sampled: capture follows the GPUs
/// found when it began.
pub struct TimedCapture {
    clock: Clock,
    recording_id: RecordingId,
    backends: Vec<Runtime>,
    opened: Vec<Opened>,
    /// Each discovered GPU, in discovery order.
    gpus: Vec<Sampled>,
    unsampled: Vec<Unsampled>,
    /// How many segments have been written, and the checksum of the last.
    written: u32,
    previous_sha256: Option<String>,
    /// A sample that didn't fit in the last segment, which opens the next one.
    pending: Option<Poll>,
    retention: Option<Retention>,
}

impl fmt::Debug for TimedCapture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TimedCapture")
            .field("recording_id", &self.recording_id)
            .field("backends", &self.backends)
            .field("opened", &self.opened)
            .field("gpus", &self.gpus)
            .field("unsampled", &self.unsampled)
            .field("written", &self.written)
            .finish_non_exhaustive()
    }
}

impl Default for TimedCapture {
    fn default() -> Self {
        let origin = Instant::now();
        Self::with_clock(move || origin.elapsed())
    }
}

impl TimedCapture {
    /// Capture on `now`, the time since capture began, such as a virtual clock a test moves.
    pub fn with_clock(now: impl Fn() -> Duration + Send + 'static) -> Self {
        Self {
            clock: Box::new(now),
            recording_id: RecordingId::new(),
            backends: Vec::new(),
            opened: Vec::new(),
            gpus: Vec::new(),
            unsampled: Vec::new(),
            written: 0,
            previous_sha256: None,
            pending: None,
            retention: None,
        }
    }

    /// Use a fixed backend label from [`super::BACKEND_LABELS`]. Raw runtime errors never enter
    /// the recording.
    pub fn open(
        &mut self,
        name: &'static str,
        open: impl FnOnce() -> Result<Box<dyn Backend>, BackendError>,
    ) {
        let index = self.backends.len();
        let (backend, initialization) = runtime_call(&self.clock, open, |_| ());
        let mut runtime =
            Runtime { name: name.to_owned(), initialization, discovery: None, devices: Vec::new() };
        if let Some(mut backend) = backend {
            let (devices, discovery) = runtime_call(&self.clock, || backend.devices(), Vec::len);
            runtime.discovery = Some(discovery);
            for device in devices.into_iter().flatten() {
                let card = card(&self.clock, device.as_ref(), None);
                self.gpus.push(Sampled {
                    pseudonym: card.info.value.id.clone(),
                    raw: device.info().id.clone(),
                    backend: index,
                    device,
                    lost: false,
                });
                runtime.devices.push(card);
            }
            self.opened.push(Opened { index, backend, backoff: None });
        }
        self.backends.push(runtime);
    }

    pub fn backends(&self) -> impl Serialize + '_ {
        &self.backends
    }

    pub fn sample(&mut self) -> impl Serialize + use<> {
        self.frame()
    }

    fn frame(&mut self) -> Poll {
        let now = (self.clock)();
        let mut rediscoveries = Vec::new();
        for i in 0..self.opened.len() {
            if self.opened[i].backoff.as_ref().is_some_and(|backoff| backoff.due <= now) {
                rediscoveries.push(self.rediscover(i));
            }
        }
        let clock = &self.clock;
        // The backends with a GPU this poll found lost that wasn't lost before.
        let mut newly_lost = Vec::new();
        let readings = self
            .gpus
            .iter_mut()
            .map(|gpu| {
                let device = &gpu.device;
                let reading = Reading {
                    id: gpu.pseudonym.clone(),
                    telemetry: observe(
                        clock,
                        || device.telemetry(),
                        |r| r.map(Into::into).map_err(Into::into),
                    ),
                    tuning_state: observe(
                        clock,
                        || device.tuning_state(),
                        |r| r.map(Into::into).map_err(Into::into),
                    ),
                    fan_targets: observe(clock, || device.fan_targets(), |r| r.map_err(Into::into)),
                };
                let lost = |failure: Option<&Failure>| failure == Some(&Failure::Lost);
                let was_lost = gpu.lost;
                gpu.lost = lost(reading.telemetry.value.as_ref().err())
                    || lost(reading.tuning_state.value.as_ref().err())
                    || lost(reading.fan_targets.value.as_ref().err());
                if gpu.lost && !was_lost {
                    newly_lost.push(gpu.backend);
                }
                reading
            })
            .collect();
        // Each loss starts the backoff from 2 seconds; it ends once none of the backend's GPUs
        // is lost. One that discovery lists but that is still lost keeps it going.
        for opened in &mut self.opened {
            if newly_lost.contains(&opened.index) {
                opened.backoff = Some(Backoff { attempts: 0, due: now + retry_delay(0) });
            } else if !self.gpus.iter().any(|gpu| gpu.backend == opened.index && gpu.lost) {
                opened.backoff = None;
            }
        }
        Poll { rediscoveries, readings }
    }

    /// Run discovery again on `self.opened[i]`, and take back each lost GPU it lists.
    fn rediscover(&mut self, i: usize) -> Rediscovery {
        let Self { clock, backends, opened, gpus, unsampled, .. } = self;
        let opened = &mut opened[i];
        let b = opened.index;
        let (devices, discovery) = runtime_call(clock, || opened.backend.devices(), |_| ());
        if let Some(backoff) = &mut opened.backoff {
            backoff.attempts += 1;
            backoff.due = Duration::from_nanos(discovery.start_ns) + retry_delay(backoff.attempts);
        }
        let mut listed = Vec::new();
        let mut refreshed = Vec::new();
        // A GPU the driver lists twice is taken once.
        let mut seen: Vec<DeviceId> = Vec::new();
        for device in devices.into_iter().flatten() {
            let raw = &device.info().id;
            if seen.contains(raw) {
                continue;
            }
            seen.push(raw.clone());
            if let Some(gpu) = gpus.iter_mut().find(|gpu| gpu.backend == b && gpu.raw == *raw) {
                listed.push(gpu.pseudonym.clone());
                if gpu.lost {
                    refreshed.push(card(clock, device.as_ref(), Some(&gpu.pseudonym)));
                    gpu.device = device;
                }
                // A GPU still read through its old handle needs no second one.
                continue;
            }
            let known = unsampled.iter().find(|u| u.backend == b && u.raw == *raw);
            let card = card(clock, device.as_ref(), known.map(|u| u.pseudonym.as_str()));
            if known.is_none() {
                let raw = raw.clone();
                unsampled.push(Unsampled { pseudonym: card.info.value.id.clone(), raw, backend: b });
            }
            listed.push(card.info.value.id.clone());
            refreshed.push(card);
        }
        let Observation { start_ns, duration_ns, value } = discovery;
        Rediscovery {
            backend: backends[b].name.clone(),
            discovery: Observation { start_ns, duration_ns, value: value.map(|()| listed) },
            refreshed,
        }
    }

    /// Encode the next schema-1 segment, at most `limit` bytes, sealed with its checksum. The
    /// caller schedules each poll and owns publication: `poll` says whether a sample is due, or
    /// that capture is over, as asked ([`Due::Complete`]) or stopped early
    /// ([`Due::Interrupted`]). A sample
    /// that would take the segment past `limit` is kept for the next one, and the segment ends
    /// [`Stop::Rotated`]; one that wouldn't fit even the next segment empty ends capture with
    /// [`Stop::SizeLimit`].
    pub fn write_segment(
        &mut self,
        out: &mut impl Write,
        limit: usize,
        mut poll: impl FnMut() -> Due,
    ) -> io::Result<Stop> {
        let header = self.header();
        let segment = header.segment;
        let head = head(&header)?;
        let mut checksum = Checksum::new(&header)?;
        // Room for the segment's ending, however it ends.
        let mut ending = 0;
        for stop in [v1::Stop::Complete, v1::Stop::Interrupted, v1::Stop::Rotated, v1::Stop::SizeLimit] {
            ending = ending.max(trailer(stop, &"0".repeat(64))?.len());
        }
        if head.len() + ending > limit {
            return Err(io::Error::other("discovery exceeds the recording size limit"));
        }
        let mut remaining = limit - head.len() - ending;
        // The most one sample may take to open the next segment, whose header is longer by its
        // link and perhaps a digit. A sample that can't is never carried over to be lost there.
        let zeros = "0".repeat(64);
        // By then, every segment before it may have been discarded.
        let next = Header {
            segment: segment.saturating_add(1),
            previous_sha256: Some(&zeros),
            context: Context::Inherited,
            retention: header.retention.map(|r| v1::Retention { discarded: segment, ..r }),
            ..self.header()
        };
        let alone = limit.saturating_sub(self::head(&next)?.len() + ending);
        out.write_all(head.as_bytes())?;
        // Each flush leaves a prefix that `Recording::recover` can read: the header, then each
        // complete sample. The caller decides how durable a flush makes it.
        out.flush()?;
        let mut separator = FIRST_SEPARATOR;
        let mut samples = 0;
        let stop = loop {
            let frame = match self.pending.take() {
                Some(frame) => frame,
                None => match poll() {
                    Due::Sample => self.frame(),
                    Due::Complete => break v1::Stop::Complete,
                    Due::Interrupted => break v1::Stop::Interrupted,
                },
            };
            let text = sample_text(&frame)?;
            let needed = separator.len() + text.len();
            if needed > remaining {
                if samples == 0 || FIRST_SEPARATOR.len() + text.len() > alone {
                    break v1::Stop::SizeLimit;
                }
                self.pending = Some(frame);
                break v1::Stop::Rotated;
            }
            checksum.sample(&frame)?;
            out.write_all(separator.as_bytes())?;
            out.write_all(text.as_bytes())?;
            out.flush()?;
            remaining -= needed;
            samples += 1;
            separator = SEPARATOR;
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
            recording_id: self.recording_id.as_str(),
            segment,
            previous_sha256: self.previous_sha256.as_deref(),
            context: if segment == 1 { Context::Observed } else { Context::Inherited },
            retention: self.retention.map(Into::into),
            selection: None,
            backends: &self.backends,
        }
    }

    /// Keep to a storage budget from the next segment on, having discarded the oldest
    /// segments as `retention` says. The caller does the discarding, before each segment.
    /// Set it before segment 1 and keep the same budget: each segment keeps room for the next
    /// one's header as it is then, so a budget turned on or changed later can make a sample
    /// carried over too large for the segment it was kept for.
    pub fn set_retention(&mut self, retention: Option<Retention>) {
        self.retention = retention;
    }
}

/// Read a GPU's info and capabilities, under `pseudonym` when it already has one.
fn card(clock: &Clock, device: &dyn GpuDevice, pseudonym: Option<&str>) -> Card {
    let info = observe(
        clock,
        || device.info(),
        |info: &DeviceInfo| {
            let mut info = redact(info);
            if let Some(pseudonym) = pseudonym {
                info.id = pseudonym.to_owned();
            }
            info
        },
    );
    let capabilities = observe(clock, || device.capabilities(), |r| r.map(Into::into).map_err(Into::into));
    Card { info, capabilities }
}

/// What ends a segment's header and opens its samples. A string inside the header can't hold a
/// raw line break, so this can only be the top-level key.
pub(super) const SAMPLES_OPEN: &str = ",\n  \"samples\": [";
/// What comes before the first sample, and before each one after it.
pub(super) const FIRST_SEPARATOR: &str = "\n    ";
pub(super) const SEPARATOR: &str = ",\n    ";

/// A segment's text up to its first sample: the header, its closing brace giving way to the
/// samples.
pub(super) fn head(header: &Header<'_>) -> io::Result<String> {
    serde_json::to_string_pretty(header)?
        .strip_suffix("\n}")
        .map(|fields| format!("{fields}{SAMPLES_OPEN}"))
        .ok_or_else(|| io::Error::other("the segment header isn't a JSON object"))
}

/// A sample as it's written, indented inside the samples array.
pub(super) fn sample_text(frame: &Poll) -> serde_json::Result<String> {
    Ok(serde_json::to_string_pretty(frame)?.replace('\n', "\n    "))
}

pub(super) fn trailer(stop: v1::Stop, sha256: &str) -> serde_json::Result<String> {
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
    /// only it and ending `interrupted`, the longest ending, for which a segment keeps room.
    fn exactly_one(capture: &mut TimedCapture) -> usize {
        let frame = capture.frame();
        let text = sample_text(&frame).unwrap();
        capture.pending = Some(frame);
        let zeros = "0".repeat(64);
        head(&capture.header()).unwrap().len()
            + "\n    ".len()
            + text.len()
            + trailer(v1::Stop::Interrupted, &zeros).unwrap().len()
    }

    #[test]
    fn a_sample_that_fills_a_segment_exactly_fits() {
        let mut capture = opened();
        let limit = exactly_one(&mut capture);
        let mut bytes = Vec::new();
        let stop = capture.write_segment(&mut bytes, limit, || Due::Interrupted).unwrap();
        assert_eq!(stop, Stop::Interrupted);
        assert_eq!(bytes.len(), limit);
    }

    #[test]
    fn a_sample_one_byte_too_large_never_passes_the_limit() {
        let mut capture = opened();
        // Segment 2 too, whose header carries a link to segment 1.
        for segment in 1..=2 {
            let limit = exactly_one(&mut capture) - 1;
            let mut bytes = Vec::new();
            let stop = capture.write_segment(&mut bytes, limit, || Due::Complete).unwrap();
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
                if polls == 1 { Due::Sample } else { Due::Complete }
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
        assert_eq!(capture.write_segment(&mut bytes, limit, || Due::Complete).unwrap(), Stop::Complete);
        let summary = super::super::Recording::from_json(&bytes).unwrap().summary();
        assert_eq!((summary.segments, summary.samples), (2..=2, 1));
    }

    #[test]
    fn a_sample_carried_over_fits_the_next_segment_whatever_retention_has_discarded_by_then() {
        // At segment 10, having discarded none, a sample carried over must still fit segment 11
        // once the caller has discarded all 10 before it, whose count is a digit longer.
        let budget = Retention { max_storage_bytes: 1 << 20, discarded: 0 };
        let mut rotated = 0;
        for spare in 0..120 {
            let mut capture = opened();
            capture.written = 9;
            capture.previous_sha256 = Some("0".repeat(64));
            capture.set_retention(Some(budget));
            let limit = exactly_one(&mut capture) + spare;
            let mut bytes = Vec::new();
            let mut polls = 0;
            let stop = capture
                .write_segment(&mut bytes, limit, || {
                    polls += 1;
                    if polls == 1 { Due::Sample } else { Due::Complete }
                })
                .unwrap();
            if stop != Stop::Rotated {
                continue;
            }
            rotated += 1;
            capture.set_retention(Some(Retention { discarded: 10, ..budget }));
            let mut bytes = Vec::new();
            let stop = capture.write_segment(&mut bytes, limit, || Due::Complete).unwrap();
            assert_eq!(stop, Stop::Complete, "{spare} bytes spare: the sample carried over is lost");
            let summary = super::super::Recording::from_json(&bytes).unwrap().summary();
            assert_eq!((summary.segments, summary.samples), (11..=11, 1), "{spare} bytes spare");
        }
        assert!(rotated > 0, "no limit tried made segment 10 rotate");
    }

    /// The length of the next segment holding only the sample already carried over, and
    /// ending `interrupted`.
    fn exactly_one_after_pending(capture: &TimedCapture) -> usize {
        let text = sample_text(capture.pending.as_ref().unwrap()).unwrap();
        let zeros = "0".repeat(64);
        head(&capture.header()).unwrap().len()
            + "\n    ".len()
            + text.len()
            + trailer(v1::Stop::Interrupted, &zeros).unwrap().len()
    }
}

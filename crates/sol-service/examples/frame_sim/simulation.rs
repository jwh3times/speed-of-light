//! One controlled frame target alongside the transport-free GPU service.
//! The frame source is an ordered iterator owned only while monitoring.
use sol_core::compat::CompatMatrix;
use sol_ipc::{Request, Response};
use sol_service::{Service, ServiceOptions, config::ServiceConfig};

use std::{collections::VecDeque, iter::Peekable, time::Duration};

#[path = "feeds.rs"]
pub mod feeds;

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize)]
pub enum State {
    #[default]
    Disabled,
    Gathering,
    Paused,
    Active,
    Unavailable(&'static str),
    Failed(&'static str),
    Interrupted(&'static str),
}

#[derive(Clone, Copy)]
pub enum Change {
    CollectorExit,
    Displayed(u64),
    Generated(u64),
    /// A real display change whose origin cannot be classified.
    Unknown(u64),
    Repeated,
    Undisplayed,
    /// A confirmed selection by the scripted source, not a competing frame.
    Primary(u64),
    /// Positive evidence of continuous coverage for the preceding second.
    Healthy(u64),
    Lost,
}
pub type Event = (Duration, Change);

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct Reading {
    pub target: Option<&'static str>,
    pub state: State,
    pub time: Duration,
    pub intervals: usize,
    pub minute_intervals: usize,
    pub mean_ms: Option<f64>,
    pub mean_reason: Option<&'static str>,
    pub fps_reason: Option<&'static str>,
    pub fps: Option<f64>,
    pub one_percent: Rate,
    pub point_one_percent: Rate,
    pub application: Rate,
}

impl Default for Reading {
    fn default() -> Self {
        Self {
            target: None,
            state: State::Disabled,
            time: Duration::ZERO,
            intervals: 0,
            minute_intervals: 0,
            mean_ms: None,
            fps: None,
            mean_reason: Some("no continuous capture"),
            fps_reason: Some("no continuous capture"),
            one_percent: Rate::default(),
            point_one_percent: Rate::default(),
            application: Rate::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct Rate {
    pub fps: Option<f64>,
    pub reason: Option<&'static str>,
}

impl Default for Rate {
    fn default() -> Self {
        Self { fps: None, reason: Some("no continuous capture") }
    }
}

fn low(durations: &mut [Duration], divisor: usize, reason: &'static str) -> Rate {
    if durations.len() < divisor {
        return Rate { fps: None, reason: Some(reason) };
    }
    let count = durations.len().div_ceil(divisor);
    // Partition at the exact rank so ties cannot enlarge the tail.
    let split = durations.len() - count;
    durations.select_nth_unstable(split);
    let total: Duration = durations[split..].iter().sum();
    Rate { fps: Some(count as f64 / total.as_secs_f64()), reason: None }
}

struct Capture {
    primary: u64,
    source: Peekable<Box<dyn Iterator<Item = Event>>>,
    selected: Duration,
    observed: Duration,
    watch_silence: bool,
    ticks: VecDeque<Duration>,
    rendered: VecDeque<Duration>,
    unknown: Option<Duration>,
}

pub struct Simulation {
    gpu: Service,
    _dir: tempfile::TempDir,
    capture: Option<Capture>,
    latest: Reading,
}

impl Simulation {
    pub fn new() -> std::io::Result<Self> {
        let dir = tempfile::tempdir()?;
        let options = ServiceOptions::from_config(
            dir.path().to_owned(),
            &ServiceConfig::default(),
            None,
            Default::default(),
        );
        let gpu = Service::with_devices(Vec::new(), options, CompatMatrix::default())
            .with_conflict_detector(Vec::new);
        Ok(Self { gpu, _dir: dir, capture: None, latest: Reading::default() })
    }

    pub fn status(&mut self) -> Response {
        self.gpu.handle(Request::Status)
    }

    pub fn start(
        &mut self,
        target: &'static str,
        primary: u64,
        source: impl Iterator<Item = Event> + 'static,
    ) {
        let source: Box<dyn Iterator<Item = Event>> = Box::new(source);
        self.latest = Reading { target: Some(target), state: State::Gathering, ..Reading::default() };
        self.capture = Some(Capture::new(primary, source));
    }

    pub fn stop(&mut self) {
        self.capture = None;
        self.latest = Reading::default();
    }

    pub fn read(&self) -> Reading {
        self.latest
    }

    /// Advance the virtual clock by one report. Loss ends this subscription.
    pub fn advance(&mut self) {
        let Some(capture) = &mut self.capture else { return };
        let time = self.latest.time + Duration::from_millis(250);
        self.latest = Reading { time, target: self.latest.target, ..Reading::default() };
        match capture.collect(time, |_, _| {}) {
            Ok(healthy) => capture.summarize(&mut self.latest, healthy, Duration::ZERO),
            Err(reason) => {
                self.latest.state = State::Interrupted(reason);
                self.capture = None;
            }
        }
    }
}

// Keep the predecessor of the first in-window end, even across a stall.
fn expire(times: &mut VecDeque<Duration>, now: Duration, window: Duration) {
    while times.get(1).is_some_and(|end| now - *end >= window) {
        times.pop_front();
    }
}

impl Capture {
    fn new(primary: u64, source: Box<dyn Iterator<Item = Event>>) -> Self {
        Self {
            primary,
            source: source.peekable(),
            selected: Duration::ZERO,
            observed: Duration::ZERO,
            watch_silence: false,
            ticks: VecDeque::new(),
            rendered: VecDeque::new(),
            unknown: None,
        }
    }

    fn collect(
        &mut self,
        now: Duration,
        mut interval: impl FnMut(Duration, Duration),
    ) -> Result<bool, &'static str> {
        let mut healthy = false;
        // Bound each quarter-second batch, hence the minute of retained changes.
        // Also bound work on bursts of ignored submissions.
        let mut remaining = 1024;
        while let Some((at, change)) = self.source.next_if(|(at, _)| *at <= now) {
            if remaining == 0 {
                return Err("source capacity exceeded");
            }
            remaining -= 1;
            if at < self.observed {
                return Err("out-of-order observation");
            }
            if self.watch_silence && at - self.observed > Duration::from_secs(1) {
                return Err("collector silent");
            }
            self.observed = at;
            match change {
                Change::CollectorExit => return Err("collector exited"),
                Change::Lost => return Err("source lost evidence"),
                Change::Displayed(chain) | Change::Generated(chain) | Change::Unknown(chain)
                    if chain == self.primary =>
                {
                    if self.ticks.back() == Some(&at) {
                        return Err("duplicate display timestamp");
                    }
                    if let Some(&start) = self.ticks.back() {
                        interval(start, at);
                    }
                    self.ticks.push_back(at);
                    if matches!(change, Change::Displayed(_)) {
                        self.rendered.push_back(at);
                    } else if matches!(change, Change::Unknown(_)) {
                        self.rendered.clear();
                        self.unknown = Some(at);
                    }
                }
                Change::Primary(chain) if chain != self.primary => {
                    self.primary = chain;
                    self.selected = at;
                    self.unknown = None;
                    self.ticks.clear();
                    self.rendered.clear();
                }
                Change::Healthy(chain) if chain == self.primary && at == now => healthy = true,
                _ => {}
            }
        }
        if self.watch_silence && now - self.observed >= Duration::from_secs(1) {
            return Err("collector silent");
        }
        expire(&mut self.ticks, now, Duration::from_secs(60));
        expire(&mut self.rendered, now, Duration::from_secs(1));
        Ok(healthy)
    }

    fn summarize(&self, reading: &mut Reading, healthy: bool, after: Duration) {
        let now = reading.time;
        let start = self.rendered.partition_point(|&t| !after.is_zero() && t <= after);
        reading.application = if self
            .unknown
            .is_some_and(|t| (after.is_zero() || t > after) && now - t < Duration::from_secs(1))
        {
            Rate { fps: None, reason: Some("unknown frame type") }
        } else if self.rendered.len() >= start + 2 {
            let count = self.rendered.len() - start - 1;
            let span = self.rendered[start + count] - self.rendered[start];
            Rate { fps: Some(count as f64 / span.as_secs_f64()), reason: None }
        } else if self.rendered.get(start).is_some_and(|&at| now - at >= Duration::from_secs(1)) {
            Rate { fps: None, reason: Some("no recent render interval") }
        } else {
            Rate { fps: None, reason: Some("need two rendered frames") }
        };
        // At reconnect no event at the new origin has been collected yet.
        let first = if after.is_zero() { 0 } else { self.ticks.partition_point(|&at| at <= after) };
        let mut durations: Vec<_> =
            (first + 1..self.ticks.len()).map(|i| self.ticks[i] - self.ticks[i - 1]).collect();
        reading.minute_intervals = durations.len();
        reading.one_percent = low(&mut durations, 100, "need 100 intervals");
        reading.point_one_percent = low(&mut durations, 1000, "need 1000 intervals");
        let expired = self.ticks.partition_point(|&at| now - at >= Duration::from_secs(1));
        let first = first.max(expired.saturating_sub(1));
        let baseline = self.ticks.back().copied().unwrap_or(self.selected).max(after);
        // Adjacent intervals telescope to the difference between the endpoints.
        reading.intervals = self.ticks.len().saturating_sub(first + 1);
        if reading.intervals > 0 {
            let span = self.ticks[first + reading.intervals] - self.ticks[first];
            let mean = span.as_secs_f64() * 1000.0 / reading.intervals as f64;
            reading.mean_ms = Some(mean);
            reading.fps = Some(1000.0 / mean);
        } else if healthy && now - baseline >= Duration::from_secs(1) {
            reading.fps = Some(0.0);
        }
        reading.fps_reason = reading.fps.is_none().then_some("no complete interval or health evidence");
        reading.mean_reason = reading.mean_ms.is_none().then_some("no complete interval");
        reading.state = if reading.fps.is_some() { State::Active } else { State::Gathering };
    }
}

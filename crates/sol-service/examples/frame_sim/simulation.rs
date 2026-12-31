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
    Undisplayed,
    /// A confirmed selection by the scripted source, not a competing frame.
    Primary(u64),
    /// Positive evidence of continuous coverage for the preceding second.
    Healthy(u64),
    Lost,
}
pub type Event = (Duration, Change);

#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub struct Reading {
    pub target: Option<&'static str>,
    pub state: State,
    pub time: Duration,
    pub intervals: usize,
    pub mean_ms: Option<f64>,
    pub fps: Option<f64>,
}

struct Capture {
    primary: u64,
    source: Peekable<Box<dyn Iterator<Item = Event>>>,
    selected: Duration,
    observed: Duration,
    watch_silence: bool,
    ticks: VecDeque<Duration>,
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
        let options =
            ServiceOptions::from_config(dir.path().to_owned(), &ServiceConfig::default(), None, None);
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

impl Capture {
    fn new(primary: u64, source: Box<dyn Iterator<Item = Event>>) -> Self {
        Self {
            primary,
            source: source.peekable(),
            selected: Duration::ZERO,
            observed: Duration::ZERO,
            watch_silence: false,
            ticks: VecDeque::new(),
        }
    }

    fn collect(
        &mut self,
        now: Duration,
        mut interval: impl FnMut(Duration, Duration),
    ) -> Result<bool, &'static str> {
        let mut healthy = false;
        // Retain four batches and one predecessor after each report.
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
                Change::Displayed(chain) | Change::Generated(chain) if chain == self.primary => {
                    if self.ticks.back() == Some(&at) {
                        return Err("duplicate display timestamp");
                    }
                    if let Some(&start) = self.ticks.back() {
                        interval(start, at);
                    }
                    self.ticks.push_back(at);
                }
                Change::Primary(chain) if chain != self.primary => {
                    self.primary = chain;
                    self.selected = at;
                    self.ticks.clear();
                }
                Change::Healthy(chain) if chain == self.primary && at == now => healthy = true,
                _ => {}
            }
        }
        if self.watch_silence && now - self.observed >= Duration::from_secs(1) {
            return Err("collector silent");
        }
        // Keep the predecessor of the first in-window end, even across a stall.
        while self.ticks.get(1).is_some_and(|end| now - *end >= Duration::from_secs(1)) {
            self.ticks.pop_front();
        }

        Ok(healthy)
    }

    fn summarize(&self, reading: &mut Reading, healthy: bool, after: Duration) {
        let now = reading.time;
        // At reconnect no event at the new origin has been collected yet.
        let first = if after.is_zero() { 0 } else { self.ticks.partition_point(|&at| at <= after) };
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
        reading.state = if reading.fps.is_some() { State::Active } else { State::Gathering };
    }
}

//! The history graphs' buffer (MON-6): the last hour of each GPU's readings, one slot per poll.
//!
//! The GUI core records every `Status` poll here, window open or not, so the graphs show what
//! happened while the window was closed. It lives in memory only: quitting loses it. Every GPU
//! shares the poll's time axis, which is the shape the graphs draw: one row of times, and for
//! each series one value per time. A reading the driver doesn't expose, one that failed, or a
//! poll that couldn't reach the service is `None`, a gap in the line, never zero (MON-3).
//!
//! Slots are kept by a clock that only moves forward ([`Instant`]), so setting the system clock
//! never reorders or drops them. The wall clock only labels them, counted back from the newest.

use crate::view::NOT_AVAILABLE;
use serde::Serialize;
use sol_core::device::{DeviceId, Telemetry};
use sol_ipc::DeviceStatus;
use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How far back the graphs go. A slot older than this, counted from the newest, is dropped.
const SPAN: Duration = Duration::from_secs(3600);

/// At most this many slots: an hour of polls at 1 Hz. Polls a busy PC delays fill fewer.
const SLOTS: usize = 3600;

/// Polls further apart than this had a pause between them (sleep, or a stalled GUI), which the
/// graphs show as a gap. A busy PC delays a 1 Hz poll by a second or two, not this long.
const PAUSE: Duration = Duration::from_secs(5);

/// The poll times and each GPU's readings at them.
#[derive(Debug, Default)]
pub struct History {
    /// When each slot was polled, oldest first.
    slots: VecDeque<Instant>,
    /// The newest poll on both clocks: the wall clock's time for it, in seconds since the Unix
    /// epoch, labels every slot.
    newest: Option<(Instant, f64)>,
    tracks: BTreeMap<DeviceId, Track>,
}

/// One GPU's readings, one value per slot of [`History::slots`].
#[derive(Debug)]
struct Track {
    name: String,
    /// When a poll last reported this GPU. Once that slot is dropped, so is the GPU.
    last_seen: Instant,
    temp: VecDeque<Option<f32>>,
    core_clock: VecDeque<Option<f32>>,
    memory_clock: VecDeque<Option<f32>>,
    power_draw: VecDeque<Option<f32>>,
    utilization: VecDeque<Option<f32>>,
    /// Each fan's duty, by its index.
    fans: BTreeMap<u32, VecDeque<Option<f32>>>,
}

impl Track {
    fn new(name: String, last_seen: Instant, slots: usize) -> Self {
        let empty = || VecDeque::from(vec![None; slots]);
        Track {
            name,
            last_seen,
            temp: empty(),
            core_clock: empty(),
            memory_clock: empty(),
            power_draw: empty(),
            utilization: empty(),
            fans: BTreeMap::new(),
        }
    }

    fn series_mut(&mut self) -> impl Iterator<Item = &mut VecDeque<Option<f32>>> {
        [
            &mut self.temp,
            &mut self.core_clock,
            &mut self.memory_clock,
            &mut self.power_draw,
            &mut self.utilization,
        ]
        .into_iter()
        .chain(self.fans.values_mut())
    }

    /// Add one slot: this poll's readings, or none.
    fn push(&mut self, t: Option<&Telemetry>) {
        self.temp.push_back(t.and_then(|t| t.gpu_temp).map(|c| c.0));
        self.core_clock.push_back(t.and_then(|t| t.core_clock).map(|m| m.0 as f32));
        self.memory_clock.push_back(t.and_then(|t| t.memory_clock).map(|m| m.0 as f32));
        self.power_draw.push_back(t.and_then(|t| t.power_draw).map(|p| p.watts()));
        self.utilization.push_back(t.and_then(|t| t.gpu_utilization).map(|p| p.get()));
        let slots = self.temp.len();
        for fan in t.map(|t| t.fans.as_slice()).unwrap_or_default() {
            let duty = self.fans.entry(fan.index).or_insert_with(|| VecDeque::from(vec![None; slots - 1]));
            if duty.len() < slots {
                duty.push_back(fan.duty.map(|d| d.get()));
            }
        }
        // A fan this poll didn't report has no reading in this slot.
        for duty in self.fans.values_mut() {
            if duty.len() < slots {
                duty.push_back(None);
            }
        }
    }

    fn pop_front(&mut self) {
        for s in self.series_mut() {
            s.pop_front();
        }
    }
}

impl History {
    /// Record one poll, made at `at` (and at `wall` on the system clock): `devices` as the service
    /// reported them, or none when it couldn't be reached.
    pub fn record(&mut self, at: Instant, wall: SystemTime, devices: &[DeviceStatus]) {
        let slots = self.slots.len();
        self.slots.push_back(at);
        self.newest = Some((at, wall.duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())));
        for d in devices {
            let track = self
                .tracks
                .entry(d.info.id.clone())
                .or_insert_with(|| Track::new(d.info.name.clone(), at, slots));
            track.name.clone_from(&d.info.name);
            track.last_seen = at;
            // A failed read leaves the last telemetry in the status: it is stale, so not recorded.
            let fresh = if d.telemetry_error.is_none() { d.telemetry.as_ref() } else { None };
            track.push(fresh);
        }
        for track in self.tracks.values_mut() {
            if track.temp.len() <= slots {
                track.push(None);
            }
        }
        let too_old = |slot: Instant| at.saturating_duration_since(slot) > SPAN;
        while self.slots.len() > SLOTS || self.slots.front().is_some_and(|s| too_old(*s)) {
            self.slots.pop_front();
            for track in self.tracks.values_mut() {
                track.pop_front();
            }
        }
        if let Some(&oldest) = self.slots.front() {
            self.tracks.retain(|_, t| t.last_seen >= oldest);
        }
    }

    /// How many polls it holds.
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// What the graphs show for the GPU `device`, or `None` when there is no history for it.
    pub fn view(&self, device: &DeviceId) -> Option<HistoryView> {
        let track = self.tracks.get(device)?;
        let (newest, newest_wall) = self.newest?;
        let label = |slot: Instant| newest_wall - newest.saturating_duration_since(slot).as_secs_f64();
        // After a slot followed by a pause, one more: a second later, with no reading, so the
        // line stops there instead of crossing the time nothing was read.
        let paused: Vec<bool> = self
            .slots
            .iter()
            .zip(self.slots.iter().skip(1))
            .map(|(slot, next)| next.saturating_duration_since(*slot) > PAUSE)
            .chain([false])
            .collect();
        let mut times = Vec::with_capacity(self.slots.len());
        for (slot, &p) in self.slots.iter().zip(&paused) {
            times.push(label(*slot));
            if p {
                times.push(label(*slot) + crate::POLL_INTERVAL.as_secs_f64());
            }
        }
        let values = |s: &VecDeque<Option<f32>>| {
            let mut v = Vec::with_capacity(times.len());
            for (x, &p) in s.iter().zip(&paused) {
                v.push(x.map(f64::from));
                if p {
                    v.push(None);
                }
            }
            v
        };
        let chart = |title: &str, unit: Unit, lines: Vec<(String, &VecDeque<Option<f32>>)>| ChartView {
            title: title.into(),
            unit: unit.symbol().into(),
            range: unit.range(),
            empty_note: lines.is_empty().then(|| format!("No {} readings.", title.to_lowercase())),
            series: lines
                .into_iter()
                .map(|(label, s)| SeriesView { label, values: values(s), summary: unit.summary(s) })
                .collect(),
        };
        let line = |label: &str, s| (label.to_string(), s);
        Some(HistoryView {
            device: device.to_string(),
            name: track.name.clone(),
            charts: vec![
                chart("Temperature", Unit::Celsius, vec![line("GPU", &track.temp)]),
                chart(
                    "Clocks",
                    Unit::Mhz,
                    vec![line("Core", &track.core_clock), line("Memory", &track.memory_clock)],
                ),
                chart("Power draw", Unit::Watts, vec![line("Power draw", &track.power_draw)]),
                chart("Utilization", Unit::Percent, vec![line("GPU", &track.utilization)]),
                chart(
                    "Fan duty",
                    Unit::Percent,
                    track.fans.iter().map(|(i, s)| (format!("Fan {}", i + 1), s)).collect(),
                ),
            ],
            times,
        })
    }
}

/// What a graph's values are in: how they are written, and the range the graph spans.
#[derive(Debug, Clone, Copy)]
enum Unit {
    Celsius,
    Mhz,
    Watts,
    Percent,
}

impl Unit {
    fn symbol(self) -> &'static str {
        match self {
            Unit::Celsius => "°C",
            Unit::Mhz => "MHz",
            Unit::Watts => "W",
            Unit::Percent => "%",
        }
    }

    /// The range the graph always spans, or `None` to fit its readings. Percentages always span
    /// 0 to 100, so a flat line reads as what it is.
    fn range(self) -> Option<[f64; 2]> {
        match self {
            Unit::Percent => Some([0.0, 100.0]),
            Unit::Celsius | Unit::Mhz | Unit::Watts => None,
        }
    }

    /// A value as the dashboard writes it: watts to a tenth, everything else whole.
    fn number(self, v: f32) -> String {
        match self {
            Unit::Watts => format!("{v:.1}"),
            Unit::Celsius | Unit::Mhz | Unit::Percent => format!("{v:.0}"),
        }
    }

    fn amount(self, v: f32) -> String {
        format!("{} {}", self.number(v), self.symbol())
    }

    /// A line's latest value and its range, in words: what a screen reader reads for the graph.
    fn summary(self, s: &VecDeque<Option<f32>>) -> String {
        let present = || s.iter().flatten().copied();
        let (Some(min), Some(max)) = (present().reduce(f32::min), present().reduce(f32::max)) else {
            return format!("{NOT_AVAILABLE}: no readings");
        };
        let now = s.back().copied().flatten().map_or_else(|| NOT_AVAILABLE.to_string(), |v| self.amount(v));
        format!("now {now}; over the last hour {} to {}", self.number(min), self.amount(max))
    }
}

/// One GPU's last hour, as the graphs draw it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HistoryView {
    pub device: String,
    pub name: String,
    /// When each value was read, in seconds since the Unix epoch, oldest first.
    pub times: Vec<f64>,
    pub charts: Vec<ChartView>,
}

/// One graph: the series that share its unit.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChartView {
    pub title: String,
    pub unit: String,
    /// The value range the graph always spans, or `None` to fit its readings.
    pub range: Option<[f64; 2]>,
    /// What to say instead of the graph when it has no lines (a GPU that reports no fans).
    pub empty_note: Option<String>,
    pub series: Vec<SeriesView>,
}

/// One line on a graph: a value per time, `None` where there was none.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SeriesView {
    pub label: String,
    pub values: Vec<Option<f64>>,
    /// Its latest value and its range over the hour, in words, for a screen reader.
    pub summary: String,
}

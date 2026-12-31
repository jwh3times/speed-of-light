//! Session time is the GUI's virtual monitoring clock. A feed can restart at zero.
use super::{Instance, Process};
use std::collections::VecDeque;

const SECOND: u64 = 1_000_000_000;
const MINUTE: u64 = 60 * SECOND;
const HOUR: u64 = 60 * MINUTE;

#[derive(Clone, Copy, serde::Deserialize)]
pub enum Browse {
    Follow,
    Previous,
    Next,
    Seek(u16),
    Gap,
    Older,
    Newer,
    Detail,
    Hour,
    Worst,
}

#[derive(Clone, serde::Serialize)]
pub struct Chart {
    pub columns: Vec<Column>,
    pub marker: Option<usize>,
    pub range: String,
    pub hour: bool,
    pub pinned: bool,
    pub position: String,
    pub session: String,
    pub gaps: usize,
    pub samples: usize,
    pub inspection: String,
}

#[derive(Default, Clone, serde::Serialize)]
pub struct Column {
    pub worst: f64,
    pub mean: f64,
    pub gap: bool,
}

const WIDTH: usize = 320;

struct Point {
    end: u64,
    total: u64,
    worst: u64,
    count: u32,
}

impl Point {
    fn describe(&self, hour: bool) -> String {
        let worst = self.worst as f64 / 1e6;
        if hour {
            let second = self.end / SECOND;
            let mean = self.total as f64 / self.count as f64 / 1e6;
            format!("{}–{second} s · mean {mean:.2} ms · worst {worst:.2} ms", second - 1)
        } else {
            format!("{:.3} s · {worst:.2} ms", self.end as f64 / 1e9)
        }
    }
}

struct Gap {
    at: u64,
    reason: &'static str,
}

struct Session {
    last_tick: u64,
    gaps: VecDeque<Gap>,
    id: Instance,
    label: String,
    completed: bool,
    detail: VecDeque<Point>,
    seconds: VecDeque<Point>,
}

impl Session {
    fn expire(&mut self, now: u64) {
        while self.gaps.front().is_some_and(|g| g.at + HOUR <= now) {
            self.gaps.pop_front();
        }
        while self.detail.front().is_some_and(|p| p.end + MINUTE <= now) {
            self.detail.pop_front();
        }
        if self.detail.capacity() > 4 * self.detail.len() {
            self.detail.shrink_to_fit();
        }
        while self.seconds.front().is_some_and(|p| p.end + HOUR <= now) {
            self.seconds.pop_front();
        }
    }

    fn record(&mut self, now: u64, time: u128, intervals: &[(u128, u128)]) {
        self.last_tick = now;
        for &(start, end) in intervals {
            let duration = (end - start) as u64;
            let end = now - (time - end) as u64;
            self.detail.push_back(Point { end, total: duration, worst: duration, count: 1 });
            // Right-closed seconds: a stall is never split between buckets.
            let bucket = end.div_ceil(SECOND) * SECOND;
            if let Some(p) = self.seconds.back_mut()
                && p.end == bucket
            {
                p.total += duration;
                p.count += 1;
                p.worst = p.worst.max(duration);
            } else {
                self.seconds.push_back(Point { end: bucket, total: duration, worst: duration, count: 1 });
            }
        }
    }

    fn points(&self, hour: bool) -> &VecDeque<Point> {
        if hour { &self.seconds } else { &self.detail }
    }
}

#[derive(Default)]
pub struct History {
    now: u64,
    sessions: Vec<Session>,
    live: Option<Instance>,
    pinned: Option<Instance>,
    hour: bool,
    cursor: Option<u64>,
    gap_cursor: Option<u64>,
}

impl History {
    pub fn advance(&mut self) {
        self.now += SECOND / 4;
        // At most one observed session per 250 ms tick. Empty selections never allocate.
        self.sessions.retain_mut(|s| {
            s.expire(self.now);
            !s.seconds.is_empty()
        });
        if self.pinned.is_some_and(|id| !self.sessions.iter().any(|s| s.id == id)) {
            self.pinned = None;
            self.cursor = None;
            self.gap_cursor = None;
        }
    }

    pub(super) fn record(&mut self, p: &Process, time: u128, intervals: &[(u128, u128)]) {
        if intervals.is_empty() {
            return;
        }
        self.live = Some(p.id);
        let index = self.sessions.iter().position(|s| s.id == p.id).unwrap_or_else(|| {
            self.sessions.push(Session {
                last_tick: 0,
                gaps: VecDeque::new(),
                id: p.id,
                label: p.label(),
                completed: false,
                detail: VecDeque::new(),
                seconds: VecDeque::new(),
            });
            self.sessions.len() - 1
        });
        self.sessions[index].record(self.now, time, intervals);
    }

    pub fn gap(&mut self, id: Instance, reason: &'static str) {
        if let Some(s) = self.sessions.iter_mut().find(|s| s.id == id)
            && s.gaps.back().is_none_or(|g| g.at != s.last_tick)
        {
            s.gaps.push_back(Gap { at: s.last_tick, reason });
        }
    }

    fn span(&self) -> u64 {
        if self.hour { HOUR } else { MINUTE }
    }

    fn gaps<'a>(&self, s: &'a Session) -> impl DoubleEndedIterator<Item = &'a Gap> {
        let span = self.span();
        s.gaps.iter().filter(move |g| g.at + span > self.now)
    }

    pub fn complete(&mut self, id: Instance) {
        if let Some(session) = self.sessions.iter_mut().find(|s| s.id == id) {
            session.completed = true;
        }
    }

    fn index(&self) -> Option<usize> {
        self.sessions
            .iter()
            .position(|s| Some(s.id) == self.pinned.or(self.live))
            .or_else(|| self.sessions.len().checked_sub(1))
    }

    pub fn browse(&mut self, action: Browse) {
        let Some(i) = self.index() else {
            return;
        };
        let cursor = self.cursor.take();
        let previous = self.gap_cursor.take();
        match action {
            Browse::Follow => self.pinned = None,
            Browse::Previous | Browse::Next | Browse::Seek(_) => {
                let s = &self.sessions[i];
                self.pinned = Some(s.id);
                let points = s.points(self.hour);
                let Some(last) = points.len().checked_sub(1) else {
                    return;
                };
                // An expired selection falls back to the latest visible point.
                let at =
                    cursor.or(previous).filter(|at| *at + self.span() > self.now).unwrap_or(points[last].end);
                let index = match action {
                    Browse::Previous => points.partition_point(|p| p.end < at).saturating_sub(1),
                    Browse::Seek(percent) => {
                        let (start, end) = self.range();
                        let time = start + (end - start) * u64::from(percent.min(100)) / 100;
                        points.partition_point(|p| p.end < time).min(last)
                    }
                    _ => points.partition_point(|p| p.end <= at).min(last),
                };
                self.cursor = Some(points[index].end);
            }
            Browse::Gap => {
                let session = &self.sessions[i];
                self.pinned = Some(session.id);
                let gap = self
                    .gaps(session)
                    .rev()
                    .find(|g| Some(g.at) < previous)
                    .or_else(|| self.gaps(session).next_back());
                self.gap_cursor = gap.map(|g| g.at);
            }
            Browse::Older => self.pinned = Some(self.sessions[i.saturating_sub(1)].id),
            Browse::Newer => self.pinned = Some(self.sessions[(i + 1).min(self.sessions.len() - 1)].id),
            Browse::Detail => self.hour = false,
            Browse::Hour => self.hour = true,
            Browse::Worst => {
                self.pinned = Some(self.sessions[i].id);
                self.cursor =
                    self.sessions[i].points(self.hour).iter().max_by_key(|p| p.worst).map(|p| p.end);
            }
        }
    }

    fn range(&self) -> (u64, u64) {
        let end = if self.hour { self.now.div_ceil(SECOND) * SECOND } else { self.now };
        (end.saturating_sub(self.span()), end)
    }

    pub fn chart(&self) -> Option<Chart> {
        let index = self.index()?;
        let s = &self.sessions[index];
        let points = s.points(self.hour);
        let current =
            self.cursor.and_then(|end| points.iter().find(|p| p.end == end)).or_else(|| points.back());
        let gap = self.gaps(s).find(|g| Some(g.at) == self.gap_cursor);
        // Only the display is compressed. Preserve the worst interval in each
        // column and the corresponding second's mean. Never connect samples.
        let (start, end) = self.range();
        let column =
            |at: u64| ((at.saturating_sub(start) * WIDTH as u64 / (end - start)) as usize).min(WIDTH - 1);
        let mut columns = vec![Column::default(); WIDTH];
        for point in points {
            let c = &mut columns[column(point.end)];
            let worst = point.worst as f64 / 1e6;
            if worst >= c.worst {
                c.worst = worst;
                c.mean = point.total as f64 / point.count as f64 / 1e6;
            }
        }
        for g in self.gaps(s) {
            columns[column(g.at)].gap = true;
        }
        let marker = gap.map(|g| column(g.at)).or_else(|| current.map(|p| column(p.end)));
        Some(Chart {
            columns,
            marker,
            hour: self.hour,
            pinned: self.pinned.is_some(),
            range: format!("{:.2}–{:.2} s", start as f64 / 1e9, end as f64 / 1e9),
            position: format!("Session {} of {}", index + 1, self.sessions.len()),
            gaps: self.gaps(s).count(),
            session: format!("{} · {}", s.label, if s.completed { "completed" } else { "running" }),
            samples: points.len(),
            inspection: if let Some(g) = gap {
                format!("{:.3} s · {}", g.at as f64 / 1e9, g.reason)
            } else {
                current.map_or_else(|| "No intervals in this window.".into(), |p| p.describe(self.hour))
            },
        })
    }
}

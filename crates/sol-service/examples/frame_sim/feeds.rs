//! Controlled process table. Only the harness supplies identities and lifetimes.
use super::{Capture, Event, Reading, State};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    time::Duration,
};

#[derive(Debug, Default, serde::Serialize)]
pub struct Batch {
    pub reading: Reading,
    pub retry_at: Option<Duration>,
    pub missed: u64,
    pub interrupted: bool,
    /// Pairs of start and end timestamps in nanoseconds since capture began.
    pub intervals: Vec<(u128, u128)>,
}

#[derive(Default)]
struct Reader {
    gap: Option<Reading>,
    retry_at: Option<Duration>,
    reading: Reading,
    missed: u64,
    interrupted: bool,
    paused: bool,
    after: Duration,
    queue: VecDeque<(u128, u128)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Identity {
    pub user: u32,
    pub session: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pid: u32,
    lifetime: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Unavailable,
    Capacity,
    Encoding,
}

pub enum Fault {
    Permanent(&'static str),
    Transient(&'static str),
}

type Source = Box<dyn Iterator<Item = Event>>;

struct Process {
    retries: usize,
    supervised: bool,
    origin: Duration,
    retry_at: Option<Duration>,
    target: Target,
    owner: Option<Identity>,
    readers: HashMap<u64, Reader>,
    time: Duration,
    source: Option<Capture>,
    open: Box<dyn Fn() -> Result<Source, Fault>>,
}

#[derive(Default)]
pub struct Hub {
    processes: RefCell<HashMap<u32, Process>>,
    next: Cell<u64>,
    stopped: Cell<bool>,
}

pub struct Client<'a> {
    hub: &'a Hub,
    target: Target,
    id: u64,
}

impl Hub {
    pub fn launch<I: Iterator<Item = Event> + 'static>(
        &self,
        pid: u32,
        owner: Option<Identity>,
        open: impl Fn() -> I + 'static,
    ) -> Target {
        self.register(pid, owner, false, move || Ok(open()))
    }

    pub fn supervise<I: Iterator<Item = Event> + 'static>(
        &self,
        pid: u32,
        owner: Option<Identity>,
        open: impl Fn() -> Result<I, Fault> + 'static,
    ) -> Target {
        self.register(pid, owner, true, open)
    }

    fn register<I: Iterator<Item = Event> + 'static>(
        &self,
        pid: u32,
        owner: Option<Identity>,
        supervised: bool,
        open: impl Fn() -> Result<I, Fault> + 'static,
    ) -> Target {
        self.next.set(self.next.get() + 1);
        let target = Target { pid, lifetime: self.next.get() };
        self.processes.borrow_mut().insert(
            pid,
            Process {
                target,
                owner,
                readers: HashMap::new(),
                time: Duration::ZERO,
                source: None,
                retries: 0,
                supervised,
                origin: Duration::ZERO,
                retry_at: None,
                open: Box::new(move || open().map(|s| Box::new(s) as Source)),
            },
        );
        target
    }

    pub fn subscribe(&self, caller: Option<Identity>, target: Target) -> Result<Client<'_>, Error> {
        let mut table = self.processes.borrow_mut();
        let full = table.values().filter(|p| p.occupied()).count() >= 4;
        let process = table.get_mut(&target.pid).ok_or(Error::Unavailable)?;
        if self.stopped.get()
            || target.pid == 0
            || caller.is_none()
            || caller != process.owner
            || target != process.target
        {
            return Err(Error::Unavailable);
        }
        let start = !process.occupied() && (!process.supervised || process.readers.is_empty());
        if start {
            if full {
                return Err(Error::Capacity);
            }
            process.time = Duration::ZERO;
        }
        self.next.set(self.next.get() + 1);
        let id = self.next.get();
        let mut reader = Reader {
            after: process.time,
            reading: Reading { time: process.time, state: State::Gathering, ..Reading::default() },
            ..Reader::default()
        };
        if !start && process.source.is_none() {
            if let Some(existing) = process.readers.values().next() {
                reader.reading = existing.reading;
                reader.interrupted = true;
                reader.retry_at = process.retry_at;
            }
        }
        process.readers.insert(id, reader);
        if start {
            process.connect();
        }
        Ok(Client { hub: self, target, id })
    }

    pub fn advance(&self) {
        for process in self.processes.borrow_mut().values_mut() {
            if !process.occupied() {
                continue;
            }
            process.time += Duration::from_millis(250);
            if process.retry_at == Some(process.time) {
                process.connect();
                continue;
            }
            let Some(source) = &mut process.source else { continue };
            let mut reading = Reading { time: process.time - process.origin, ..Reading::default() };
            // Publish only after the entire tick passes the source checks.
            let mut intervals = Vec::new();
            if let Err(reason) = source.collect(&mut reading, |start, end| {
                intervals.push((start + process.origin, end + process.origin))
            }) {
                process.interrupt(reason);
                continue;
            }
            if reading.state == State::Active {
                process.retries = 0;
            }
            reading.time = process.time;
            for reader in process.readers.values_mut() {
                if !reader.interrupted && !reader.paused {
                    reader.reading = reading;
                    if !reader.after.is_zero() && reader.after >= process.origin {
                        let cutoff = reader.after - process.origin;
                        let first = source.ticks.partition_point(|&at| at <= cutoff);
                        let mut fresh = Reading { time: process.time - process.origin, ..Reading::default() };
                        source.summarize(
                            &mut fresh,
                            reading.fps == Some(0.0) && process.time - reader.after >= Duration::from_secs(1),
                            first,
                        );
                        fresh.time = process.time;
                        reader.reading = fresh;
                    }
                }
                reader.publish(&intervals);
            }
        }
    }

    pub fn exit(&self, target: Target) {
        let mut table = self.processes.borrow_mut();
        if table.get(&target.pid).is_some_and(|p| p.target == target) {
            table.remove(&target.pid);
        }
    }

    /// A changed or unresolved session revokes all existing subscriptions.
    pub fn identify(&self, target: Target, owner: Option<Identity>) {
        let mut table = self.processes.borrow_mut();
        if let Some(p) = table.get_mut(&target.pid).filter(|p| p.target == target && p.owner != owner) {
            p.owner = owner;
            p.readers.clear();
            p.source = None;
            p.retry_at = None;
            p.retries = 0;
        }
    }

    pub fn restart(&self) {
        for p in self.processes.borrow_mut().values_mut().filter(|p| p.source.is_some()) {
            p.interrupt("service restarted");
        }
    }

    pub fn shutdown(&self) {
        self.stopped.set(true);
        self.processes.borrow_mut().clear();
    }
}

impl Process {
    fn occupied(&self) -> bool {
        self.source.is_some() || self.retry_at.is_some()
    }

    fn connect(&mut self) {
        self.retry_at = None;
        match (self.open)() {
            Ok(source) => {
                self.origin = self.time;
                let mut capture = Capture::new(1, source);
                capture.watch_silence = true;
                self.source = Some(capture);
                for r in self.readers.values_mut().filter(|r| self.supervised || !r.interrupted) {
                    r.interrupted = false;
                    r.retry_at = None;
                    r.reading = Reading {
                        time: self.time,
                        state: if r.paused { State::Paused } else { State::Gathering },
                        ..Reading::default()
                    };
                }
            }
            Err(Fault::Permanent(remedy)) => self.notify(State::Unavailable(remedy)),
            Err(Fault::Transient(reason)) => self.interrupt(reason),
        }
    }

    fn interrupt(&mut self, reason: &'static str) {
        self.source = None;
        let mut state = State::Interrupted(reason);
        if self.supervised {
            if let Some(wait) = [1, 5, 30].get(self.retries) {
                self.retry_at = Some(self.time + Duration::from_secs(*wait));
                self.retries += 1;
            } else {
                state = State::Failed(reason);
            }
        }
        self.notify(state);
    }

    fn notify(&mut self, state: State) {
        for r in self.readers.values_mut() {
            r.interrupted = true;
            r.retry_at = self.retry_at;
            r.reading = Reading { state, time: self.time, ..Reading::default() };
            if self.supervised {
                r.queue.clear();
                r.gap = matches!(state, State::Interrupted(_)).then_some(r.reading);
            }
        }
    }
}

impl Reader {
    fn publish(&mut self, intervals: &[(Duration, Duration)]) {
        if self.paused || self.interrupted {
            return;
        }
        for &(start, end) in intervals {
            // The display at the resume tick still belongs to the previous period.
            if self.after.is_zero() || start > self.after {
                if self.queue.len() == 4096 {
                    self.queue.pop_front();
                    self.missed += 1;
                }
                self.queue.push_back((start.as_nanos(), end.as_nanos()));
            }
        }
    }
}

impl Drop for Client<'_> {
    fn drop(&mut self) {
        if let Some(p) = self.hub.processes.borrow_mut().get_mut(&self.target.pid) {
            p.readers.remove(&self.id);
            if p.readers.is_empty() || (!p.supervised && p.readers.values().all(|r| r.interrupted)) {
                p.retries = 0;
                p.retry_at = None;
                p.source = None;
            }
        }
    }
}

impl Client<'_> {
    pub fn retry(&mut self) -> Result<(), Error> {
        let mut table = self.hub.processes.borrow_mut();
        let full = table.values().filter(|p| p.occupied()).count() >= 4;
        let p = table.get_mut(&self.target.pid).ok_or(Error::Unavailable)?;
        let r = p.readers.get(&self.id).ok_or(Error::Unavailable)?;
        if !matches!(r.reading.state, State::Failed(_)) {
            return Err(Error::Unavailable);
        }
        if full {
            return Err(Error::Capacity);
        }
        p.retries = 0;
        p.connect();
        Ok(())
    }

    pub fn cancel(self) {
        drop(self);
    }

    fn with_reader<T>(&self, f: impl FnOnce(&mut Reader, Duration) -> T) -> Result<T, Error> {
        let mut table = self.hub.processes.borrow_mut();
        let p = table.get_mut(&self.target.pid).ok_or(Error::Unavailable)?;
        let r = p.readers.get_mut(&self.id).ok_or(Error::Unavailable)?;
        Ok(f(r, p.time))
    }

    pub fn pause(&mut self, paused: bool) -> Result<(), Error> {
        self.with_reader(|r, time| {
            if r.interrupted {
                return Err(Error::Unavailable);
            }
            if r.paused != paused {
                r.paused = paused;
                r.reading = Reading {
                    state: if paused { State::Paused } else { State::Gathering },
                    time,
                    ..Reading::default()
                };
                r.after = time;
                r.queue.clear();
            }
            Ok(())
        })?
    }

    pub async fn read_line(&mut self) -> Result<Vec<u8>, Error> {
        let mut bytes = Vec::new();
        sol_ipc::framing::write_message(&mut bytes, &self.read()?).await.map_err(|_| Error::Encoding)?;
        if bytes.len() > sol_ipc::framing::MAX_MESSAGE_BYTES {
            return Err(Error::Encoding);
        }
        Ok(bytes)
    }

    pub fn read(&mut self) -> Result<Batch, Error> {
        self.with_reader(|r, _| {
            if let Some(reading) = r.gap.take() {
                return Batch {
                    reading,
                    missed: std::mem::take(&mut r.missed),
                    interrupted: true,
                    retry_at: r.retry_at,
                    ..Batch::default()
                };
            }
            Batch {
                reading: r.reading,
                retry_at: r.retry_at,
                missed: std::mem::take(&mut r.missed),
                interrupted: r.interrupted,
                intervals: r.queue.drain(..r.queue.len().min(256)).collect(),
            }
        })
    }
}

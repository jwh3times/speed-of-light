//! Controlled process table. Only the harness supplies identities and lifetimes.
use super::{Capture, Event, Reading};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    time::Duration,
};

#[derive(Debug, Default, serde::Serialize)]
pub struct Batch {
    pub missed: u64,
    pub interrupted: bool,
    /// Pairs of start and end timestamps in nanoseconds since capture began.
    pub intervals: Vec<(u128, u128)>,
}

#[derive(Default)]
struct Reader {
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

struct Process {
    target: Target,
    owner: Option<Identity>,
    readers: HashMap<u64, Reader>,
    time: Duration,
    source: Option<Capture>,
    open: Box<dyn Fn() -> Box<dyn Iterator<Item = Event>>>,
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
                open: Box::new(move || Box::new(open())),
            },
        );
        target
    }

    pub fn subscribe(&self, caller: Option<Identity>, target: Target) -> Result<Client<'_>, Error> {
        let mut table = self.processes.borrow_mut();
        let full = table.values().filter(|p| p.source.is_some()).count() >= 4;
        let process = table.get_mut(&target.pid).ok_or(Error::Unavailable)?;
        if self.stopped.get()
            || target.pid == 0
            || caller.is_none()
            || caller != process.owner
            || target != process.target
        {
            return Err(Error::Unavailable);
        }
        if process.source.is_none() {
            if full {
                return Err(Error::Capacity);
            }
            process.time = Duration::ZERO;
            process.source = Some(Capture::new(1, (process.open)()));
        }
        self.next.set(self.next.get() + 1);
        let id = self.next.get();
        process.readers.insert(id, Reader { after: process.time, ..Reader::default() });
        Ok(Client { hub: self, target, id })
    }

    pub fn advance(&self) {
        for process in self.processes.borrow_mut().values_mut() {
            let Some(source) = &mut process.source else { continue };
            process.time += Duration::from_millis(250);
            let mut reading = Reading { time: process.time, ..Reading::default() };
            // Publish only after the entire tick passes the source checks.
            let mut intervals = Vec::new();
            if source.collect(&mut reading, |start, end| intervals.push((start, end))).is_err() {
                process.source = None;
                for reader in process.readers.values_mut() {
                    reader.interrupted = true;
                }
                continue;
            }
            for reader in process.readers.values_mut() {
                reader.publish(&intervals);
            }
        }
    }

    pub fn shutdown(&self) {
        self.stopped.set(true);
        self.processes.borrow_mut().clear();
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
            if p.readers.values().all(|r| r.interrupted) {
                p.source = None;
            }
        }
    }
}

impl Client<'_> {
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
        self.with_reader(|r, _| Batch {
            missed: std::mem::take(&mut r.missed),
            interrupted: r.interrupted,
            intervals: r.queue.drain(..r.queue.len().min(256)).collect(),
        })
    }
}

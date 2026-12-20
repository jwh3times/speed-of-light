//! A machine whose GPUs drop off the bus and come back, captured on virtual time.
#![allow(dead_code, clippy::unwrap_used)]
use sol_core::{
    Backend, BackendError, Capabilities, ClockDomain, DeviceError, DeviceInfo, DeviceResult, GpuDevice,
    MhzOffset, Milliwatts, Percent, Telemetry, TuningState, Vendor,
    recording::{Due, Stop, TimedCapture},
    sim::{SimConfig, SimulatedGpu},
};
use std::{
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

/// Simulated GPUs that can drop off the bus, come back with a new handle, or be plugged in, on a
/// backend whose discovery can fail.
#[derive(Debug, Clone, Default)]
pub struct Machine(Arc<Mutex<Bus>>);

#[derive(Debug, Default)]
struct Bus {
    look: Option<Look>,
    slots: Vec<Slot>,
    discovery_fails: bool,
}

#[derive(Debug)]
struct Slot {
    id: String,
    gpu: SimulatedGpu,
    present: bool,
    /// The one read every handle to it answers `Lost`, shared with the handles handed out.
    lost_read: Arc<Mutex<Option<Read>>>,
}

/// One of the reads capture makes each poll.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Read {
    Telemetry,
    TuningState,
    FanTargets,
}

/// How a hardware backend presents its cards, for a machine that stands in for one.
#[derive(Debug, Clone, Copy)]
pub struct Look {
    pub label: &'static str,
    pub vendor: Vendor,
    pub name: &'static str,
    pub architecture: &'static str,
}

impl Machine {
    /// The simulator's backend, with a GPU for each ID.
    pub fn with(ids: &[&str]) -> Self {
        let machine = Self::default();
        for id in ids {
            machine.plug(id);
        }
        machine
    }

    /// A hardware backend's cards, played by simulated GPUs.
    pub fn hardware(look: Look, ids: &[&str]) -> Self {
        let machine = Self::with(ids);
        machine.bus().look = Some(look);
        machine
    }

    fn bus(&self) -> MutexGuard<'_, Bus> {
        self.0.lock().unwrap()
    }

    pub fn plug(&self, id: &str) {
        let gpu = SimulatedGpu::with_id(SimConfig::default(), id);
        let lost_read = Arc::default();
        self.bus().slots.push(Slot { id: id.into(), gpu, present: true, lost_read });
    }

    /// Off the bus: its handle answers `Lost`, and discovery no longer lists it.
    pub fn lose(&self, id: &str) {
        let mut bus = self.bus();
        let slot = bus.slots.iter_mut().find(|s| s.id == id).unwrap();
        slot.gpu.with_faults(|f| f.device_lost = true);
        slot.present = false;
    }

    /// Lost, though discovery still lists it: every handle to it answers `Lost`.
    pub fn fail(&self, id: &str) {
        let bus = self.bus();
        let slot = bus.slots.iter().find(|s| s.id == id).unwrap();
        slot.gpu.with_faults(|f| f.device_lost = true);
    }

    /// Lost to one read only: every handle to it answers `Lost` to `read`, and the rest as usual.
    pub fn lose_read(&self, id: &str, read: Read) {
        let bus = self.bus();
        let slot = bus.slots.iter().find(|s| s.id == id).unwrap();
        *slot.lost_read.lock().unwrap() = Some(read);
    }

    /// Back on the bus. The old handle stays lost; discovery hands out a new one.
    pub fn restore(&self, id: &str) {
        let mut bus = self.bus();
        let slot = bus.slots.iter_mut().find(|s| s.id == id).unwrap();
        slot.gpu = SimulatedGpu::with_id(SimConfig::default(), id);
        slot.present = true;
        slot.lost_read = Arc::default();
    }

    pub fn fail_discovery(&self, fails: bool) {
        self.bus().discovery_fails = fails;
    }

    pub fn label(&self) -> &'static str {
        self.bus().look.map_or("simulated", |look| look.label)
    }
}

impl Backend for Machine {
    fn name(&self) -> &'static str {
        self.label()
    }
    fn devices(&mut self) -> Result<Vec<Box<dyn GpuDevice>>, BackendError> {
        let bus = self.bus();
        if bus.discovery_fails {
            return Err(BackendError::NotReady("private driver text".into()));
        }
        let present = bus.slots.iter().filter(|s| s.present);
        Ok(present.map(|s| Box::new(Card::new(bus.look, s)) as Box<dyn GpuDevice>).collect())
    }
}

/// A handle to a slot's simulated GPU, presented as a hardware backend's card when the machine
/// has a look.
#[derive(Debug)]
struct Card {
    info: DeviceInfo,
    gpu: SimulatedGpu,
    lost_read: Arc<Mutex<Option<Read>>>,
}

impl Card {
    fn new(look: Option<Look>, slot: &Slot) -> Self {
        let gpu = slot.gpu.clone();
        let info = match look {
            None => gpu.info().clone(),
            Some(look) => DeviceInfo {
                vendor: look.vendor,
                name: look.name.into(),
                architecture: Some(look.architecture.into()),
                ..gpu.info().clone()
            },
        };
        Self { info, gpu, lost_read: slot.lost_read.clone() }
    }

    fn lost(&self, read: Read) -> DeviceResult<()> {
        if *self.lost_read.lock().unwrap() == Some(read) { Err(DeviceError::Lost) } else { Ok(()) }
    }
}

impl GpuDevice for Card {
    fn info(&self) -> &DeviceInfo {
        &self.info
    }
    fn capabilities(&self) -> DeviceResult<Capabilities> {
        self.gpu.capabilities()
    }
    fn telemetry(&self) -> DeviceResult<Telemetry> {
        self.lost(Read::Telemetry)?;
        self.gpu.telemetry()
    }
    fn tuning_state(&self) -> DeviceResult<TuningState> {
        self.lost(Read::TuningState)?;
        self.gpu.tuning_state()
    }
    fn fan_targets(&self) -> DeviceResult<Vec<Option<Percent>>> {
        self.lost(Read::FanTargets)?;
        self.gpu.fan_targets()
    }
    fn set_power_limit(&mut self, limit: Milliwatts) -> DeviceResult<()> {
        self.gpu.set_power_limit(limit)
    }
    fn set_clock_offset(&mut self, domain: ClockDomain, offset: MhzOffset) -> DeviceResult<()> {
        self.gpu.set_clock_offset(domain, offset)
    }
    fn set_fan_duty(&mut self, duty: Percent) -> DeviceResult<()> {
        self.gpu.set_fan_duty(duty)
    }
    fn set_fans_auto(&mut self) -> DeviceResult<()> {
        self.gpu.set_fans_auto()
    }
}

/// A clock the test moves.
#[derive(Debug, Clone, Default)]
pub struct Virtual(Arc<AtomicU64>);

impl Virtual {
    pub fn now(&self) -> Duration {
        Duration::from_nanos(self.0.load(Ordering::SeqCst))
    }
    pub fn set(&self, at: Duration) {
        self.0.store(at.as_nanos() as u64, Ordering::SeqCst);
    }
}

/// Capture `machine` on virtual time into segments of at most `limit` bytes, polling once a
/// second from 0 to `last` seconds. Before the poll at each second, `events` may change the
/// machine.
pub fn capture(
    machine: &Machine,
    last: u64,
    limit: usize,
    mut events: impl FnMut(u64, &Machine),
) -> Vec<String> {
    capture_all(std::slice::from_ref(machine), last, limit, |s| events(s, machine))
}

/// Capture several machines, each as its own backend, as [`capture`] does one.
pub fn capture_all(
    machines: &[Machine],
    last: u64,
    limit: usize,
    mut events: impl FnMut(u64),
) -> Vec<String> {
    let clock = Virtual::default();
    let mut capture = TimedCapture::with_clock({
        let clock = clock.clone();
        move || clock.now()
    });
    for machine in machines {
        capture.open(machine.label(), || Ok(Box::new(machine.clone())));
    }
    let mut second = None;
    let mut segments = Vec::new();
    loop {
        let mut out = Vec::new();
        let stop = capture
            .write_segment(&mut out, limit, || {
                let s = second.map_or(0, |s| s + 1);
                second = Some(s);
                clock.set(Duration::from_secs(s));
                events(s);
                if s <= last { Due::Sample } else { Due::Complete }
            })
            .unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(!text.contains("private") && !text.contains("secret"), "a raw ID or driver text leaked");
        segments.push(text);
        match stop {
            Stop::Rotated => {}
            Stop::Complete | Stop::Interrupted => return segments,
            Stop::SizeLimit => panic!("a sample didn't fit a {limit}-byte segment"),
            Stop::Recovered => panic!("the writer never ends a segment recovered"),
        }
    }
}

//! Ordered replay of recorded GPU operations (ADR 0008). Each GPU answers its own calls in the
//! recorded order with the recorded results, and nothing else: there is no state model, so a
//! driver that accepted a write and kept its old value still reads back the old value.

use crate::{
    Backend, BackendError, Capabilities, ClockDomain, DeviceId, DeviceInfo, DeviceResult, GpuDevice,
    MhzOffset, Milliwatts, Percent, Telemetry, TuningState,
};
use std::{
    collections::VecDeque,
    fmt,
    ops::Range,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

/// One device call and the result the driver returned for it.
#[derive(Debug, Clone, PartialEq)]
pub enum Operation {
    Capabilities(DeviceResult<Capabilities>),
    Telemetry(DeviceResult<Telemetry>),
    TuningState(DeviceResult<TuningState>),
    FanTargets(DeviceResult<Vec<Option<Percent>>>),
    SetPowerLimit(Milliwatts, DeviceResult<()>),
    SetClockOffset(ClockDomain, MhzOffset, DeviceResult<()>),
    SetFanDuty(Percent, DeviceResult<()>),
    SetFansAuto(DeviceResult<()>),
}

impl Operation {
    /// The call this operation answers, with its exact arguments.
    pub fn call(&self) -> Call {
        match self {
            Self::Capabilities(_) => Call::Capabilities,
            Self::Telemetry(_) => Call::Telemetry,
            Self::TuningState(_) => Call::TuningState,
            Self::FanTargets(_) => Call::FanTargets,
            Self::SetPowerLimit(limit, _) => Call::SetPowerLimit(*limit),
            Self::SetClockOffset(domain, offset, _) => Call::SetClockOffset(*domain, *offset),
            Self::SetFanDuty(duty, _) => Call::SetFanDuty(*duty),
            Self::SetFansAuto(_) => Call::SetFansAuto,
        }
    }
}

/// A call made through the backend API. Write arguments must match exactly.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Call {
    Discovery,
    Capabilities,
    Telemetry,
    TuningState,
    FanTargets,
    SetPowerLimit(Milliwatts),
    SetClockOffset(ClockDomain, MhzOffset),
    SetFanDuty(Percent),
    SetFansAuto,
}

// Exact values, not the rounded ones the units display: a mismatch must be visible.
impl fmt::Display for Call {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Discovery => f.write_str("devices()"),
            Self::Capabilities => f.write_str("capabilities()"),
            Self::Telemetry => f.write_str("telemetry()"),
            Self::TuningState => f.write_str("tuning_state()"),
            Self::FanTargets => f.write_str("fan_targets()"),
            Self::SetPowerLimit(limit) => write!(f, "set_power_limit({} mW)", limit.0),
            Self::SetClockOffset(domain, offset) => {
                write!(f, "set_clock_offset({domain}, {:+} MHz)", offset.0)
            }
            Self::SetFanDuty(duty) => write!(f, "set_fan_duty({} %)", duty.get()),
            Self::SetFansAuto => f.write_str("set_fans_auto()"),
        }
    }
}

/// A GPU in a [`Script`]. Use it only with the script that returned it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gpu(usize);

/// A recorded result at its place on the recording's timeline.
#[derive(Debug, Clone, PartialEq)]
pub struct Observed<T> {
    pub start: Duration,
    pub duration: Duration,
    pub value: T,
}

/// A response the test supplies for a call the recording never saw. It is kept apart from the
/// evidence and is no evidence about the driver.
#[derive(Debug, Clone)]
struct Synthetic {
    before: usize,
    duration: Duration,
    operation: Operation,
}

#[derive(Debug, Clone)]
struct Device {
    info: DeviceInfo,
    observed: Vec<Observed<Operation>>,
    synthetic: Vec<Synthetic>,
}

/// The evidence a [`Replay`] serves: discovery outcomes and each GPU's operations in order,
/// with any synthetic responses a test added kept apart from them.
#[derive(Debug, Clone, Default)]
pub struct Script {
    inherited_devices: Option<usize>,
    devices: Vec<Device>,
    discoveries: Vec<Observed<Result<Vec<Gpu>, BackendError>>>,
    selection: Option<Range<Duration>>,
    left_out: Vec<Call>,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ScriptError {
    #[error("{0:?} is not a GPU of this script")]
    UnknownGpu(Gpu),
    #[error("the script already has a GPU {0}")]
    DuplicateDevice(DeviceId),
    #[error("one discovery lists {0:?} twice")]
    DiscoveredTwice(Gpu),
    /// Calls on one track run one after another, so each starts after the last one ended.
    #[error("{track} operation {index} starts before the previous one ended or ends past the timeline")]
    Overlap { track: Track, index: usize },
    #[error("{track} has no operation {index} to place a synthetic response before")]
    NoSuchOperation { track: Track, index: usize },
    #[error("a selection must hold some time")]
    EmptySelection,
    /// Only a device's reads can be left out: a write left out could hide a skipped restore.
    #[error("{0} can't be left out: only a device's reads can")]
    NotADeviceRead(Call),
}

fn append<T>(
    track: impl FnOnce() -> Track,
    list: &mut Vec<Observed<T>>,
    next: Observed<T>,
) -> Result<(), ScriptError> {
    let after_last = list.last().is_none_or(|last| last.start + last.duration <= next.start);
    if !after_last || next.start.checked_add(next.duration).is_none() {
        return Err(ScriptError::Overlap { track: track(), index: list.len() });
    }
    list.push(next);
    Ok(())
}

impl Script {
    /// Initial discovery and its GPUs' first capabilities are context, even when a coarse
    /// clock puts them at the same instant as the first poll. Later GPUs join during replay.
    pub(super) fn inherit_discovery(&mut self) {
        self.inherited_devices = Some(self.devices.len());
    }

    /// Add a GPU by its recorded identity, which a divergence names, so it must be unique.
    pub fn add_device(&mut self, info: DeviceInfo) -> Result<Gpu, ScriptError> {
        if self.devices.iter().any(|device| device.info.id == info.id) {
            return Err(ScriptError::DuplicateDevice(info.id));
        }
        self.devices.push(Device { info, observed: Vec::new(), synthetic: Vec::new() });
        Ok(Gpu(self.devices.len() - 1))
    }

    /// Record the next call to [`Backend::devices`] and its outcome.
    pub fn discover(
        &mut self,
        start: Duration,
        duration: Duration,
        outcome: Result<Vec<Gpu>, BackendError>,
    ) -> Result<(), ScriptError> {
        if let Ok(gpus) = &outcome {
            for (i, gpu) in gpus.iter().enumerate() {
                if gpu.0 >= self.devices.len() {
                    return Err(ScriptError::UnknownGpu(*gpu));
                }
                if gpus[..i].contains(gpu) {
                    return Err(ScriptError::DiscoveredTwice(*gpu));
                }
            }
        }
        append(|| Track::Discovery, &mut self.discoveries, Observed { start, duration, value: outcome })
    }

    /// Record the next operation `gpu` performed.
    pub fn observe(
        &mut self,
        gpu: Gpu,
        start: Duration,
        duration: Duration,
        operation: Operation,
    ) -> Result<(), ScriptError> {
        let device = self.devices.get_mut(gpu.0).ok_or(ScriptError::UnknownGpu(gpu))?;
        let track = || Track::Device(device.info.id.clone());
        append(track, &mut device.observed, Observed { start, duration, value: operation })
    }

    /// The operations recorded for `gpu`, without any synthetic response.
    pub fn observed(&self, gpu: Gpu) -> Result<&[Observed<Operation>], ScriptError> {
        Ok(&self.devices.get(gpu.0).ok_or(ScriptError::UnknownGpu(gpu))?.observed)
    }

    /// Answer a call the recording never saw, such as one a fix introduces, just before recorded
    /// operation `before` (or after the last when `before` is their count). It starts as soon as
    /// it is called and takes `duration`. Several before one operation are served in the order
    /// added. Replay reports it as synthetic, and the recorded operations are left as they were.
    pub fn synthesize(
        &mut self,
        gpu: Gpu,
        before: usize,
        duration: Duration,
        operation: Operation,
    ) -> Result<(), ScriptError> {
        let device = self.devices.get_mut(gpu.0).ok_or(ScriptError::UnknownGpu(gpu))?;
        if before > device.observed.len() {
            let track = Track::Device(device.info.id.clone());
            return Err(ScriptError::NoSuchOperation { track, index: before });
        }
        device.synthetic.push(Synthetic { before, duration, operation });
        Ok(())
    }

    /// Replay only the operations and discoveries that start within `range`, for a test focused
    /// on one interval. All of them must be used, and none after it is answered. Discoveries
    /// before it are context: they are answered first, in order, so the test can find its GPUs,
    /// but they need not all be used and take no virtual time, which starts at the selection's
    /// start. So is each GPU's last capabilities read before it, so the code under test can adopt
    /// its GPUs: it answers `capabilities()` if that is the GPU's first call, and a first call
    /// to anything else passes it by. A GPU's synthetic responses count only where the
    /// selection holds some of its recorded operations.
    pub fn select(&mut self, range: Range<Duration>) -> Result<(), ScriptError> {
        if range.is_empty() {
            return Err(ScriptError::EmptySelection);
        }
        self.selection = Some(range);
        Ok(())
    }

    /// Replay without `read`, a device read the code under test never makes, such as the
    /// tuning state `sol record` reads each sample when the test drives a loop that reads only
    /// telemetry. Its recorded results stay in the evidence, but none is required or answered,
    /// and a call to it diverges. A divergence still numbers operations as the recording does.
    /// Writes and discovery can't be left out, so a skipped restore is still caught.
    pub fn leave_out(&mut self, read: Call) -> Result<(), ScriptError> {
        match read {
            Call::Capabilities | Call::Telemetry | Call::TuningState | Call::FanTargets => {
                self.left_out.push(read);
                Ok(())
            }
            _ => Err(ScriptError::NotADeviceRead(read)),
        }
    }

    /// The script's GPUs, in the order they were added.
    pub fn gpus(&self) -> Vec<Gpu> {
        (0..self.devices.len()).map(Gpu).collect()
    }
}

/// A call's place in a script: a recorded operation by its index, or a synthetic response by
/// the operation it comes before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Position {
    Observed(usize),
    Synthetic { before: usize, nth: usize },
}

impl fmt::Display for Position {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Observed(index) => write!(f, "operation {index}"),
            Self::Synthetic { before, nth } => {
                write!(f, "synthetic operation {nth} before operation {before}")
            }
        }
    }
}

/// Discovery, or one GPU, by its recorded identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Track {
    Discovery,
    Device(DeviceId),
}

impl fmt::Display for Track {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Discovery => f.write_str("discovery"),
            Self::Device(id) => write!(f, "{id}"),
        }
    }
}

/// The scripted call a replay expected, or that nothing was left to answer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Expected {
    Call(Call),
    Nothing,
    EndOfSelection,
}

impl fmt::Display for Expected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Call(call) => call.fmt(f),
            Self::Nothing => f.write_str("no further call"),
            Self::EndOfSelection => f.write_str("the end of the selection"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ReplayError {
    #[error("replay diverged on {track} at {position}: expected {expected}, got {actual}")]
    Unexpected { track: Track, position: Position, expected: Expected, actual: Call },
    #[error("{track} left {remaining} call(s) unused from {position}, starting with {expected}")]
    Unused { track: Track, position: Position, expected: Call, remaining: usize },
}

#[derive(Debug)]
struct Step<T> {
    position: Position,
    // A synthetic response starts at zero, so whenever it is called.
    start: Duration,
    duration: Duration,
    value: T,
    /// Discovery before a selection: answered in order, but optional and off the clock.
    context: bool,
}

impl<T> Step<T> {
    fn observed(index: usize, observed: Observed<T>, context: bool) -> Self {
        let Observed { start, duration, value } = observed;
        Self { position: Position::Observed(index), start, duration, value, context }
    }
}

/// Where a call lands once a queue runs out, and what it finds there.
#[derive(Debug, Clone, Copy)]
struct End {
    position: Position,
    expected: Expected,
}

#[derive(Debug)]
struct Queue<T> {
    track: Track,
    steps: VecDeque<Step<T>>,
    end: End,
}

/// The indices of the recorded calls a selection holds. Calls are in start order, so they
/// are consecutive. Without a selection, all of them.
fn held<T>(observed: &[Observed<T>], selection: Option<&Range<Duration>>, inherited: bool) -> Range<usize> {
    let before = |time: Duration| observed.iter().take_while(|o| o.start < time).count();
    let mut range = selection.map_or(0..observed.len(), |range| before(range.start)..before(range.end));
    range.start = range.start.max(usize::from(inherited).min(range.end));
    range
}

fn end(selection: Option<&Range<Duration>>, held: &Range<usize>) -> End {
    let expected = if selection.is_some() { Expected::EndOfSelection } else { Expected::Nothing };
    End { position: Position::Observed(held.end), expected }
}

impl Queue<Result<Vec<Gpu>, BackendError>> {
    fn discovery(
        observed: Vec<Observed<Result<Vec<Gpu>, BackendError>>>,
        selection: Option<&Range<Duration>>,
        inherited: bool,
    ) -> Self {
        let held = held(&observed, selection, inherited);
        let steps = observed
            .into_iter()
            .enumerate()
            .take(held.end)
            .map(|(index, o)| Step::observed(index, o, index < held.start))
            .collect();
        Self { track: Track::Discovery, steps, end: end(selection, &held) }
    }
}

impl Queue<Operation> {
    fn device(
        device: Device,
        selection: Option<&Range<Duration>>,
        left_out: &[Call],
        inherited: bool,
    ) -> Self {
        let held = held(&device.observed, selection, inherited);
        let kept = |o: &Observed<Operation>| !left_out.contains(&o.value.call());
        // The GPU's capabilities as last read before a selection: context, like discovery.
        let capabilities = selection.and_then(|_| {
            device.observed[..held.start].iter().rposition(|o| matches!(o.value, Operation::Capabilities(_)))
        });
        let mut synthetic = device.synthetic;
        synthetic.sort_by_key(|s| s.before);
        let mut synthetic = synthetic.into_iter().peekable();
        let mut observed = device.observed.into_iter();
        let mut steps = VecDeque::new();
        for index in 0..=observed.len() {
            let mut nth = 0;
            while let Some(s) = synthetic.next_if(|s| s.before == index) {
                // One placed after the selection's last operation still belongs to it.
                if !held.is_empty() && (held.start..=held.end).contains(&index) {
                    steps.push_back(Step {
                        position: Position::Synthetic { before: index, nth },
                        start: Duration::ZERO,
                        duration: s.duration,
                        value: s.operation,
                        context: false,
                    });
                }
                nth += 1;
            }
            match observed.next() {
                Some(o) if !kept(&o) => {}
                Some(o) if held.contains(&index) => steps.push_back(Step::observed(index, o, false)),
                Some(o) if capabilities == Some(index) => steps.push_back(Step::observed(index, o, true)),
                _ => {}
            }
        }
        Self { track: Track::Device(device.info.id), steps, end: end(selection, &held) }
    }
}

impl<T> Queue<T> {
    fn unused(&self, call: impl Fn(&T) -> Call) -> Option<ReplayError> {
        let mut required = self.steps.iter().filter(|step| !step.context);
        let step = required.next()?;
        Some(ReplayError::Unused {
            track: self.track.clone(),
            position: step.position,
            expected: call(&step.value),
            remaining: 1 + required.count(),
        })
    }
}

/// A call the replay answered. `waited` is the virtual time that passed before the call began,
/// the gap between polls; `took` is how long the driver took to answer it.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub track: Track,
    pub position: Position,
    pub call: Call,
    pub waited: Duration,
    pub took: Duration,
}

#[derive(Debug)]
struct State {
    discoveries: Queue<Result<Vec<Gpu>, BackendError>>,
    devices: Vec<(DeviceInfo, Queue<Operation>)>,
    progress: Progress,
}

impl State {
    /// The first divergence, or else the first call the script requires that nothing made.
    fn verdict(&self) -> Result<(), ReplayError> {
        if let Some(error) = &self.progress.divergence {
            return Err(error.clone());
        }
        let discovery = self.discoveries.unused(|_| Call::Discovery);
        let mut devices = self.devices.iter().filter_map(|(_, queue)| queue.unused(Operation::call));
        discovery.or_else(|| devices.next()).map_or(Ok(()), Err)
    }
}

// A test that never asks for the verdict still fails on a call nothing made, such as a skipped
// restore. A divergence has already panicked, and a second panic while unwinding would abort.
impl Drop for State {
    fn drop(&mut self) {
        if !self.progress.finished
            && !std::thread::panicking()
            && let Err(error @ ReplayError::Unused { .. }) = self.verdict()
        {
            panic!("{error}");
        }
    }
}

/// How far the replay has got: virtual time, the calls answered, and the first divergence.
#[derive(Debug, Default)]
struct Progress {
    now: Duration,
    events: Vec<Event>,
    divergence: Option<ReplayError>,
    /// Whether the test has read the verdict through [`Replay::finish`].
    finished: bool,
}

impl Progress {
    // Answer `actual` from the front of `queue`, or latch the first divergence. A call starts at
    // its recorded start, or now if that has passed, and then takes its recorded duration.
    fn take<T>(
        &mut self,
        queue: &mut Queue<T>,
        actual: Call,
        call: impl Fn(&T) -> Call,
    ) -> Result<T, ReplayError> {
        let Self { now, events, divergence, .. } = self;
        if let Some(error) = divergence {
            return Err(error.clone());
        }
        // Context is optional: a call that passes it by leaves it unanswered for good.
        while queue.steps.front().is_some_and(|step| step.context && call(&step.value) != actual) {
            queue.steps.pop_front();
        }
        match queue.steps.pop_front() {
            Some(step) if call(&step.value) == actual => {
                let Step { position, start, duration, value, context } = step;
                let begin = start.max(*now);
                events.push(Event {
                    track: queue.track.clone(),
                    position,
                    call: actual,
                    waited: begin - *now,
                    took: duration,
                });
                // When a call on another GPU has run past this call's recorded start, it starts
                // now and keeps its recorded duration: the polling gap shrinks, the latency doesn't.
                // Context from before a selection happened before the clock started.
                if !context {
                    *now = begin.saturating_add(duration);
                }
                Ok(value)
            }
            front => {
                let End { position, expected } = front.as_ref().map_or(queue.end, |step| End {
                    position: step.position,
                    expected: Expected::Call(call(&step.value)),
                });
                let error =
                    ReplayError::Unexpected { track: queue.track.clone(), position, expected, actual };
                if let Some(step) = front {
                    queue.steps.push_front(step);
                }
                *divergence = Some(error.clone());
                Err(error)
            }
        }
    }
}

/// Serves a [`Script`] through the backend API. A call the script does not expect next fails
/// the test: it panics with the divergence, which [`Replay::finish`] also returns. A result is
/// never invented, because a made-up answer could make faulty code look safe. When the last
/// handle is dropped, a call the script requires that nothing made also fails the test, unless
/// [`Replay::finish`] already reported it.
#[derive(Debug, Clone)]
pub struct Replay(Arc<Mutex<State>>);

impl Replay {
    pub fn new(script: Script) -> Self {
        let selection = script.selection.as_ref();
        let devices = script
            .devices
            .into_iter()
            .enumerate()
            .map(|(i, device)| {
                let inherited = i < script.inherited_devices.unwrap_or_default();
                (device.info.clone(), Queue::device(device, selection, &script.left_out, inherited))
            })
            .collect();
        let now = selection.map_or(Duration::ZERO, |range| range.start);
        Self(Arc::new(Mutex::new(State {
            discoveries: Queue::discovery(script.discoveries, selection, script.inherited_devices.is_some()),
            devices,
            progress: Progress { now, ..Progress::default() },
        })))
    }

    /// Virtual time since the recording's origin: where the last answered call ended.
    pub fn now(&self) -> Duration {
        self.lock().progress.now
    }

    /// Every call answered so far, in the order it was made.
    pub fn events(&self) -> Vec<Event> {
        self.lock().progress.events.clone()
    }

    /// A backend whose discovery answers from the script. Every device it returns shares the
    /// GPU's recorded sequence, including a GPU discovered again.
    pub fn backend(&self) -> ReplayBackend {
        ReplayBackend(self.clone())
    }

    /// The first divergence, or else the first call the script requires that nothing made.
    pub fn finish(&self) -> Result<(), ReplayError> {
        let mut state = self.lock();
        state.progress.finished = true;
        state.verdict()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    // Only discovery hands out a `Gpu`, and the script checked every one it lists.
    fn answer<T>(&self, gpu: Gpu, actual: Call, extract: impl FnOnce(Operation) -> Option<T>) -> T {
        let result = {
            let mut state = self.lock();
            let State { devices, progress, .. } = &mut *state;
            progress.take(&mut devices[gpu.0].1, actual, Operation::call)
        };
        match result.map(extract) {
            Ok(Some(value)) => value,
            Ok(None) => unreachable!("an operation that matches {actual} answers it"),
            Err(error) => diverged(&error),
        }
    }
}

// The lock is released first, so the panic leaves the replay readable for `finish`.
fn diverged(error: &ReplayError) -> ! {
    panic!("{error}")
}

/// The [`Backend`] a [`Replay`] hands to the code under test, while the test keeps the
/// [`Replay`] to read time, events and the verdict.
#[derive(Debug)]
pub struct ReplayBackend(Replay);

impl Backend for ReplayBackend {
    fn name(&self) -> &'static str {
        "replay"
    }

    fn devices(&mut self) -> Result<Vec<Box<dyn GpuDevice>>, BackendError> {
        let outcome = {
            let mut state = self.0.lock();
            let State { discoveries, devices, progress } = &mut *state;
            progress.take(discoveries, Call::Discovery, |_| Call::Discovery).map(|outcome| {
                outcome.map(|gpus| {
                    gpus.into_iter().map(|gpu| (gpu, devices[gpu.0].0.clone())).collect::<Vec<_>>()
                })
            })
        };
        match outcome {
            Ok(outcome) => Ok(outcome?
                .into_iter()
                .map(|(gpu, info)| {
                    Box::new(ScriptedDevice { replay: self.0.clone(), gpu, info }) as Box<dyn GpuDevice>
                })
                .collect()),
            Err(error) => diverged(&error),
        }
    }
}

#[derive(Debug)]
struct ScriptedDevice {
    replay: Replay,
    gpu: Gpu,
    info: DeviceInfo,
}

macro_rules! answer {
    ($self:ident, $call:expr, $pattern:pat => $value:expr) => {
        $self.replay.answer($self.gpu, $call, |operation| match operation {
            $pattern => Some($value),
            _ => None,
        })
    };
}

impl GpuDevice for ScriptedDevice {
    fn info(&self) -> &DeviceInfo {
        &self.info
    }
    fn capabilities(&self) -> DeviceResult<Capabilities> {
        answer!(self, Call::Capabilities, Operation::Capabilities(result) => result)
    }
    fn telemetry(&self) -> DeviceResult<Telemetry> {
        answer!(self, Call::Telemetry, Operation::Telemetry(result) => result)
    }
    fn tuning_state(&self) -> DeviceResult<TuningState> {
        answer!(self, Call::TuningState, Operation::TuningState(result) => result)
    }
    fn fan_targets(&self) -> DeviceResult<Vec<Option<Percent>>> {
        answer!(self, Call::FanTargets, Operation::FanTargets(result) => result)
    }
    fn set_power_limit(&mut self, limit: Milliwatts) -> DeviceResult<()> {
        answer!(self, Call::SetPowerLimit(limit), Operation::SetPowerLimit(_, result) => result)
    }
    fn set_clock_offset(&mut self, domain: ClockDomain, offset: MhzOffset) -> DeviceResult<()> {
        answer!(self, Call::SetClockOffset(domain, offset), Operation::SetClockOffset(_, _, result) => result)
    }
    fn set_fan_duty(&mut self, duty: Percent) -> DeviceResult<()> {
        answer!(self, Call::SetFanDuty(duty), Operation::SetFanDuty(_, result) => result)
    }
    fn set_fans_auto(&mut self) -> DeviceResult<()> {
        answer!(self, Call::SetFansAuto, Operation::SetFansAuto(result) => result)
    }
}

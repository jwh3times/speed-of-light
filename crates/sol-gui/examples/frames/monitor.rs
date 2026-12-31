//! The development window and tray share one reader, independent of GPU polling.
use simulation::feeds::Fault;
use std::{cell::Cell, rc::Rc, time::Duration};

#[allow(dead_code)]
#[path = "../../../sol-service/examples/frame_sim/simulation.rs"]
pub mod simulation;

use simulation::{
    Change, Reading, State,
    feeds::{Client, Hub, Identity, Target},
};

pub const OWNER: Option<Identity> = Some(Identity { user: 1, session: 1 });

#[derive(Clone, Copy, serde::Deserialize)]
pub enum Action {
    Toggle,
    Play,
    Pause,
    Interrupt,
    Exhaust,
    Unavailable,
    Retry,
}

#[derive(Clone, serde::Serialize)]
pub struct Panel {
    pub enabled: bool,
    pub retry: bool,
    pub reason: &'static str,
    pub state: &'static str,
    pub time: String,
    pub values: Measurements,
}

#[derive(Clone, serde::Serialize)]
pub struct Measurements {
    pub displayed: String,
    pub mean: String,
    pub low: String,
    pub very_low: String,
    pub application: String,
}

/// Orbit renders every 16 ms, with a generated frame halfway between renders.
pub fn scripted_frames() -> impl Iterator<Item = simulation::Event> {
    (0u64..).map(|i| {
        let change = if i % 2 == 0 { Change::Displayed(1) } else { Change::Generated(1) };
        (Duration::from_millis(i * 8), change)
    })
}

pub struct Monitor<'a> {
    hub: &'a Hub,
    pub game: Target,
    enabled: bool,
    reader: Option<Client<'a>>,
    reading: Reading,
    fault: Rc<Cell<Option<Action>>>,
}

impl<'a> Monitor<'a> {
    pub fn new(hub: &'a Hub) -> Self {
        let fault = Rc::new(Cell::new(None));
        let source = fault.clone();
        let game = hub.supervise(258, OWNER, move || {
            match source.get() {
                Some(Action::Exhaust) => {
                    return Err(Fault::Transient("Collector offline. Retry to restart the script."));
                }
                Some(Action::Unavailable) => {
                    return Err(Fault::Permanent(
                        "Component missing. Toggle monitoring off and on to restore the simulation.",
                    ));
                }
                _ => {}
            }
            let pending = source.clone();
            Ok(scripted_frames().map(move |(time, change)| {
                (time, if pending.get().is_some() { Change::Lost } else { change })
            }))
        });
        Self { hub, game, enabled: false, reader: None, reading: Reading::default(), fault }
    }

    pub fn act(&mut self, action: Action) {
        match action {
            Action::Toggle => {
                self.fault.set(None);
                self.enabled = !self.enabled;
                self.reader = None;
                self.reading = Reading::default();
            }
            Action::Play if self.enabled => {
                if let Some(reader) = &mut self.reader {
                    let _ = reader.pause(false);
                } else {
                    self.reader = self.hub.subscribe(OWNER, self.game).ok();
                }
                self.read();
            }
            Action::Pause if self.reading.state == State::Active && self.fault.get().is_none() => {
                if let Some(reader) = &mut self.reader
                    && reader.pause(true).is_ok()
                {
                    self.reading.state = State::Paused;
                }
            }
            Action::Interrupt | Action::Exhaust | Action::Unavailable
                if self.reading.state == State::Active =>
            {
                self.fault.set(Some(action))
            }
            Action::Retry if matches!(self.reading.state, State::Failed(_)) => {
                self.fault.set(None);
                if let Some(reader) = &mut self.reader {
                    let _ = reader.retry();
                    self.read();
                }
            }
            _ => {}
        }
    }

    pub fn tick(&mut self) {
        self.hub.advance();
        if matches!(self.fault.get(), Some(Action::Interrupt)) {
            self.fault.set(None);
        }
        self.read();
    }

    fn read(&mut self) {
        if let Some(reader) = &mut self.reader {
            let next = reader.read().map(|b| b.reading).unwrap_or_default();
            if next.state != State::Paused {
                self.reading = next;
            }
        }
    }

    pub fn view(&self) -> Panel {
        let r = self.reading;
        let (state, reason) = match r.state {
            State::Disabled if self.enabled => ("Waiting", "Start the scripted game to begin."),
            State::Disabled => ("Disabled", "Turn on monitoring to run a scenario."),
            State::Gathering => ("Gathering", "Waiting for the first complete interval."),
            State::Active => ("Active", "Measuring displayed changes."),
            State::Paused => ("Paused", "Last measured values. Resume to collect fresh intervals."),
            State::Interrupted(_) => (
                "Interrupted",
                "Lost frame evidence or collector offline. Retrying automatically after 1, 5 and 30 seconds.",
            ),
            State::Unavailable(reason) => ("Unavailable", reason),
            State::Failed(reason) => ("Failed", reason),
        };
        let value = |n: Option<f64>, unit: &str, reason: Option<&str>| match n {
            Some(v) => format!("{v:.2} {unit}"),
            None => format!("n/a · {}", reason.unwrap_or("no measurement")),
        };
        Panel {
            enabled: self.enabled,
            state,
            retry: matches!(r.state, State::Failed(_)),
            reason,
            time: if r.fps.is_some() { format!("{:.2} s", r.time.as_secs_f64()) } else { String::new() },
            values: Measurements {
                displayed: value(r.fps, "FPS", r.fps_reason),
                mean: value(r.mean_ms, "ms", r.mean_reason),
                low: value(r.one_percent.fps, "FPS", r.one_percent.reason),
                very_low: value(r.point_one_percent.fps, "FPS", r.point_one_percent.reason),
                application: value(r.application.fps, "FPS", r.application.reason),
            },
        }
    }
}

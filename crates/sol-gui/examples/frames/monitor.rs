//! The development window and tray share one reader, independent of GPU polling.
#[path = "history.rs"]
mod history;
pub use history::Browse;
use history::{Chart, History};

use std::{cell::Cell, rc::Rc, time::Duration};
use std::{collections::BTreeMap, fs, path::PathBuf};

#[allow(dead_code)]
#[path = "../../../sol-service/examples/frame_sim/simulation.rs"]
pub mod simulation;

use simulation::{
    Change, Reading, State,
    feeds::{BATCH_LIMIT, Client, Fault, Hub, Identity, QUEUE_LIMIT, Target},
};

pub const OWNER: Option<Identity> = Some(Identity { user: 1, session: 1 });

#[derive(Clone, Copy, serde::Deserialize)]
pub enum Action {
    Browse(Browse),
    Toggle,
    Focus(Option<Instance>),
    SetRule(Instance, Rule),
    Lock(Instance),
    Release,
    Restart(Instance),
    Delay,
    Interrupt,
    Exhaust,
    Unavailable,
    Retry,
}

#[derive(Clone, serde::Serialize)]
pub struct Panel {
    pub preference_warning: Option<&'static str>,
    pub chart: Option<Chart>,
    pub windows: Vec<Window>,
    pub foreground: Option<Instance>,
    pub target: Option<String>,
    pub locked: bool,
    pub gaps: u32,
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

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Instance {
    pid: u32,
    run: u32,
}

#[derive(Clone, serde::Serialize)]
pub struct Window {
    pub id: Instance,
    pub label: String,
    pub rule: Rule,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub enum Rule {
    Default,
    Include,
    Exclude,
}

#[derive(Default)]
struct Preferences {
    rules: BTreeMap<String, Rule>,
    path: Option<PathBuf>,
    warning: Option<&'static str>,
}

impl Preferences {
    fn save(&self) -> std::io::Result<()> {
        let path = self.path.as_ref().ok_or_else(|| std::io::Error::other("No preferences path"))?;
        let dir = path.parent().ok_or_else(|| std::io::Error::other("Missing directory"))?;
        fs::create_dir_all(dir)?;
        let temp = tempfile::NamedTempFile::new_in(dir)?;
        fs::write(temp.path(), toml::to_string(&self.rules).map_err(std::io::Error::other)?)?;
        temp.persist(path)?;
        Ok(())
    }

    fn rule(&self, p: &Process) -> Rule {
        self.rules.get(p.name).copied().unwrap_or(Rule::Default)
    }

    fn eligible(&self, p: &Process) -> bool {
        match self.rule(p) {
            Rule::Include => true,
            Rule::Exclude => false,
            Rule::Default => matches!(p.kind, Kind::Game | Kind::Burst),
        }
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Game,
    Utility,
    Uncertain,
    Burst,
}

struct Process {
    id: Instance,
    name: &'static str,
    kind: Kind,
    target: Target,
    fault: Rc<Cell<Option<Action>>>,
}

impl Process {
    fn launch(hub: &Hub, pid: u32, name: &'static str, kind: Kind, run: u32) -> Self {
        let fault = Rc::new(Cell::new(None));
        let source = fault.clone();
        let game = hub.supervise(pid, OWNER, move || {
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
            Ok(scripted_frames()
                .enumerate()
                .map(move |(i, event)| {
                    if name == "Sprint.exe" {
                        (Duration::from_millis(i as u64), Change::Displayed(1))
                    } else {
                        event
                    }
                })
                .filter(move |(at, _)| name != "Puzzle.exe" || !(961..1080).contains(&at.as_millis()))
                .map(move |(time, change)| {
                    (time, if pending.get().is_some() { Change::Lost } else { change })
                }))
        });
        Self { id: Instance { pid, run }, name, kind, target: game, fault }
    }

    fn label(&self) -> String {
        format!("{} · PID {} · run {}", self.name, self.id.pid, self.id.run)
    }
}

pub struct Monitor<'a> {
    hub: &'a Hub,
    processes: Vec<Process>,
    delay: u8,
    history: History,
    preferences: Preferences,
    foreground: Option<usize>,
    selected: Option<usize>,
    locked: bool,
    gaps: u32,
    evidence: u8,
    enabled: bool,
    reader: Option<Client<'a>>,
    reading: Reading,
}

impl<'a> Monitor<'a> {
    pub fn new(hub: &'a Hub) -> Self {
        let processes = [
            (258, "Orbit.exe", Kind::Game),
            (259, "Orbit.exe", Kind::Game),
            (310, "Launcher.exe", Kind::Utility),
            (311, "Desktop.exe", Kind::Utility),
            (312, "Puzzle.exe", Kind::Uncertain),
            (313, "Splash.exe", Kind::Burst),
            (314, "Sprint.exe", Kind::Uncertain),
        ]
        .into_iter()
        .map(|(pid, name, kind)| Process::launch(hub, pid, name, kind, 1))
        .collect();
        Self {
            hub,
            delay: 0,
            history: History::default(),
            preferences: Preferences::default(),
            locked: false,
            gaps: 0,
            processes,
            foreground: None,
            selected: None,
            evidence: 0,
            enabled: false,
            reader: None,
            reading: Reading::default(),
        }
    }

    pub fn with_preferences(mut self, path: PathBuf) -> Self {
        match fs::read_to_string(&path).and_then(|text| toml::from_str(&text).map_err(std::io::Error::other))
        {
            Ok(rules) => self.preferences.rules = rules,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => {
                self.preferences.warning =
                    Some("Cannot load preferences. Changes apply to this session only.");
                return self;
            }
        }
        self.preferences.path = Some(path);
        self
    }

    fn set_rule(&mut self, id: Instance, rule: Rule) {
        let Some(p) = self.processes.iter().find(|p| p.id == id) else {
            return;
        };
        if rule == Rule::Default {
            self.preferences.rules.remove(p.name);
        } else {
            self.preferences.rules.insert(p.name.into(), rule);
        }
        self.preferences.warning = self
            .preferences
            .save()
            .err()
            .map(|_| "Cannot save preferences. Changes apply to this session only.");
        if !self.locked && self.selected.is_some_and(|i| !self.preferences.eligible(&self.processes[i])) {
            self.clear();
        }
    }

    #[cfg(test)]
    pub fn target(&self) -> Option<Target> {
        self.selected.map(|i| self.processes[i].target)
    }

    fn clear(&mut self) {
        if let Some(i) = self.selected.take() {
            self.history.gap(self.processes[i].id, "Selection ended");
            self.processes[i].fault.set(None);
        }
        self.locked = false;
        self.gaps = 0;
        self.evidence = 0;
        self.delay = 0;
        self.reader = None;
        self.reading = Reading::default();
    }

    fn select(&mut self, index: usize) {
        if self.selected != Some(index) {
            self.clear();
            let Ok(reader) = self.hub.subscribe(OWNER, self.processes[index].target) else {
                return;
            };
            self.selected = Some(index);
            self.reader = Some(reader);
        } else if let Some(reader) = &mut self.reader {
            let _ = reader.pause(false);
        }
        self.read();
    }

    fn pause(&mut self) {
        if self.reading.state != State::Paused
            && let Some(reader) = &mut self.reader
            && reader.pause(true).is_ok()
        {
            if let Some(i) = self.selected {
                self.history.gap(self.processes[i].id, "Paused");
            }
            self.delay = 0;
            self.gaps += 1;
            self.reading.state = State::Paused;
        }
    }

    pub fn act(&mut self, action: Action) {
        match action {
            Action::Browse(action) if self.enabled => self.history.browse(action),
            Action::Toggle => {
                self.history = History::default();
                self.enabled = !self.enabled;
                self.clear();
                self.foreground = None;
            }
            Action::SetRule(id, rule) if self.enabled => self.set_rule(id, rule),
            Action::Lock(id) if self.enabled => {
                if let Some(i) = self.processes.iter().position(|p| p.id == id) {
                    self.select(i);
                    self.locked = self.selected.is_some();
                }
            }
            Action::Release if self.locked => self.clear(),
            Action::Restart(id) if self.enabled => {
                if let Some(i) = self.processes.iter().position(|p| p.id == id) {
                    if self.selected == Some(i) {
                        self.clear();
                    }
                    if self.foreground == Some(i) {
                        self.evidence = 0;
                    }
                    let p = &self.processes[i];
                    self.history.complete(id);
                    self.hub.exit(p.target);
                    self.processes[i] = Process::launch(self.hub, id.pid, p.name, p.kind, id.run + 1);
                }
            }
            Action::Focus(id) if self.enabled => {
                self.foreground = self.processes.iter().position(|p| Some(p.id) == id);
                self.evidence = 0;
                if !self.locked && self.selected != self.foreground {
                    self.pause();
                }
            }
            Action::Delay if self.reading.state == State::Active => {
                self.delay = 17;
                self.reading = Reading { state: State::Gathering, ..Reading::default() };
            }
            Action::Interrupt | Action::Exhaust | Action::Unavailable
                if self.reading.state == State::Active =>
            {
                if let Some(i) = self.selected {
                    self.processes[i].fault.set(Some(action));
                }
            }
            Action::Retry if matches!(self.reading.state, State::Failed(_)) => {
                if let Some(i) = self.selected {
                    self.processes[i].fault.set(None);
                }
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
        if self.enabled {
            self.history.advance();
        }
        if let Some(i) = self.selected {
            let fault = &self.processes[i].fault;
            if matches!(fault.get(), Some(Action::Interrupt)) {
                fault.set(None);
            }
            if self.delay > 0 {
                self.delay -= 1;
            } else {
                self.read();
            }
        }
        if self.locked {
            return;
        }
        if self.foreground != self.selected {
            self.pause();
        }
        if let Some(i) = self.foreground {
            // The foreground script supplies observations even before capture starts.
            // Splash presents in isolated bursts separated by idle samples.
            let p = &self.processes[i];
            let active =
                self.preferences.eligible(p) && (!matches!(p.kind, Kind::Burst) || self.evidence == 0);
            self.evidence = if active { self.evidence.saturating_add(1) } else { 0 };
            if self.evidence >= 2 && (self.selected != Some(i) || self.reading.state == State::Paused) {
                self.select(i);
            }
        }
    }

    fn read(&mut self) {
        if let Some(reader) = &mut self.reader {
            self.delay = 0;
            // Bound the work even when every batch is full.
            for _ in 0..QUEUE_LIMIT.div_ceil(BATCH_LIMIT) {
                let Ok(batch) = reader.read() else {
                    self.clear();
                    return;
                };
                if let Some(i) = self.selected {
                    let id = self.processes[i].id;
                    if batch.interrupted {
                        self.history.gap(id, "Capture interrupted");
                    }
                    if batch.missed != 0 {
                        self.history.gap(id, "Reader loss");
                    }
                    self.history.record(&self.processes[i], batch.reading.time.as_nanos(), &batch.intervals);
                }
                if batch.reading.state != State::Paused || self.reading.state != State::Paused {
                    self.reading = batch.reading;
                }
                if batch.intervals.len() < BATCH_LIMIT {
                    break;
                }
            }
        }
    }

    pub fn view(&self) -> Panel {
        let r = self.reading;
        let (state, reason) = match r.state {
            State::Disabled if self.enabled => {
                ("Waiting", "Waiting for two active samples from an eligible foreground game.")
            }
            State::Disabled => ("Disabled", "Turn on monitoring to run a scenario."),
            State::Gathering if self.delay > 0 => {
                ("Delayed", "Reader paused for the queue overflow simulation.")
            }
            State::Gathering => ("Gathering", "Waiting for the first complete interval."),
            State::Active => ("Active", "Measuring displayed changes."),
            State::Paused => ("Paused", "Last measured values. Refocus the game for fresh intervals."),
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
            chart: self.history.chart(),
            preference_warning: self.preferences.warning,
            windows: self
                .processes
                .iter()
                .map(|p| Window { id: p.id, label: p.label(), rule: self.preferences.rule(p) })
                .collect(),
            foreground: self.foreground.map(|i| self.processes[i].id),
            target: self.selected.map(|i| self.processes[i].label()),
            locked: self.locked,
            gaps: self.gaps,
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

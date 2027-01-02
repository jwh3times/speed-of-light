//! [`GuiCore`]: the connection, the poll and the latest snapshot, and the tuning panel's drafts.

use crate::apps::{
    AppRule, AppRuleView, AppRules, AppsView, Before, RULES_FILE, RulesFile, Switch, Switcher, app_name,
    same_app,
};
use crate::connection::{Connector, Unreachable};
use crate::fans::{self, FanMemory, FanModeChoice, FanTuningField};
use crate::history::{History, HistoryView};
use crate::manager::{Action, Elevation, ElevationDone, ManagerView, NoticeView, over_caps};
use crate::platform::Platform;
use crate::results::{ApplyResult, DeviceOutcome, What};
use crate::store::ProfileStore;
use crate::tuning::{
    AfterAnswer, Answer, Draft, PowerUnit, Question, Tuning, TuningView, convert_power, label, list,
    matching, offset_range, power_range,
};
use crate::view::{Snapshot, View};
use sol_core::device::{ClockDomain, DeviceId};
use sol_core::profile::{DeviceMatch, FanSetting, PowerSetting, Profile, SCHEMA_VERSION};
use sol_core::tuner::ApplyReport;
use sol_ipc::framing::Client;
use sol_ipc::{
    DeviceStatus, PROTOCOL_VERSION, PolicyCaps, Request, Response, StartupProfileStatus, StatusPolicy,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Instant, SystemTime};

/// The GUI's state between polls: the connection, when there is one, the latest snapshot, the
/// tuning panel's drafts and the profile manager's actions. Each [`poll`](Self::poll) asks the
/// service for its `Status`; nothing is streamed. The drafts live here, not in the window, so
/// closing the window keeps them.
pub struct GuiCore<C: Connector> {
    connector: C,
    connection: Option<Connection<C::Stream>>,
    /// The latest `Status`, while the service answers.
    snapshot: Option<Snapshot>,
    /// A disconnect or malformed status cannot confirm a rejected config was fixed.
    last_rejection: Option<sol_ipc::RejectCause>,
    /// Why the last poll couldn't reach the service, when it couldn't.
    last_unreachable: Option<Unreachable>,
    /// The last hour of every poll, for the history graphs (MON-6).
    history: History,
    profiles: ProfileStore,
    tuning: Tuning,
    platform: Arc<dyn Platform>,
    /// An elevated command waiting for the shell to take it.
    queued: Option<Elevation>,
    /// The shell took one and hasn't handed back what came of it.
    elevating: bool,
    notice: Option<NoticeView>,
    /// Development only: *Install the service* installs one on this many simulated GPUs.
    install_simulation: Option<u32>,
    autostart: Result<bool, String>,
    /// The app rules (#19), beside the profile folder.
    rules: RulesFile,
    switcher: Switcher,
    /// A manual override stands for the lifetime of the connection that observed it.
    connections: u64,
}

impl<C: Connector + std::fmt::Debug> std::fmt::Debug for GuiCore<C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GuiCore")
            .field("connector", &self.connector)
            .field("connected", &self.connection.is_some())
            .field("snapshot", &self.snapshot)
            .field("last_unreachable", &self.last_unreachable)
            .field("history_slots", &self.history.len())
            .field("profiles", &self.profiles)
            .field("tuning", &self.tuning)
            .field("queued", &self.queued)
            .field("elevating", &self.elevating)
            .field("notice", &self.notice)
            .field("install_simulation", &self.install_simulation)
            .field("autostart", &self.autostart)
            .field("switcher", &self.switcher)
            .field("connections", &self.connections)
            // The per-OS module holds nothing worth showing.
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
struct Connection<S> {
    client: Client<S>,
    service_version: String,
    // A new connection must supply its own policy before it receives tuning requests.
    policy: Option<StatusPolicy>,
}

impl<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin> Connection<S> {
    async fn call(&mut self, request: &Request) -> std::io::Result<Response> {
        if request.tunes()
            && let Err(reason) = StatusPolicy::tuning_caps(self.policy.as_ref())
        {
            return Ok(Response::Error { message: reason.into() });
        }
        let response = self.client.call(request).await?;
        if matches!(request, Request::Status) {
            self.policy = match &response {
                Response::Status { policy, .. } => policy.clone(),
                _ => None,
            };
        }
        Ok(response)
    }
}

impl<C: Connector> GuiCore<C> {
    /// A core that reaches the service through `connector`, keeps the user's profiles in
    /// `profiles` (the per-OS module's [`profile_folder`](Platform::profile_folder)) and asks
    /// `platform` for what differs by OS. The folder is made on the first save.
    pub fn new(connector: C, profiles: PathBuf, platform: Arc<dyn Platform>) -> Self {
        let rules = profiles.parent().map_or_else(|| profiles.join(RULES_FILE), |p| p.join(RULES_FILE));
        GuiCore {
            rules: RulesFile::new(rules),
            switcher: Switcher::default(),
            connections: 0,
            connector,
            connection: None,
            snapshot: None,
            last_rejection: None,
            last_unreachable: None,
            history: History::default(),
            profiles: ProfileStore::new(profiles),
            tuning: Tuning::default(),
            autostart: platform.autostart(),
            platform,
            queued: None,
            elevating: false,
            notice: None,
            install_simulation: None,
        }
    }

    /// Ask the service for its status, connecting first if needed, and return what to show.
    pub async fn poll(&mut self) -> View {
        let (mut view, why) = match self.read_status().await {
            Ok(Response::Status {
                devices, guard, backends, startup_profile, next_startup_profile, ..
            }) => {
                let snapshot = Snapshot { devices, guard, backends, startup_profile, next_startup_profile };
                // A request that succeeded left its connection open.
                let view = match &self.connection {
                    Some(c) => (View::connected(&c.service_version, &snapshot, c.policy.as_ref()), None),
                    None => {
                        let why = Unreachable::Other { detail: "the connection closed".into() };
                        (View::unreachable(&why), Some(why))
                    }
                };
                self.snapshot = Some(snapshot);
                view
            }
            Ok(other) => {
                let why = Unreachable::Other { detail: unexpected(&other) };
                (View::unreachable(&why), Some(why))
            }
            Err(why) => (View::unreachable(&why), Some(why)),
        };
        self.last_unreachable = why;
        if !view.controls_enabled {
            self.snapshot = None;
        }
        // Every poll, window open or not: an unreachable one is a gap for every GPU.
        let devices = self.snapshot.as_ref().map_or(&[][..], |s| s.devices.as_slice());
        self.history.record(Instant::now(), SystemTime::now(), devices);
        // The startup line names which of the user's profiles it is (story 63).
        if let Some(s) = view.startup_profile.as_mut()
            && let Some(name) = s.name.clone()
            && let Some(f) = self.profiles.list().into_iter().find(|f| f.name.as_ref() == Some(&name))
        {
            s.name_file(f.file);
        }
        self.keep_selection();
        // The policy warning already explains the pause. Don't announce it twice
        // or suggest that clearing the guard alone will resume switching.
        view.show_warning(self.last_rejection, self.connection.as_ref().is_some_and(|c| c.policy.is_some()));
        view.switching = self.switcher.line();
        if let Some(line) = &view.switching
            && view.controls_enabled
            && view.policy_warning.is_none()
        {
            if view.guard.is_none() {
                view.status_line = line.clone();
            } else {
                // The guard's own words stay first: they say what to do.
                view.status_line += " Automatic switching is paused until it is cleared.";
            }
            view.tooltip = crate::view::with_second_line(&view.tooltip, line);
        }
        view
    }

    /// The history graphs for the GPU the picker selects: its last hour, recorded by every poll
    /// since the GUI started. `None` before any poll has seen it.
    pub fn history(&self) -> Option<HistoryView> {
        self.history.view(self.tuning.selected.as_ref()?)
    }

    /// Clear a tripped crash guard (`GuardClear`). `Ok` holds the service's confirmation, `Err`
    /// why it didn't happen. The next [`poll`](Self::poll) shows the result.
    pub async fn clear_guard(&mut self) -> Result<String, String> {
        match self.write_once(&Request::GuardClear).await {
            Ok(Response::Ok { message }) => Ok(message),
            Ok(Response::Error { message }) => Err(message),
            Ok(other) => Err(unexpected(&other)),
            Err(why) => Err(why),
        }
    }

    /// What the tuning panel shows now. It reads no file but the profile folder's listing, and
    /// asks the service nothing.
    pub fn tuning(&self) -> TuningView {
        let files = self.profiles.list();
        let startup = self.snapshot.as_ref().map(|s| (&s.startup_profile, s.next_startup_profile.as_ref()));
        let mut manager = ManagerView::build(files.clone(), startup, &self.autostart);
        manager.apps = self.apps_view(&files);
        TuningView::build(
            &self.tuning,
            self.devices(),
            self.policy().ok(),
            files,
            manager,
            self.notice.clone(),
        )
    }

    /// Unsaved drafts' names. Quitting with any asks first.
    pub fn unsaved(&self) -> Vec<String> {
        self.tuning.unsaved()
    }

    /// Scope the panel to one GPU: its bounds, and the target of a new profile.
    pub fn select_device(&mut self, id: &str) -> Result<(), String> {
        let d = self.device(id).ok_or_else(|| format!("The service doesn't manage a GPU {id}."))?;
        self.tuning.selected = Some(d.info.id.clone());
        Ok(())
    }

    /// Start a new profile named `name`, targeting the selected GPU by its ID (PRO-2). It sets
    /// nothing until a control is moved.
    pub fn new_draft(&mut self, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Give the profile a name.".into());
        }
        if self.tuning.draft_named(name, None) {
            return Err(format!("A profile named \"{name}\" is already open."));
        }
        if self.profiles.name_taken(name, None) {
            return Err(format!("A profile named \"{name}\" already exists: open it to change it."));
        }
        let selected = self
            .tuning
            .selected
            .clone()
            .ok_or("Pick a GPU first: a new profile targets the GPU you have selected.")?;
        let profile = Profile {
            schema: SCHEMA_VERSION,
            name: name.into(),
            target: DeviceMatch { id: Some(selected), name_contains: None },
            power: None,
            clocks: Default::default(),
            fan: None,
        };
        self.push(Draft {
            profile,
            file: None,
            saved: None,
            unit: PowerUnit::Percent,
            fan_memory: FanMemory::default(),
        });
        Ok(())
    }

    /// Edit the profile in `file`, a file the panel's `profiles` lists. A draft already open for it
    /// becomes the one being edited, unsaved changes and all.
    pub fn open_profile(&mut self, file: &str) -> Result<(), String> {
        if let Some(i) = self.tuning.drafts.iter().position(|d| d.file.as_deref() == Some(file)) {
            self.tuning.current = Some(i);
            return Ok(());
        }
        let loaded = self.profiles.load(file)?;
        self.push(Draft {
            profile: loaded.profile.clone(),
            file: Some(file.into()),
            saved: Some(loaded.profile),
            unit: PowerUnit::Percent,
            fan_memory: FanMemory::default(),
        });
        Ok(())
    }

    /// Switch to another open draft.
    pub fn select_draft(&mut self, index: usize) -> Result<(), String> {
        if index >= self.tuning.drafts.len() {
            return Err("That draft isn't open any more.".into());
        }
        self.tuning.current = Some(index);
        Ok(())
    }

    /// Close the draft being edited, discarding its unsaved changes. Its file stays as it is.
    pub fn close_draft(&mut self) -> Result<(), String> {
        let index = self.tuning.current.ok_or("No draft is open.")?;
        let draft = self.current()?;
        if draft.unsaved() {
            let name = draft.profile.name.clone();
            self.tuning.ask(Question::Close { index, name });
            return Ok(());
        }
        self.remove_draft(index);
        Ok(())
    }

    fn remove_draft(&mut self, index: usize) {
        self.tuning.drafts.remove(index);
        self.tuning.current =
            if self.tuning.drafts.is_empty() { None } else { Some(index.saturating_sub(1)) };
    }

    /// Set the power limit in the draft's unit, or `None` to leave it as it is. The value stops at
    /// the bounds every GPU the draft applies to allows (TUN-1, TUN-4).
    pub fn set_power(&mut self, value: Option<f32>) -> Result<(), String> {
        let unit = self.current()?.unit();
        let power = match value {
            None => None,
            Some(v) => {
                let b = power_range(self.matched().as_deref(), unit, self.policy().ok())
                    .map_err(|_| "The power limit can't be changed here.".to_string())?;
                let v = v.clamp(b.min as f32, b.max as f32);
                Some(match unit {
                    PowerUnit::Percent => PowerSetting::Percent(v),
                    PowerUnit::Watts => PowerSetting::Watts(v),
                })
            }
        };
        self.current_mut()?.profile.power = power;
        Ok(())
    }

    /// Set the power limit as a percentage of stock or in watts. A value already set is converted
    /// at the stock limit of the first GPU the draft applies to.
    pub fn set_power_unit(&mut self, unit: PowerUnit) -> Result<(), String> {
        let draft = self.current()?;
        let set = match draft.profile.power {
            Some(PowerSetting::Percent(v)) if unit == PowerUnit::Watts => Some(v),
            Some(PowerSetting::Watts(v)) if unit == PowerUnit::Percent => Some(v),
            _ => None,
        };
        let converted = match set {
            None => None,
            Some(v) => Some(
                convert_power(v, unit, &self.matched().unwrap_or_default())
                    .ok_or("Can't convert the power limit without a GPU's stock limit.")?,
            ),
        };
        let draft = self.current_mut()?;
        draft.unit = unit;
        if converted.is_some() {
            // The unit is read from the setting while there is one, so the old one goes first.
            draft.profile.power = None;
            self.set_power(converted)?;
        }
        Ok(())
    }

    /// Set a clock offset in MHz, or `None` to leave it as it is (TUN-2). It stops at the bounds
    /// every GPU the draft applies to allows.
    pub fn set_offset(&mut self, domain: ClockDomain, mhz: Option<i32>) -> Result<(), String> {
        self.current()?;
        let offset = match mhz {
            None => None,
            Some(v) => {
                let b = offset_range(self.matched().as_deref(), domain, self.policy().ok())
                    .map_err(|_| format!("The {domain} offset can't be changed here."))?;
                Some(v.clamp(b.min, b.max))
            }
        };
        let clocks = &mut self.current_mut()?.profile.clocks;
        match domain {
            ClockDomain::Core => clocks.core_offset_mhz = offset,
            ClockDomain::Memory => clocks.memory_offset_mhz = offset,
        }
        Ok(())
    }

    /// Choose who drives the fans when the draft applies (FAN-1): firmware control, a fixed duty or
    /// a curve, or `Unset` to leave them as they are. Switching back to a mode finds its settings
    /// as they were; a curve starts from the documented example, a fixed duty at 50 %.
    pub fn set_fan_mode(&mut self, mode: FanModeChoice) -> Result<(), String> {
        fans::set_mode(self.current_mut()?, mode)
    }

    /// Set the fixed duty. A duty the service would refuse is refused with its words, and the
    /// draft keeps the one it had.
    pub fn set_fan_duty(&mut self, duty: f32) -> Result<(), String> {
        fans::set_duty(self.current_mut()?, duty)
    }

    /// Move the curve's point `index` (from 0) to `temp` °C and `duty` %. A curve the service would
    /// refuse is refused with its words, and the draft keeps the curve it had: every edit below
    /// works the same way.
    pub fn set_curve_point(&mut self, index: usize, temp: f32, duty: f32) -> Result<(), String> {
        fans::set_point(self.current_mut()?, index, temp, duty)
    }

    /// Add a point at `temp` °C and `duty` %, where the mouse put it.
    pub fn add_curve_point(&mut self, temp: f32, duty: f32) -> Result<(), String> {
        fans::add_point(self.current_mut()?, temp, duty)
    }

    /// Add a point on the curve halfway from point `index` to the next one (to the one before, for
    /// the last), as the keyboard does.
    pub fn add_curve_point_after(&mut self, index: usize) -> Result<(), String> {
        fans::add_point_after(self.current_mut()?, index)
    }

    pub fn remove_curve_point(&mut self, index: usize) -> Result<(), String> {
        fans::remove_point(self.current_mut()?, index)
    }

    /// Set one of the curve's tuning fields (FAN-2, FAN-3): the Advanced section. `None` leaves the
    /// ramp-up rate unlimited; every other field needs a value.
    pub fn set_fan_tuning(&mut self, field: FanTuningField, value: Option<f32>) -> Result<(), String> {
        fans::set_tuning(self.current_mut()?, field, value)
    }

    /// Write the draft to its file as canonical TOML. Before the first overwrite of a file whose
    /// text the GUI wouldn't have written, it asks: overwrite, or save a copy.
    pub fn save(&mut self) -> Result<(), String> {
        let draft = self.current()?;
        draft.profile.validate().map_err(|e| e.to_string())?;
        let file = match &draft.file {
            Some(f) => f.clone(),
            None => {
                let f = ProfileStore::file_for(&draft.profile.name);
                if self.profiles.exists(&f) {
                    return Err(format!(
                        "There is already a file {f} in the profile folder: open it to change it, or give this profile another name."
                    ));
                }
                f
            }
        };
        if self.profiles.hand_edited(&file) {
            self.tuning.ask(Question::OverwriteHandEdited { file });
            return Ok(());
        }
        self.write(&file)
    }

    /// Apply the draft: `ApplyProfile` under its name. One that applies to several GPUs asks
    /// first. The result, item by item, is in the panel's `result`.
    pub async fn apply(&mut self) -> Result<(), String> {
        let profile = self.current()?.profile.clone();
        profile.validate().map_err(|e| e.to_string())?;
        self.ask_or_apply(profile).await
    }

    /// Apply the profile in `file` as it is saved, whatever a draft of it holds: the profile
    /// manager's *Apply*. One that applies to several GPUs asks first.
    pub async fn apply_profile(&mut self, file: &str) -> Result<(), String> {
        let profile = self.profiles.load(file)?.profile;
        self.ask_or_apply(profile).await
    }

    /// The tray's *Apply profile*: apply the profile in `file`, and say whether the window should
    /// open. It does unless the apply took effect in full: on a partial result, on why it didn't
    /// happen, and on the question a profile for several GPUs asks.
    pub async fn apply_from_tray(&mut self, file: &str) -> bool {
        let asking = self.tuning.question.is_some();
        match self.apply_profile(file).await {
            // A question asked now, or the result.
            Ok(()) => (!asking && self.tuning.question.is_some()) || self.result_all_applied() != Some(true),
            Err(why) => {
                self.notice = Some(NoticeView::failed(format!("{file}: {why}")));
                true
            }
        }
    }

    /// A tray apply must not replace the result behind a pending one-time opt-in.
    async fn ask_or_apply(&mut self, profile: Profile) -> Result<(), String> {
        let devices = matching(&profile, self.devices().ok_or_else(|| self.unreachable())?);
        self.policy()?;
        if self.tuning.question.is_some() {
            return Err("Answer the question the window is asking first.".into());
        }
        if devices.len() > 1 {
            let devices = devices.iter().map(|d| label(&d.info)).collect();
            self.tuning.ask(Question::ApplyToSeveral { devices, profile });
            return Ok(());
        }
        self.send_apply(profile).await
    }

    // The profile manager.

    /// Make a new profile file named `name`, targeting the selected GPU (PRO-2), and open it in
    /// the tuning panel.
    pub fn create_profile(&mut self, name: &str) -> Result<(), String> {
        self.new_draft(name)?;
        if let Err(why) = self.save() {
            if let Some(i) = self.tuning.current {
                self.remove_draft(i);
            }
            return Err(why);
        }
        Ok(())
    }

    /// Rename the profile in `file` to `name`, and move it to the file a profile of that name is
    /// saved in. A draft open for it follows it, its unsaved changes kept. It asks first when the
    /// file holds text the GUI wouldn't write, which the rewrite loses.
    pub fn rename_profile(&mut self, file: &str, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Give the profile a name.".into());
        }
        let loaded = self.profiles.load(file)?;
        if loaded.profile.name == name && ProfileStore::file_for(name) == file {
            return Ok(());
        }
        if self.tuning.draft_named(name, Some(file)) || self.profiles.name_taken(name, Some(file)) {
            return Err(format!("A profile named \"{name}\" already exists: choose another name."));
        }
        if !loaded.canonical {
            self.tuning.ask(Question::RenameHandEdited { file: file.into(), name: name.into() });
            return Ok(());
        }
        self.rename_now(file, name)
    }

    fn rename_now(&mut self, file: &str, name: &str) -> Result<(), String> {
        let mut profile = self.profiles.load(file)?.profile;
        let old = std::mem::replace(&mut profile.name, name.into());
        let to = ProfileStore::file_for(name);
        if to != file {
            self.profiles.rename(file, &to)?;
        }
        self.profiles.write(&to, &profile)?;
        for d in self.tuning.drafts_of(file) {
            d.file = Some(to.clone());
            d.profile.name = name.into();
            d.saved = Some(profile.clone());
        }
        self.rules_follow_rename(&old, name)
    }

    /// The app rules naming `old` name `new` from now on, and so does a switch that returns to it.
    fn rules_follow_rename(&mut self, old: &str, new: &str) -> Result<(), String> {
        if let Some(s) = &mut self.switcher.switch
            && s.before == Before::Profile(old.into())
        {
            s.before = Before::Profile(new.into());
        }
        if !self.rules.load().is_ok_and(|r| r.rules.iter().any(|x| x.profile == old)) {
            return Ok(());
        }
        self.edit_rules(|r| {
            for x in r.rules.iter_mut().filter(|x| x.profile == old) {
                x.profile = new.into();
            }
            Ok(())
        })
        .map_err(|why| format!("The profile was renamed, but its app rules weren't: {why}"))
    }

    /// The applications whose app rules name the profile in `file`.
    fn rules_for_file(&self, file: &str) -> Vec<String> {
        let (Ok(loaded), Ok(rules)) = (self.profiles.load(file), self.rules.load()) else {
            return Vec::new();
        };
        rules.rules.into_iter().filter(|r| r.profile == loaded.profile.name).map(|r| r.app).collect()
    }

    /// Write `file`'s profile, named `name`, to that name's file, and leave `file` as it is: the
    /// way to rename a hand-edited file and keep its text.
    fn copy_as(&mut self, file: &str, name: &str) -> Result<String, String> {
        let mut profile = self.profiles.load(file)?.profile;
        let to = ProfileStore::file_for(name);
        if self.profiles.exists(&to) {
            return Err(format!("There is already a file {to} in the profile folder."));
        }
        profile.name = name.into();
        self.profiles.write(&to, &profile)?;
        Ok(to)
    }

    /// Write a copy of the profile in `file` under a new name, `<name> (copy)`, leaving the
    /// original as it is. Returns the copy's file.
    pub fn duplicate_profile(&mut self, file: &str) -> Result<String, String> {
        let base = self.profiles.load(file)?.profile.name;
        let name = (1..1000)
            .map(|n| if n == 1 { format!("{base} (copy)") } else { format!("{base} (copy {n})") })
            .find(|n| !self.tuning.draft_named(n, None) && !self.profiles.name_taken(n, None))
            .ok_or_else(|| format!("{file} has too many copies already."))?;
        self.copy_as(file, &name)
    }

    /// Ask, then delete `file` from the profile folder. A draft open for it stays open, unsaved.
    pub fn delete_profile(&mut self, file: &str) -> Result<(), String> {
        if !self.profiles.exists(file) {
            return Err(format!("{file} isn't in the profile folder any more."));
        }
        let rules = self.rules_for_file(file);
        self.tuning.ask(Question::Delete { file: file.into(), rules });
        Ok(())
    }

    fn delete_now(&mut self, file: &str) -> Result<(), String> {
        let rules = self.rules_for_file(file);
        let name = self.profiles.load(file).map(|l| l.profile.name);
        self.profiles.remove(file)?;
        for d in self.tuning.drafts_of(file) {
            d.file = None;
            d.saved = None;
        }
        match name {
            Ok(name) if !rules.is_empty() => self
                .edit_rules(|r| {
                    r.rules.retain(|x| x.profile != name);
                    Ok(())
                })
                .map_err(|why| format!("The profile was deleted, but its app rules weren't removed: {why}")),
            _ => Ok(()),
        }
    }

    /// *Use at startup* (PRO-3): make the profile in `file` the one the service applies at every
    /// start, through the installed service's `set-startup-profile` and one administrator prompt.
    /// It warns first when the service would refuse some of it for the policy caps. It takes
    /// effect at the next service start.
    pub fn use_at_startup(&mut self, file: &str) -> Result<(), String> {
        self.no_elevation_open()?;
        let profile = self.profiles.load(file)?.profile;
        if self.not_installed() {
            return Err("Install the service first: it has no startup profile to set until then.".into());
        }
        let devices =
            self.devices().ok_or("The service can't be reached, so its policy caps aren't known.")?;
        let policy = self.connection.as_ref().and_then(|c| c.policy.as_ref()).ok_or(StatusPolicy::INVALID)?;
        let warning = match policy.policy_caps {
            Some(caps) => {
                let problems = over_caps(&profile, &matching(&profile, devices), &caps);
                if problems.is_empty() {
                    return self.queue_startup(file, profile.name);
                }
                format!(
                    "\"{}\" sets values past the policy caps in your service config. At each start, the service will refuse {}, and apply the rest.",
                    profile.name,
                    list(&problems)
                )
            }
            None => "The service cannot apply a startup profile while its config is rejected.".into(),
        };
        self.tuning.ask(Question::StartupWarning { file: file.into(), name: profile.name, warning });
        Ok(())
    }

    fn queue_startup(&mut self, file: &str, name: String) -> Result<(), String> {
        let path = self.profiles.path(file)?;
        let args = vec!["set-startup-profile".into(), path.to_string_lossy().into_owned()];
        self.queue(Action::UseAtStartup { name }, self.platform.installed_service(), args);
        Ok(())
    }

    /// *Clear startup profile*: from its next start, the service applies none and the GPUs start
    /// at stock. One administrator prompt.
    pub fn clear_startup_profile(&mut self) -> Result<(), String> {
        self.no_elevation_open()?;
        if self.not_installed() {
            return Err("The service isn't installed, so it has no startup profile to clear.".into());
        }
        let args = vec!["set-startup-profile".into(), "--clear".into()];
        self.queue(Action::ClearStartup, self.platform.installed_service(), args);
        Ok(())
    }

    /// *Install the service*: run `install` of the service binary shipped beside the GUI, through
    /// one administrator prompt. Only while the service isn't installed.
    pub fn install_service(&mut self) -> Result<(), String> {
        self.no_elevation_open()?;
        if !self.not_installed() {
            return Err("The service is installed already.".into());
        }
        let program = self.platform.bundled_service()?;
        let mut args = vec!["install".to_string()];
        if let Some(n) = self.install_simulation {
            args.extend(["--simulate".to_string(), n.to_string()]);
        }
        self.queue(Action::Install, program, args);
        Ok(())
    }

    /// Development only: *Install the service* installs one on `gpus` simulated GPUs, so the
    /// action can be tried without touching a real GPU.
    pub fn set_install_simulation(&mut self, gpus: Option<u32>) {
        self.install_simulation = gpus;
    }

    /// The elevated command queued for the shell to run, if any. While the shell runs it, no
    /// other can be queued.
    pub fn take_elevation(&mut self) -> Option<Elevation> {
        let e = self.queued.take()?;
        self.elevating = true;
        Some(e)
    }

    /// What came of the elevated command [`take_elevation`](Self::take_elevation) gave out.
    pub fn elevation_done(&mut self, done: ElevationDone) {
        self.elevating = false;
        self.notice = Some(done.notice());
    }

    /// Put the notice away. One waiting on an administrator prompt stays.
    pub fn dismiss_notice(&mut self) {
        if self.notice.as_ref().is_some_and(|n| n.dismissable) {
            self.notice = None;
        }
    }

    /// The last poll found the service isn't installed.
    fn not_installed(&self) -> bool {
        self.last_unreachable == Some(Unreachable::NotInstalled)
    }

    /// Turn starting at login on or off (off unless the user turns it on).
    pub fn set_autostart(&mut self, on: bool) -> Result<(), String> {
        let set = self.platform.set_autostart(on);
        self.autostart = self.platform.autostart();
        set
    }

    // App rules (#19, ADR 0007).

    /// Compare the applications running now with the app rules, and switch: to the profile of the
    /// most recent matched launch, or back to what was in effect before once none is left. The
    /// shell calls it every [`APPS_INTERVAL`](crate::APPS_INTERVAL). Each switch is the same
    /// `ApplyProfile` a click sends, never with `allow_unverified`, so the service's policy caps,
    /// compatibility matrix and crash guard check it like any other.
    pub async fn check_apps(&mut self) {
        if self.switcher.ended {
            return;
        }
        // A rules file that doesn't read is as good as switching off, until it is fixed.
        let (rules, off_because) = match self.rules.load() {
            Ok(r) => (r, None),
            Err(why) => (
                AppRules { switching: false, ..AppRules::default() },
                Some(format!("Automatic switching is off: {why}")),
            ),
        };
        // A reconnect can outlast an application. Observe launches and exits
        // after the status request, including while switching is paused.
        let off = !rules.switching && self.switcher.switch.is_none();
        let devices = if off { None } else { self.switching_devices().await };
        let exes = match self.platform.running_executables() {
            Ok(e) => e,
            Err(why) => {
                self.switcher.paused =
                    Some(format!("Automatic switching can't see which applications are running: {why}"));
                return;
            }
        };
        self.switcher.observe(&rules, &exes);
        if off {
            self.switcher.paused = off_because;
            return;
        }
        let Some(devices) = devices else { return };
        if !rules.switching {
            self.switcher.paused = off_because;
            self.switch_back().await;
            return;
        }

        if self.switcher.reconciled(self.connections, &devices) {
            return;
        }
        let wanted = self.switcher.wanted(&rules).cloned();
        match (self.switcher.switch.clone(), wanted) {
            (None, None) => {}
            (None, Some(rule)) => self.switch_to(rule, None, &devices).await,
            (Some(s), Some(rule)) if s.profile != rule.profile => {
                self.switch_to(rule, Some(s.before), &devices).await;
            }
            (Some(_), Some(rule)) => {
                if let Some(s) = &mut self.switcher.switch {
                    s.app = rule.app;
                }
            }
            (Some(_), None) => self.switch_back().await,
        }
    }

    /// Even shutdown needs a current policy, a clear guard and ownership of the switch.
    async fn switching_devices(&mut self) -> Option<Vec<DeviceStatus>> {
        let devices = match self.read_status().await {
            Ok(Response::Status { devices, guard: None, policy, .. }) => {
                if let Err(reason) = StatusPolicy::tuning_caps(policy.as_ref()) {
                    self.switcher.paused = Some(format!("Automatic switching is paused: {reason}."));
                    return None;
                }
                devices
            }
            Ok(Response::Status { guard: Some(g), .. }) => {
                self.switcher.paused = Some(format!(
                    "Automatic switching is paused: the crash guard tripped on \"{}\". Clear it to switch again.",
                    g.profile
                ));
                return None;
            }
            Ok(other) => {
                self.switcher.paused =
                    Some(format!("Automatic switching is waiting: {}", unexpected(&other)));
                return None;
            }
            Err(why) => {
                self.switcher.paused = Some(format!("Automatic switching is waiting: {}", why.title()));
                return None;
            }
        };
        self.switcher.paused = None;
        self.switcher.connected(self.connections);
        if let Some(s) = &self.switcher.switch
            && !s.still_active(&devices)
        {
            self.switcher.step_aside("the profile was changed by hand", self.connections);
        }
        Some(devices)
    }

    /// Apply `rule`'s profile. `before` is what a switch already in effect returns to; a first
    /// switch notes it from what the service reports now.
    async fn switch_to(&mut self, rule: AppRule, before: Option<Before>, devices: &[DeviceStatus]) {
        let skipped = |why: String| format!("{} wasn't switched to \"{}\": {why}", rule.app, rule.profile);
        let profile = match self.profile_named(&rule.profile) {
            Ok(p) => p,
            Err(why) => {
                self.switcher.message = Some(skipped(why));
                return;
            }
        };
        let reached = matching(&profile, devices);
        if reached.is_empty() {
            self.switcher.message =
                Some(skipped("it applies to none of the GPUs the service manages".into()));
            return;
        }
        let before = before.unwrap_or_else(|| {
            Before::of(&reached.iter().map(|d| d.active_profile.clone()).collect::<Vec<_>>())
        });
        let request = Request::ApplyProfile { profile: profile.clone(), allow_unverified: false };
        match self.write_once(&request).await {
            Ok(Response::Applied { reports }) => {
                let partial = !reports.iter().all(|r| r.items.iter().all(|i| i.outcome.is_success()));
                self.switcher.message = None;
                self.switcher.switch = Some(Switch {
                    app: rule.app,
                    profile: profile.name,
                    before,
                    devices: reports.into_iter().map(|r| r.device).collect(),
                    partial,
                });
            }
            Ok(Response::Error { message }) => self.switcher.message = Some(skipped(message)),
            Ok(other) => self.switcher.message = Some(skipped(unexpected(&other))),
            Err(why) => self.switcher.message = Some(why),
        }
    }

    /// End the switch in effect: apply the profile that was in effect before it, or return its
    /// GPUs to stock when there was none, or when it can't be found.
    async fn switch_back(&mut self) {
        let Some(s) = self.switcher.switch.take() else { return };
        let stock_because = match &s.before {
            Before::Stock => None,
            Before::Mixed => Some(
                "the GPUs had different profiles before it, so there's no one profile to go back to".into(),
            ),
            Before::Profile(name) => match self.earlier_profile(name) {
                Ok(profile) => {
                    let request = Request::ApplyProfile { profile, allow_unverified: false };
                    self.switcher.message = match self.write_once(&request).await {
                        Ok(Response::Applied { .. }) => None,
                        Ok(Response::Error { message }) => {
                            Some(format!("\"{name}\" wasn't applied again after {}: {message}", s.app))
                        }
                        Ok(other) => Some(format!("\"{name}\" wasn't applied again: {}", unexpected(&other))),
                        Err(why) => Some(why),
                    };
                    return;
                }
                Err(why) => Some(why),
            },
        };
        // A reset is one request per GPU. Keep only the outstanding targets
        // under the same checks as a live switch between requests.
        self.switcher.switch = Some(s);
        let mut failed = None;
        while let Some(active) = self.switcher.switch.as_mut() {
            let Some(id) = active.devices.pop() else { break };
            match self.write_once(&Request::Reset { device: Some(id) }).await {
                Ok(Response::Applied { .. }) => {}
                Ok(Response::Error { message }) => failed = Some(message),
                Ok(other) => failed = Some(unexpected(&other)),
                Err(why) => {
                    self.switcher.switch = None;
                    self.switcher.message = Some(why);
                    return;
                }
            }
            if self.switcher.switch.as_ref().is_some_and(|s| !s.devices.is_empty())
                && self.switching_devices().await.is_none()
            {
                return;
            }
        }
        let Some(s) = self.switcher.switch.take() else { return };
        self.switcher.message = match (failed, stock_because) {
            (Some(why), _) => Some(format!("The GPUs didn't return to stock after {}: {why}", s.app)),
            (None, Some(why)) => Some(format!("Back to stock after {}: {why}.", s.app)),
            (None, None) => None,
        };
    }

    /// The profile named `name` to go back to: the installed startup profile's own copy when that
    /// is the one, otherwise the one in the profile folder.
    fn earlier_profile(&self, name: &str) -> Result<Profile, String> {
        let startup = self.snapshot.as_ref().and_then(|s| match &s.startup_profile {
            StartupProfileStatus::Pending { name }
            | StartupProfileStatus::Applied { name, .. }
            | StartupProfileStatus::Skipped { name, .. } => Some(name.as_str()),
            StartupProfileStatus::None | StartupProfileStatus::Rejected { .. } => None,
        });
        if startup == Some(name)
            && let Ok(Some(text)) = self.platform.installed_startup_profile()
            && let Ok(p) = Profile::from_toml(&text)
            && p.name == name
        {
            return Ok(p);
        }
        self.profile_named(name).map_err(|_| {
            format!("\"{name}\", the profile in effect before, isn't in your profile folder any more")
        })
    }

    /// The profile named `name` in the profile folder.
    fn profile_named(&self, name: &str) -> Result<Profile, String> {
        let file = self
            .profiles
            .list()
            .into_iter()
            .find(|f| f.name.as_deref() == Some(name))
            .ok_or_else(|| format!("there's no profile named \"{name}\" in your profile folder"))?;
        Ok(self.profiles.load(&file.file)?.profile)
    }

    /// A change by hand ends the switch, once the service has made it: one it refused changed
    /// nothing, so the switch stands.
    fn stepped_aside_for(&mut self, response: &Response, how: &str) {
        if matches!(response, Response::Applied { .. }) {
            self.switcher.step_aside(how, self.connections);
        }
    }

    /// Restore only a current switch that the service still allows us to end.
    pub async fn end_switch(&mut self) {
        self.switcher.ended = true;
        if self.switcher.switch.is_some() && self.switching_devices().await.is_some() {
            self.switch_back().await;
        }
    }

    /// *Automatic switching*: off ends the switch in effect; on switches at once for an
    /// application already running. It is remembered in the rules file.
    pub async fn set_switching(&mut self, on: bool) -> Result<(), String> {
        self.edit_rules(|r| {
            r.switching = on;
            Ok(())
        })?;
        self.check_apps().await;
        Ok(())
    }

    /// Add an app rule: while `app` runs, the profile named `profile` applies. `app` may be a path,
    /// from a file browser: the rule keeps only its file name. One already running switches at once.
    pub async fn add_app_rule(&mut self, app: &str, profile: &str) -> Result<(), String> {
        let app = executable(app)?;
        self.profile_named(profile).map_err(|why| format!("{why}."))?;
        self.edit_rules(|r| {
            if let Some(x) = r.rule_for(&app) {
                return Err(format!("{} already has a rule: change its profile instead.", x.app));
            }
            r.rules.push(AppRule { app, profile: profile.into() });
            Ok(())
        })?;
        self.check_apps().await;
        Ok(())
    }

    /// Make `app`'s rule apply the profile named `profile`.
    pub async fn set_app_rule_profile(&mut self, app: &str, profile: &str) -> Result<(), String> {
        self.profile_named(profile).map_err(|why| format!("{why}."))?;
        self.edit_rules(|r| {
            let x =
                r.rules.iter_mut().find(|x| same_app(&x.app, app)).ok_or(format!("{app} has no rule."))?;
            x.profile = profile.into();
            Ok(())
        })?;
        self.check_apps().await;
        Ok(())
    }

    /// Remove `app`'s rule. A switch it holds ends.
    pub async fn remove_app_rule(&mut self, app: &str) -> Result<(), String> {
        self.edit_rules(|r| {
            let before = r.rules.len();
            r.rules.retain(|x| !same_app(&x.app, app));
            if r.rules.len() == before {
                return Err(format!("{app} has no rule."));
            }
            Ok(())
        })?;
        self.check_apps().await;
        Ok(())
    }

    /// The executables running now, for *Add*: each once, sorted, without the ones that have a rule.
    pub fn running_apps(&self) -> Result<Vec<String>, String> {
        let rules = self.rules.load().unwrap_or_default();
        let mut apps: Vec<String> = self
            .platform
            .running_executables()?
            .into_iter()
            .filter(|a| a.to_lowercase().ends_with(".exe") && rules.rule_for(a).is_none())
            .collect();
        apps.sort_by_key(|a| a.to_lowercase());
        apps.dedup_by(|a, b| same_app(a, b));
        Ok(apps)
    }

    /// Change the rules and save them. A file that can't be read is never saved over.
    fn edit_rules(&self, edit: impl FnOnce(&mut AppRules) -> Result<(), String>) -> Result<(), String> {
        let mut rules = self.rules.load().map_err(|why| {
            format!("{why}. Fix or delete it first: the GUI doesn't save over a file it can't read.")
        })?;
        edit(&mut rules)?;
        self.rules.save(&rules)
    }

    fn apps_view(&self, files: &[crate::store::ProfileFile]) -> AppsView {
        let line = self.switcher.line();
        match self.rules.load() {
            Ok(r) => AppsView {
                switching: r.switching,
                rules: r
                    .rules
                    .into_iter()
                    .map(|x| AppRuleView {
                        missing: !files.iter().any(|f| f.name.as_deref() == Some(x.profile.as_str())),
                        active: self.switcher.holds(&x.app),
                        app: x.app,
                        profile: x.profile,
                    })
                    .collect(),
                problem: None,
                line,
            },
            Err(why) => AppsView { switching: false, rules: Vec::new(), problem: Some(why), line },
        }
    }

    fn no_elevation_open(&self) -> Result<(), String> {
        if self.queued.is_some() || self.elevating {
            return Err("Answer the administrator prompt that's already open first.".into());
        }
        Ok(())
    }

    fn queue(&mut self, action: Action, program: PathBuf, args: Vec<String>) {
        self.notice = Some(NoticeView::waiting(&action));
        self.queued = Some(Elevation { platform: Arc::clone(&self.platform), action, program, args });
    }

    /// Ask before *Apply anyway* for `device`: the last apply, sent again to that GPU alone with
    /// `allow_unverified`. Only offered when an item there was blocked as unverified, never for
    /// one known to be broken.
    pub fn apply_anyway(&mut self, device: &str) -> Result<(), String> {
        self.policy()?;
        let result = self.tuning.result.as_ref().ok_or("Nothing has been applied.")?;
        let What::Apply(profile) = &result.what else {
            return Err("A return to stock is never blocked.".into());
        };
        let id = DeviceId(device.into());
        let outcome = result.device(&id).ok_or_else(|| format!("The last apply didn't reach {device}."))?;
        let items: Vec<String> = outcome.unverified().iter().map(|i| i.item.clone()).collect();
        if items.is_empty() {
            return Err(format!(
                "Nothing on {} was blocked as unverified, so there is nothing to apply anyway.",
                outcome.label
            ));
        }
        let info = self.device(device).map(|d| d.info.clone());
        let driver = info.as_ref().and_then(|i| i.driver_version.clone()).unwrap_or_else(|| "unknown".into());
        let arch = info
            .as_ref()
            .and_then(|i| i.architecture.clone())
            .unwrap_or_else(|| "unknown architecture".into());
        let risk = format!(
            "Apply \"{}\" to {} anyway, this once? Nobody has verified {} on driver {driver} ({arch}) yet. An unverified write can be ignored by the driver, make the card unstable or crash the PC. If the PC crashes, the crash guard leaves the card at stock when the service starts again, and Return to stock undoes it at any time. This is for this one apply only: it isn't remembered.",
            profile.name,
            outcome.label,
            list(&items),
        );
        self.tuning.ask(Question::ApplyAnyway { device: id, risk });
        Ok(())
    }

    /// Hand only the selected GPU's fans back to firmware, independent of any draft.
    pub async fn return_fans(&mut self, displayed: &str) -> Result<(), String> {
        let id = self.displayed_gpu(displayed)?;
        let request =
            Request::SetFan { device: Some(id), setting: FanSetting::Auto, allow_unverified: false };
        self.manual_write(request, What::FansAuto, "you returned the fans to firmware by hand").await
    }

    /// A status poll may have changed the selection since the window was drawn.
    fn displayed_gpu(&self, displayed: &str) -> Result<DeviceId, String> {
        self.tuning
            .selected
            .as_ref()
            .filter(|id| id.0 == displayed && self.device(displayed).is_some())
            .cloned()
            .ok_or_else(|| "The GPU selection changed. Check the selected GPU and try again.".into())
    }

    pub async fn reset_displayed(&mut self, displayed: &str) -> Result<(), String> {
        let id = self.displayed_gpu(displayed)?;
        self.reset(Some(id)).await
    }

    /// Return to stock (TUN-3) for the GPU the picker selects: the default power limit, no
    /// offsets, firmware fans. With no GPU selected, every GPU: stock is the safe way to err. It
    /// never asks first, and the matrix never blocks it.
    pub async fn reset_selected(&mut self) -> Result<(), String> {
        self.reset(self.tuning.selected.clone()).await
    }

    /// Return to stock for every GPU, as the tray's menu does.
    pub async fn reset_all(&mut self) -> Result<(), String> {
        self.reset(None).await
    }

    async fn reset(&mut self, device: Option<DeviceId>) -> Result<(), String> {
        self.manual_write(Request::Reset { device }, What::Reset, "you returned to stock by hand").await
    }

    /// Whether the last apply or return to stock took effect in full, when there was one. The tray
    /// asks after its Return to stock: one that didn't opens the window on its result.
    pub fn result_all_applied(&self) -> Option<bool> {
        self.tuning.result.as_ref().map(ApplyResult::all_applied)
    }

    /// Put the last result away.
    pub fn dismiss_result(&mut self) {
        self.tuning.result = None;
    }

    /// Whether the GUI can quit now. With unsaved drafts it can't: the panel asks first, and
    /// [`answer`](Self::answer) says when the user chose to quit.
    pub fn request_quit(&mut self) -> bool {
        let unsaved = self.tuning.unsaved();
        if unsaved.is_empty() {
            return true;
        }
        self.tuning.ask(Question::Quit { unsaved });
        false
    }

    /// The window can still be displaying a question that a reconnect invalidated.
    pub async fn answer_shown(&mut self, number: u64, answer: Answer) -> Result<AfterAnswer, String> {
        if self.tuning.questions_asked != number {
            return Err("The question changed. Review the current question before answering.".into());
        }
        self.answer(answer).await
    }

    /// Answer the question the panel shows.
    pub async fn answer(&mut self, answer: Answer) -> Result<AfterAnswer, String> {
        let question = self.tuning.question.take().ok_or("There's no question to answer.")?;
        if answer == Answer::Cancel {
            return Ok(AfterAnswer::Nothing);
        }
        match (question, answer) {
            (Question::ApplyToSeveral { profile, .. }, Answer::Confirm) => self.send_apply(profile).await?,
            (Question::RenameHandEdited { file, name }, Answer::Confirm) => self.rename_now(&file, &name)?,
            (Question::RenameHandEdited { file, name }, Answer::SaveAsCopy) => {
                self.copy_as(&file, &name)?;
            }
            (Question::Delete { file, .. }, Answer::Confirm) => self.delete_now(&file)?,
            (Question::StartupWarning { file, name, .. }, Answer::Confirm) => {
                self.no_elevation_open()?;
                self.queue_startup(&file, name)?;
            }
            (Question::OverwriteHandEdited { file }, Answer::Confirm) => self.write(&file)?,
            (Question::OverwriteHandEdited { file }, Answer::SaveAsCopy) => {
                let copy = self.profiles.copy_of(&file);
                self.write(&copy)?;
            }
            (Question::ApplyAnyway { device, .. }, Answer::Confirm) => self.send_apply_anyway(device).await?,
            (Question::Close { index, name }, Answer::Confirm) => {
                // Only the draft that was asked about, if it's still there.
                if self.tuning.drafts.get(index).is_some_and(|d| d.profile.name == name) {
                    self.remove_draft(index);
                }
            }
            (Question::Quit { .. }, Answer::Confirm) => return Ok(AfterAnswer::Quit),
            (question, _) => {
                self.tuning.question = Some(question);
                return Err("That answer doesn't fit the question.".into());
            }
        }
        Ok(AfterAnswer::Nothing)
    }

    async fn send_apply(&mut self, profile: Profile) -> Result<(), String> {
        let request = Request::ApplyProfile { profile: profile.clone(), allow_unverified: false };
        self.manual_write(request, What::Apply(profile), "you applied a profile by hand").await
    }

    async fn manual_write(&mut self, request: Request, what: What, how: &str) -> Result<(), String> {
        let response = self.write_once(&request).await?;
        self.stepped_aside_for(&response, how);
        let result = self.result(what, response);
        self.tuning.show(result);
        Ok(())
    }

    /// The last apply's profile, narrowed to `device`, with the opt-in for this one request. The
    /// opt-in is never stored: the next apply is checked against the matrix as usual.
    async fn send_apply_anyway(&mut self, device: DeviceId) -> Result<(), String> {
        let Some(ApplyResult { what: What::Apply(profile), .. }) = &self.tuning.result else {
            return Err("Nothing has been applied.".into());
        };
        let mut narrowed = profile.clone();
        narrowed.target.id = Some(device.clone());
        let request = Request::ApplyProfile { profile: narrowed.clone(), allow_unverified: true };
        let response = self.write_once(&request).await?;
        self.stepped_aside_for(&response, "you applied a profile by hand");
        let again = self.result(What::Apply(narrowed), response);
        let mut result = self.tuning.result.take().ok_or("Nothing has been applied.")?;
        match again.error {
            Some(e) => result.error = Some(e),
            None => {
                for outcome in again.devices {
                    match result.devices.iter_mut().find(|d| d.report.device == outcome.report.device) {
                        Some(d) => *d = outcome,
                        None => result.devices.push(outcome),
                    }
                }
            }
        }
        // Changed in place, but a new result to hear.
        self.tuning.show(result);
        Ok(())
    }

    fn result(&self, what: What, response: Response) -> ApplyResult {
        match response {
            Response::Applied { reports } => ApplyResult {
                number: 0,
                what,
                devices: reports.into_iter().map(|report| self.outcome(report)).collect(),
                error: None,
            },
            Response::Error { message } => {
                ApplyResult { number: 0, what, devices: Vec::new(), error: Some(message) }
            }
            other => ApplyResult { number: 0, what, devices: Vec::new(), error: Some(unexpected(&other)) },
        }
    }

    fn outcome(&self, report: ApplyReport) -> DeviceOutcome {
        let label =
            self.device(&report.device.0).map_or_else(|| report.device.to_string(), |d| label(&d.info));
        DeviceOutcome { label, report }
    }

    fn write(&mut self, file: &str) -> Result<(), String> {
        let draft = self.current()?;
        let profile = draft.profile.clone();
        self.profiles.write(file, &profile)?;
        let draft = self.current_mut()?;
        draft.file = Some(file.into());
        draft.saved = Some(profile);
        Ok(())
    }

    fn push(&mut self, draft: Draft) {
        self.tuning.drafts.push(draft);
        self.tuning.current = Some(self.tuning.drafts.len() - 1);
    }

    fn current(&self) -> Result<&Draft, String> {
        self.tuning.draft().ok_or_else(|| "No draft is open.".into())
    }

    fn current_mut(&mut self) -> Result<&mut Draft, String> {
        self.tuning.draft_mut().ok_or_else(|| "No draft is open.".into())
    }

    fn devices(&self) -> Option<&[DeviceStatus]> {
        self.snapshot.as_ref().map(|s| s.devices.as_slice())
    }

    fn device(&self, id: &str) -> Option<&DeviceStatus> {
        self.devices()?.iter().find(|d| d.info.id.0 == id)
    }

    /// The GPUs the draft applies to, or `None` while the service can't be reached.
    fn matched(&self) -> Option<Vec<&DeviceStatus>> {
        let draft = self.tuning.draft()?;
        Some(matching(&draft.profile, self.devices()?))
    }

    fn policy(&self) -> Result<PolicyCaps, &'static str> {
        StatusPolicy::tuning_caps(self.connection.as_ref().and_then(|c| c.policy.as_ref()))
    }

    fn unreachable(&self) -> String {
        "The service can't be reached, so nothing can be applied.".into()
    }

    /// The selected GPU stays selected while the service manages it; otherwise the first one is.
    fn keep_selection(&mut self) {
        let Some(devices) = self.devices() else { return };
        let kept = self.tuning.selected.as_ref().is_some_and(|s| devices.iter().any(|d| d.info.id == *s));
        if !kept {
            self.tuning.selected = devices.first().map(|d| d.info.id.clone());
        }
    }

    /// Only reads retry on a new connection. A lost reply cannot tell us whether a write ran.
    async fn read_status(&mut self) -> Result<Response, Unreachable> {
        let response = self.fetch_status().await?;
        if let Response::Status { policy: Some(policy), .. } = &response {
            self.last_rejection = policy.write_policy.rejection.as_ref().map(|r| r.cause);
        }
        Ok(response)
    }

    async fn fetch_status(&mut self) -> Result<Response, Unreachable> {
        if let Some(c) = &mut self.connection {
            let previous = c.policy.take();
            match c.call(&Request::Status).await {
                Ok(response) => {
                    if previous != c.policy {
                        self.tuning.discard_write_consent();
                    }
                    if previous != c.policy || matches!(response, Response::Status { guard: Some(_), .. }) {
                        self.switcher.interrupt(self.connections);
                    }
                    return Ok(response);
                }
                Err(_) => self.connection = None,
            }
        }
        self.tuning.discard_write_consent();
        self.switcher.interrupt(self.connections);
        let mut c = self.connect().await?;
        self.connections += 1;
        let response =
            c.call(&Request::Status).await.map_err(|e| Unreachable::Other { detail: e.to_string() })?;
        self.connection = Some(c);
        Ok(response)
    }

    async fn write_once(&mut self, request: &Request) -> Result<Response, String> {
        if self.connection.is_none() {
            self.connection = Some(self.connect().await.map_err(|why| why.title())?);
            self.connections += 1;
        }
        let connection = self.connection.as_mut().ok_or("The connection closed.")?;
        match connection.call(request).await {
            Ok(response @ Response::Error { .. }) => return Ok(response),
            Ok(response @ Response::Ok { .. }) if matches!(request, Request::GuardClear) => {
                return Ok(response);
            }
            Ok(response @ Response::Applied { .. }) if !matches!(request, Request::GuardClear) => {
                return Ok(response);
            }
            _ => {}
        }
        self.connection = None;
        self.switcher.lost_reply();
        self.poll().await;
        self.tuning.show(ApplyResult { number: 0, what: What::Unknown, devices: Vec::new(), error: None });
        Err("Write outcome unknown. Check the current status before trying again.".into())
    }

    /// Open a connection and shake hands. A service that speaks another protocol version gets
    /// nothing else.
    async fn connect(&self) -> Result<Connection<C::Stream>, Unreachable> {
        let mut client = Client::new(self.connector.connect().await?);
        match client.call(&Request::Hello { protocol: PROTOCOL_VERSION }).await {
            Ok(Response::Hello { protocol, service_version }) if protocol == PROTOCOL_VERSION => {
                Ok(Connection { client, service_version, policy: None })
            }
            Ok(Response::Hello { protocol, .. }) => {
                Err(Unreachable::ProtocolMismatch { service_said: format!("it speaks protocol {protocol}") })
            }
            // The service refuses a handshake only for the protocol version. Its words are shown
            // as they are: nothing is read out of them.
            Ok(Response::Error { message }) => Err(Unreachable::ProtocolMismatch { service_said: message }),
            Ok(other) => Err(Unreachable::Other { detail: unexpected(&other) }),
            Err(e) => Err(Unreachable::Other { detail: e.to_string() }),
        }
    }
}

/// The executable an app rule names, from its file name or a path to it.
fn executable(app: &str) -> Result<String, String> {
    let app = app.trim();
    let name = std::path::Path::new(app).file_name().and_then(|n| n.to_str()).unwrap_or(app);
    // A Windows path on another OS isn't split by `Path`.
    let name = name.rsplit(['\\', '/']).next().unwrap_or(name);
    Ok(app_name(name)?.to_string())
}

fn unexpected(response: &Response) -> String {
    format!("the service sent an unexpected reply: {response:?}")
}

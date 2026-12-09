//! [`GuiCore`]: the connection, the poll and the latest snapshot, and the tuning panel's drafts.

use crate::connection::{Connector, Unreachable};
use crate::fans::{self, FanMemory, FanModeChoice, FanTuningField};
use crate::results::{ApplyResult, DeviceOutcome, What};
use crate::store::ProfileStore;
use crate::tuning::{
    AfterAnswer, Answer, Draft, PowerUnit, Question, Tuning, TuningView, convert_power, label, list,
    matching, offset_range, power_range,
};
use crate::view::{Snapshot, View};
use sol_core::device::{ClockDomain, DeviceId};
use sol_core::profile::{DeviceMatch, PowerSetting, Profile, SCHEMA_VERSION};
use sol_core::tuner::ApplyReport;
use sol_ipc::framing::Client;
use sol_ipc::{DeviceStatus, PROTOCOL_VERSION, PolicyCaps, Request, Response};
use std::path::PathBuf;

/// The GUI's state between polls: the connection, when there is one, the latest snapshot, and the
/// tuning panel's drafts. Each [`poll`](Self::poll) asks the service for its `Status`; nothing is
/// streamed. The drafts live here, not in the window, so closing the window keeps them.
#[derive(Debug)]
pub struct GuiCore<C: Connector> {
    connector: C,
    connection: Option<Connection<C::Stream>>,
    /// The latest `Status`, while the service answers.
    snapshot: Option<Snapshot>,
    profiles: ProfileStore,
    tuning: Tuning,
}

#[derive(Debug)]
struct Connection<S> {
    client: Client<S>,
    service_version: String,
}

impl<C: Connector> GuiCore<C> {
    /// A core that reaches the service through `connector` and keeps the user's profiles in
    /// `profiles` (`%APPDATA%\SpeedOfLight\profiles\` on Windows). The folder is made on the first
    /// save.
    pub fn new(connector: C, profiles: PathBuf) -> Self {
        GuiCore {
            connector,
            connection: None,
            snapshot: None,
            profiles: ProfileStore::new(profiles),
            tuning: Tuning::default(),
        }
    }

    /// Ask the service for its status, connecting first if needed, and return what to show.
    pub async fn poll(&mut self) -> View {
        let view = match self.request(&Request::Status).await {
            Ok(Response::Status { devices, guard, backends, startup_profile, policy_caps }) => {
                let snapshot = Snapshot { devices, guard, backends, startup_profile, policy_caps };
                // A request that succeeded left its connection open.
                let view = match &self.connection {
                    Some(c) => View::connected(&c.service_version, &snapshot),
                    None => View::unreachable(&Unreachable::Other { detail: "the connection closed".into() }),
                };
                self.snapshot = Some(snapshot);
                view
            }
            Ok(other) => View::unreachable(&Unreachable::Other { detail: unexpected(&other) }),
            Err(why) => View::unreachable(&why),
        };
        if !view.controls_enabled {
            self.snapshot = None;
        }
        self.keep_selection();
        view
    }

    /// Clear a tripped crash guard (`GuardClear`). `Ok` holds the service's confirmation, `Err`
    /// why it didn't happen. The next [`poll`](Self::poll) shows the result.
    pub async fn clear_guard(&mut self) -> Result<String, String> {
        match self.request(&Request::GuardClear).await {
            Ok(Response::Ok { message }) => Ok(message),
            Ok(Response::Error { message }) => Err(message),
            Ok(other) => Err(unexpected(&other)),
            Err(why) => Err(why.title()),
        }
    }

    /// What the tuning panel shows now. It reads no file but the profile folder's listing, and
    /// asks the service nothing.
    pub fn tuning(&self) -> TuningView {
        TuningView::build(&self.tuning, self.devices(), &self.policy(), self.profiles.list())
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
        let taken = |n: &str| n.eq_ignore_ascii_case(name);
        if self.tuning.drafts.iter().any(|d| taken(&d.profile.name)) {
            return Err(format!("A profile named \"{name}\" is already open."));
        }
        let file = ProfileStore::file_for(name);
        if self.profiles.exists(&file)
            || self.profiles.list().iter().any(|f| f.name.as_deref().is_some_and(taken))
        {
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
            self.tuning.question = Some(Question::Close { index, name });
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
                let b = power_range(self.matched().as_deref(), unit, &self.policy())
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
                let b = offset_range(self.matched().as_deref(), domain, &self.policy())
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
            self.tuning.question = Some(Question::OverwriteHandEdited { file });
            return Ok(());
        }
        self.write(&file)
    }

    /// Apply the draft: `ApplyProfile` under its name. One that applies to several GPUs asks
    /// first. The result, item by item, is in the panel's `result`.
    pub async fn apply(&mut self) -> Result<(), String> {
        let profile = self.current()?.profile.clone();
        profile.validate().map_err(|e| e.to_string())?;
        let devices = self.matched().ok_or_else(|| self.unreachable())?;
        if devices.len() > 1 {
            let devices = devices.iter().map(|d| label(&d.info)).collect();
            self.tuning.question = Some(Question::ApplyToSeveral { devices });
            return Ok(());
        }
        self.send_apply(profile).await
    }

    /// Ask before *Apply anyway* for `device`: the last apply, sent again to that GPU alone with
    /// `allow_unverified`. Only offered when an item there was blocked as unverified, never for
    /// one known to be broken.
    pub fn apply_anyway(&mut self, device: &str) -> Result<(), String> {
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
        self.tuning.question = Some(Question::ApplyAnyway { device: id, risk });
        Ok(())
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
        let response = self.request(&Request::Reset { device }).await.map_err(|why| why.title())?;
        self.tuning.result = Some(self.result(What::Reset, response));
        Ok(())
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
        self.tuning.question = Some(Question::Quit { unsaved });
        false
    }

    /// Answer the question the panel shows.
    pub async fn answer(&mut self, answer: Answer) -> Result<AfterAnswer, String> {
        let question = self.tuning.question.take().ok_or("There's no question to answer.")?;
        if answer == Answer::Cancel {
            return Ok(AfterAnswer::Nothing);
        }
        match (question, answer) {
            (Question::ApplyToSeveral { .. }, Answer::Confirm) => {
                let profile = self.current()?.profile.clone();
                self.send_apply(profile).await?;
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
        let response = self.request(&request).await.map_err(|why| why.title())?;
        self.tuning.result = Some(self.result(What::Apply(profile), response));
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
        let response = self.request(&request).await.map_err(|why| why.title())?;
        let again = self.result(What::Apply(narrowed), response);
        let result = self.tuning.result.as_mut().ok_or("Nothing has been applied.")?;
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
        Ok(())
    }

    fn result(&self, what: What, response: Response) -> ApplyResult {
        match response {
            Response::Applied { reports } => ApplyResult {
                what,
                devices: reports.into_iter().map(|report| self.outcome(report)).collect(),
                error: None,
            },
            Response::Error { message } => ApplyResult { what, devices: Vec::new(), error: Some(message) },
            other => ApplyResult { what, devices: Vec::new(), error: Some(unexpected(&other)) },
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

    fn policy(&self) -> PolicyCaps {
        self.snapshot.as_ref().map(|s| s.policy_caps).unwrap_or_default()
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

    /// Send one request. A connection that has ended is opened again once, so a service that
    /// stopped or restarted since the last request is reported as it is now.
    async fn request(&mut self, request: &Request) -> Result<Response, Unreachable> {
        if let Some(c) = &mut self.connection {
            match c.client.call(request).await {
                Ok(response) => return Ok(response),
                Err(_) => self.connection = None,
            }
        }
        let mut c = self.connect().await?;
        let response =
            c.client.call(request).await.map_err(|e| Unreachable::Other { detail: e.to_string() })?;
        self.connection = Some(c);
        Ok(response)
    }

    /// Open a connection and shake hands. A service that speaks another protocol version gets
    /// nothing else.
    async fn connect(&self) -> Result<Connection<C::Stream>, Unreachable> {
        let mut client = Client::new(self.connector.connect().await?);
        match client.call(&Request::Hello { protocol: PROTOCOL_VERSION }).await {
            Ok(Response::Hello { protocol, service_version }) if protocol == PROTOCOL_VERSION => {
                Ok(Connection { client, service_version })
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

fn unexpected(response: &Response) -> String {
    format!("the service sent an unexpected reply: {response:?}")
}

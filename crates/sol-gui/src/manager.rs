//! The profile manager: the user's profiles as the window lists them, the actions that need an
//! administrator (*Use at startup*, *Clear*, *Install the service*), and autostart. The GUI never
//! runs elevated: each of those actions is one command of `sol-service`, run through the per-OS
//! module's administrator prompt ([`Platform::run_elevated`]).

use crate::apps::AppsView;
use crate::platform::{NotRun, Platform};
use crate::store::ProfileFile;
use serde::Serialize;
use sol_core::profile::Profile;
use sol_core::tuner::{SafetyPolicy, plan};
use sol_ipc::{DeviceStatus, NextStartupProfile, PolicyCaps, StartupProfileStatus};
use std::path::PathBuf;
use std::sync::Arc;

/// Everything the profile manager shows.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ManagerView {
    /// Every profile file in the folder, valid or not.
    pub profiles: Vec<ManagedProfile>,
    /// Offer *Clear startup profile*: the service answers and has one stored for its next start,
    /// usable or not (in a console session, which can't say, one loaded at this start).
    pub clear_offered: bool,
    /// Whether the GUI starts at login. Off unless the user turned it on.
    pub autostart: AutostartView,
    /// The *App rules* section (#19).
    pub apps: AppsView,
}

/// One file in the profile folder.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ManagedProfile {
    pub file: String,
    /// The profile's name, when the file is a valid profile.
    pub name: Option<String>,
    /// Why it can't be used, when it isn't.
    pub problem: Option<String>,
    /// The service's startup profile, the one its next start applies, has this profile's name.
    /// The service applies the copy it took when it was set, which a later edit to this file
    /// doesn't change.
    pub startup: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AutostartView {
    pub on: bool,
    /// Why it can't be shown as on or off, when it can't: shown beside the toggle.
    pub note: Option<String>,
}

/// A profile the tray's *Apply profile* menu offers.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TrayProfile {
    pub file: String,
    pub name: String,
}

/// A line the window shows above every screen: an administrator prompt being waited on, what came
/// of it, or why a tray action didn't happen. The window has no pop-ups of its own.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NoticeView {
    pub kind: NoticeKind,
    pub text: String,
    /// Offer *Dismiss*: not while an administrator prompt is waited on, which answering ends.
    pub dismissable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeKind {
    /// An administrator prompt is open, or about to be.
    Waiting,
    Done,
    Failed,
}

impl NoticeView {
    pub(crate) fn failed(text: impl Into<String>) -> Self {
        NoticeView { kind: NoticeKind::Failed, text: text.into(), dismissable: true }
    }

    fn done(text: String) -> Self {
        NoticeView { kind: NoticeKind::Done, text, dismissable: true }
    }

    pub(crate) fn waiting(action: &Action) -> Self {
        NoticeView {
            kind: NoticeKind::Waiting,
            text: format!("{}: answer the administrator prompt to go on.", action.doing()),
            dismissable: false,
        }
    }
}

impl ManagerView {
    /// `startup` is what the service said about this start and, when it can say, its next: the
    /// badge and *Clear* follow the next start, so a startup profile set or cleared while the
    /// service runs shows at once (#106).
    pub(crate) fn build(
        files: Vec<ProfileFile>,
        startup: Option<(&StartupProfileStatus, Option<&NextStartupProfile>)>,
        autostart: &Result<bool, String>,
    ) -> Self {
        let (name, clear_offered) = match startup {
            None => (None, false),
            Some((_, Some(next))) => (next_name(next), *next != NextStartupProfile::None),
            Some((this, None)) => (startup_name(this), *this != StartupProfileStatus::None),
        };
        ManagerView {
            clear_offered,
            profiles: files
                .into_iter()
                .map(|f| ManagedProfile {
                    startup: name.is_some() && f.name.as_deref() == name,
                    file: f.file,
                    name: f.name,
                    problem: f.problem,
                })
                .collect(),
            autostart: match autostart {
                Ok(on) => AutostartView { on: *on, note: None },
                Err(why) => AutostartView { on: false, note: Some(why.clone()) },
            },
            // The core fills it in from the rules file.
            apps: AppsView { switching: true, rules: Vec::new(), problem: None, line: None },
        }
    }

    /// The profiles the tray's *Apply profile* menu offers: every valid one in the folder.
    pub fn tray_profiles(&self) -> Vec<TrayProfile> {
        self.profiles
            .iter()
            .filter_map(|p| Some(TrayProfile { name: p.name.clone()?, file: p.file.clone() }))
            .collect()
    }
}

/// The startup profile's name, when the service says it has one.
fn startup_name(s: &StartupProfileStatus) -> Option<&str> {
    match s {
        StartupProfileStatus::Pending { name }
        | StartupProfileStatus::Applied { name, .. }
        | StartupProfileStatus::Skipped { name, .. } => Some(name),
        StartupProfileStatus::None | StartupProfileStatus::Rejected { .. } => None,
    }
}

/// The name of the startup profile the next start applies, when it has one that can be used.
fn next_name(s: &NextStartupProfile) -> Option<&str> {
    match s {
        NextStartupProfile::Set { name } => Some(name),
        NextStartupProfile::None | NextStartupProfile::Rejected { .. } => None,
    }
}

/// What an elevated command does, for the words around it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Action {
    UseAtStartup { name: String },
    ClearStartup,
    Install,
}

impl Action {
    fn doing(&self) -> String {
        match self {
            Action::UseAtStartup { name } => format!("Making \"{name}\" the startup profile"),
            Action::ClearStartup => "Clearing the startup profile".into(),
            Action::Install => "Installing the service".into(),
        }
    }

    fn done(&self) -> String {
        match self {
            Action::UseAtStartup { name } => format!(
                "\"{name}\" is the startup profile now. It takes effect at the next service start: nothing changes now."
            ),
            Action::ClearStartup => {
                "The startup profile is cleared. From the next service start, the GPUs start at stock.".into()
            }
            Action::Install => "The service is installed and running.".into(),
        }
    }
}

/// An elevated command the core has queued. The shell takes it with
/// [`GuiCore::take_elevation`](crate::GuiCore::take_elevation) and [`run`](Self::run)s it away
/// from the core, so the poll goes on while the administrator prompt is open, then hands the
/// result back with [`GuiCore::elevation_done`](crate::GuiCore::elevation_done).
pub struct Elevation {
    pub(crate) platform: Arc<dyn Platform>,
    pub(crate) action: Action,
    pub(crate) program: PathBuf,
    pub(crate) args: Vec<String>,
}

impl std::fmt::Debug for Elevation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Elevation")
            .field("action", &self.action)
            .field("program", &self.program)
            .field("args", &self.args)
            .finish_non_exhaustive()
    }
}

/// What came of an [`Elevation`].
#[derive(Debug)]
pub struct ElevationDone {
    action: Action,
    /// How the user can run the command themselves, to see why it failed.
    manual: String,
    outcome: Result<i32, NotRun>,
}

impl Elevation {
    /// Ask for the administrator prompt, run the command and wait for it to end. It blocks a
    /// thread meant for blocking, never the runtime's.
    pub async fn run(self) -> ElevationDone {
        let Elevation { platform, action, program, args } = self;
        let manual = platform.manual_command(&program, &args);
        let outcome = tokio::task::spawn_blocking(move || platform.run_elevated(&program, &args))
            .await
            .unwrap_or_else(|_| Err(NotRun::Failed("the GUI lost track of it".into())));
        ElevationDone { action, manual, outcome }
    }
}

impl ElevationDone {
    pub(crate) fn notice(&self) -> NoticeView {
        let doing = self.action.doing();
        let see_why = format!("To see why, {}.", self.manual);
        match &self.outcome {
            Ok(0) => NoticeView::done(self.action.done()),
            Ok(code) => NoticeView::failed(format!(
                "{doing} failed (exit code {code}), so nothing changed. {see_why}"
            )),
            Err(NotRun::Declined) => {
                NoticeView::failed("You said no to the administrator prompt, so nothing changed.")
            }
            Err(NotRun::Failed(why)) => {
                NoticeView::failed(format!("{doing} didn't start ({why}), so nothing changed. {see_why}"))
            }
        }
    }
}

/// The items of `profile` the service would refuse at a start for the policy caps in `caps`
/// alone, on the GPUs it applies to, each in the service's words: what `sol-core` plans with the
/// caps refuses that it doesn't without them. The same item on several GPUs is named once.
pub(crate) fn over_caps(profile: &Profile, devices: &[&DeviceStatus], caps: &PolicyCaps) -> Vec<String> {
    let capped = SafetyPolicy {
        max_power_percent: caps.max_power_percent,
        max_core_offset_mhz: caps.max_core_offset_mhz,
        max_memory_offset_mhz: caps.max_memory_offset_mhz,
        ..SafetyPolicy::default()
    };
    let uncapped = SafetyPolicy::default();
    let mut out: Vec<String> = Vec::new();
    for caps in devices.iter().filter_map(|d| d.capabilities.as_ref()) {
        let without: Vec<_> = plan(profile, caps, &uncapped).rejected.into_iter().map(|r| r.item).collect();
        for r in plan(profile, caps, &capped).rejected {
            if without.contains(&r.item) {
                continue;
            }
            let line = match &r.outcome {
                sol_core::tuner::Outcome::Rejected { reason } => format!("{}: {reason}", r.item),
                _ => r.item,
            };
            if !out.contains(&line) {
                out.push(line);
            }
        }
    }
    out
}

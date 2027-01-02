//! What the window and the tray show, worked out from the latest `Status`. Every value is already
//! words: the frontend only places them (ADR 0005).

use crate::connection::Unreachable;
use serde::Serialize;
use sol_core::crashguard::Sentinel;
use sol_core::device::{FanReading, PerfLimiter, Telemetry};
use sol_ipc::{
    BackendState, BackendStatus, DeviceStatus, FanModeView, NextStartupProfile, StartupProfileStatus,
};
use std::fmt::Display;

/// A sensor the driver doesn't expose. Never zero (MON-3).
pub const NOT_AVAILABLE: &str = "n/a";

/// The latest `Status`, as the service sent it.
#[derive(Debug, Clone)]
pub(crate) struct Snapshot {
    pub devices: Vec<DeviceStatus>,
    pub guard: Option<Sentinel>,
    pub backends: Vec<BackendStatus>,
    pub startup_profile: StartupProfileStatus,
    pub next_startup_profile: Option<NextStartupProfile>,
}

/// Everything the window and the tray show, after one poll.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct View {
    pub policy_summary: String,
    pub policy_warning: Option<String>,
    pub tray_warning: Option<String>,
    pub service: ServiceView,
    /// The one line that sums up the state: why the service can't be reached, a tripped crash
    /// guard, or that all is well. The window announces it to a screen reader when it changes,
    /// and never announces the readings.
    pub status_line: String,
    /// Whether the controls work: only while the service answers.
    pub controls_enabled: bool,
    /// Every GPU the service manages. Empty while it can't be reached: the GUI never shows a
    /// stale reading.
    pub devices: Vec<DeviceView>,
    /// The crash guard, when it tripped: a banner with Clear.
    pub guard: Option<GuardView>,
    /// `None` while the service can't be reached.
    pub startup_profile: Option<StartupProfileView>,
    pub backends: Vec<BackendView>,
    /// The tray icon's tooltip: each GPU's temperature and fan mode, or why there are none.
    pub tooltip: String,
    /// What the app rules' automatic switching is doing (#19): the switch in effect, why it's
    /// paused, or the last thing worth telling. `None` when there's nothing to say.
    pub switching: Option<String>,
}

/// Whether the GUI can use the service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ServiceView {
    Connected {
        service_version: String,
    },
    /// What is wrong, and the exact fix.
    Unreachable {
        title: String,
        fix: String,
        /// Offer *Install the service*: only when it isn't installed.
        install: bool,
    },
}

/// A tripped crash guard: the profile that didn't survive its stability window.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GuardView {
    pub profile: String,
    pub message: String,
}

/// The startup profile, and what the service did with it at this start.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StartupProfileView {
    /// Its name, when it has one: a rejected file may never have been parsed.
    pub name: Option<String>,
    /// The file in the user's profile folder holding a profile of that name: which of their
    /// profiles it is. The service applies the copy it took when it was set, which a later edit
    /// to this file doesn't change.
    pub file: Option<String>,
    /// The line the dashboard shows for it: its name, and the file of that name.
    pub label: String,
    pub state: StartupState,
    pub summary: String,
    /// What the next start applies, when the startup profile was set or cleared since this start
    /// (#106): the line the dashboard shows under *At the next start*.
    pub next: Option<String>,
}

/// The protocol's startup-profile states, without their details.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StartupState {
    None,
    Pending,
    Applied,
    Skipped,
    Rejected,
}

/// What opening one vendor backend found.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BackendView {
    pub backend: String,
    pub state: String,
    pub detail: String,
    pub devices: usize,
}

/// Windows shows at most this many characters of a tray tooltip.
const TOOLTIP_MAX: usize = 127;

impl View {
    pub(crate) fn unreachable(why: &Unreachable) -> Self {
        let title = why.title();
        View {
            policy_summary: "Write policy unavailable while disconnected.".into(),
            policy_warning: None,
            tray_warning: None,
            tooltip: truncate(format!("Speed of Light\n{title}"), TOOLTIP_MAX),
            switching: None,
            status_line: title.clone(),
            service: ServiceView::Unreachable {
                title,
                fix: why.fix(),
                install: *why == Unreachable::NotInstalled,
            },
            controls_enabled: false,
            devices: Vec::new(),
            guard: None,
            startup_profile: None,
            backends: Vec::new(),
        }
    }

    pub(crate) fn connected(
        service_version: &str,
        status: &Snapshot,
        policy: Option<&sol_ipc::StatusPolicy>,
    ) -> Self {
        let devices = &status.devices;
        let guard = status.guard.as_ref().map(|g| GuardView {
            profile: g.profile.clone(),
            message: format!(
                "The crash guard tripped: profile \"{}\" didn't survive its stability window, so it wasn't applied again.",
                g.profile
            ),
        });
        let mut tooltip = String::from("Speed of Light");
        if guard.is_some() {
            tooltip += ": crash guard tripped";
        }
        for d in devices {
            let temp = opt(d.telemetry.as_ref().and_then(|t| t.gpu_temp));
            tooltip += &format!("\n{}: {temp}, {}", d.info.name, fan_mode(&d.fan_mode));
        }
        View {
            policy_warning: None,
            tray_warning: guard.as_ref().map(|_| "crash guard tripped".into()),
            policy_summary: policy
                .map_or_else(|| sol_ipc::StatusPolicy::INVALID.into(), sol_ipc::StatusPolicy::summary),
            service: ServiceView::Connected { service_version: service_version.into() },
            status_line: guard
                .as_ref()
                .map_or_else(|| "Connected to the service.".into(), |g| g.message.clone()),
            controls_enabled: true,
            devices: devices.iter().map(DeviceView::from_status).collect(),
            guard,
            startup_profile: Some(StartupProfileView::from_status(
                &status.startup_profile,
                status.next_startup_profile.as_ref(),
            )),
            backends: status.backends.iter().map(BackendView::from_status).collect(),
            tooltip: truncate(tooltip, TOOLTIP_MAX),
            switching: None,
        }
    }

    /// Put policy ahead of switching and telemetry, within the Windows tooltip limit.
    pub(crate) fn show_warning(&mut self, rejected: Option<sol_ipc::RejectCause>, valid: bool) {
        let invalid = self.controls_enabled && !valid;
        let mut title = String::new();
        if invalid {
            title.push_str(sol_ipc::StatusPolicy::INVALID);
        }
        if rejected.is_some() {
            if invalid {
                title.push_str(". ");
            }
            if !valid {
                title.push_str("Last known policy: ");
            }
            title.push_str("Service config rejected");
        }
        if title.is_empty() {
            return;
        }
        let mut warning = title.clone();
        if let Some(cause) = rejected {
            warning += &format!(" because {}", cause.config_reason());
        }
        warning += ". Tuning and automatic switching are paused. With a connected GPU, use Return fans to firmware or Return to stock.";
        if rejected.is_some() {
            warning += " Ask an administrator to correct the service config and reinstall it with sol-service install --config <file>.";
        }
        self.status_line += &format!(" {warning}");
        self.tooltip = with_second_line(&self.tooltip, &title);
        if let Some(guard) = &self.tray_warning {
            title += &format!(", {guard}");
        }
        self.tray_warning = Some(title);
        self.policy_warning = Some(warning);
    }
}

impl StartupProfileView {
    fn from_status(s: &StartupProfileStatus, next: Option<&NextStartupProfile>) -> Self {
        let next = next.filter(|n| n.changed_since(s)).map(|n| match n {
            NextStartupProfile::Set { name } => {
                format!("\"{name}\", set since this start: the service applies it when it next starts.")
            }
            NextStartupProfile::None => {
                "None, cleared since this start: the GPUs start at stock from the next start.".into()
            }
            NextStartupProfile::Rejected { reason, .. } => format!("Won't be used: {reason}"),
        });
        let (name, state, summary) = match s {
            StartupProfileStatus::None => {
                (None, StartupState::None, "None set: the GPUs start at stock.".to_string())
            }
            StartupProfileStatus::Pending { name } => {
                (Some(name), StartupState::Pending, "Waiting for a GPU to apply it to.".into())
            }
            StartupProfileStatus::Applied { name, all_applied: true } => {
                (Some(name), StartupState::Applied, "Applied at this start.".into())
            }
            StartupProfileStatus::Applied { name, all_applied: false } => (
                Some(name),
                StartupState::Applied,
                "Applied in part at this start: not every item took. The service log has each item's outcome."
                    .into(),
            ),
            StartupProfileStatus::Skipped { name, reason, .. } => {
                (Some(name), StartupState::Skipped, format!("Not applied at this start: {reason}"))
            }
            StartupProfileStatus::Rejected { reason, .. } => {
                (None, StartupState::Rejected, format!("Not used at this start: {reason}"))
            }
        };
        StartupProfileView {
            label: name.cloned().unwrap_or_else(|| "none".into()),
            name: name.cloned(),
            file: None,
            state,
            summary,
            next,
        }
    }

    /// Name `file`, the user's profile of the same name, beside it.
    pub(crate) fn name_file(&mut self, file: String) {
        if let Some(name) = &self.name {
            self.label = format!("{name}: the name of your profile {file}");
        }
        self.file = Some(file);
    }
}

impl BackendView {
    fn from_status(b: &BackendStatus) -> Self {
        let state = match b.status {
            BackendState::Ok => "OK",
            BackendState::NotPresent => "not present",
            BackendState::NotReady => "not ready",
            BackendState::Unavailable => "unavailable",
            BackendState::Error => "error",
        };
        BackendView {
            backend: b.backend.clone(),
            state: state.into(),
            detail: b.detail.clone(),
            devices: b.devices,
        }
    }
}

/// `tooltip` with `line` second, below "Speed of Light", where the length limit can't cut it off.
pub(crate) fn with_second_line(tooltip: &str, line: &str) -> String {
    let (first, rest) = tooltip.split_once('\n').unwrap_or((tooltip, ""));
    let joined =
        if rest.is_empty() { format!("{first}\n{line}") } else { format!("{first}\n{line}\n{rest}") };
    truncate(joined, TOOLTIP_MAX)
}

/// At most `max` characters, ending in an ellipsis when cut.
fn truncate(s: String, max: usize) -> String {
    if s.chars().count() <= max {
        return s;
    }
    let mut cut: String = s.chars().take(max - 1).collect();
    cut.push('…');
    cut
}

/// One GPU on the dashboard.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DeviceView {
    pub id: String,
    pub name: String,
    /// The telemetry (MON-1), in order, each value with its unit or `n/a`. Empty when there is
    /// none to show, and then `telemetry_note` says why.
    pub readings: Vec<Reading>,
    /// Why there are no readings: none read yet, or reading them failed.
    pub telemetry_note: Option<String>,
    /// What is holding the clocks back, as reasons (MON-2): `nothing`, or `n/a` with no readings.
    pub limited_by: String,
    pub fan_mode: String,
    pub active_profile: String,
    /// Things the service did on its own, newest last.
    pub notices: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Reading {
    pub label: String,
    pub value: String,
}

fn opt<T: Display>(v: Option<T>) -> String {
    v.map_or_else(|| NOT_AVAILABLE.into(), |v| v.to_string())
}

fn reading(label: impl Into<String>, value: String) -> Reading {
    Reading { label: label.into(), value }
}

impl DeviceView {
    pub(crate) fn from_status(d: &DeviceStatus) -> Self {
        // A failed read keeps the last telemetry in the status; it is stale, so it isn't shown.
        let (telemetry, telemetry_note) = match (&d.telemetry, &d.telemetry_error) {
            (_, Some(e)) => (None, Some(format!("Can't read its telemetry: {e}"))),
            (Some(t), None) => (Some(t), None),
            (None, None) => (None, Some("No telemetry yet.".to_string())),
        };
        DeviceView {
            id: d.info.id.to_string(),
            name: d.info.name.clone(),
            readings: telemetry.map(readings).unwrap_or_default(),
            telemetry_note,
            limited_by: telemetry.map_or_else(|| NOT_AVAILABLE.into(), limited_by),
            fan_mode: fan_mode(&d.fan_mode),
            active_profile: d.active_profile.clone().unwrap_or_else(|| "none".into()),
            notices: d.notices.clone(),
        }
    }
}

fn readings(t: &Telemetry) -> Vec<Reading> {
    let mut r = vec![
        reading("Temperature", opt(t.gpu_temp)),
        reading("Core clock", opt(t.core_clock)),
        reading("Memory clock", opt(t.memory_clock)),
        reading("Power draw", opt(t.power_draw)),
        reading("Power limit", opt(t.power_limit)),
        reading("GPU utilization", opt(t.gpu_utilization)),
        reading("Memory controller", opt(t.memory_utilization)),
        reading("VRAM", format!("{} / {}", gib(t.vram_used_bytes), gib(t.vram_total_bytes))),
    ];
    r.extend(t.fans.iter().map(fan));
    r.push(reading("P-state", opt(t.pstate.map(|p| format!("P{p}")))));
    r
}

fn gib(bytes: Option<u64>) -> String {
    opt(bytes.map(|b| format!("{:.1} GiB", b as f64 / (1u64 << 30) as f64)))
}

fn fan(f: &FanReading) -> Reading {
    reading(format!("Fan {}", f.index + 1), format!("{} · {}", opt(f.duty), opt(f.rpm)))
}

fn limited_by(t: &Telemetry) -> String {
    if t.limiters.is_empty() {
        return "nothing".into();
    }
    t.limiters.iter().map(|l| limiter(*l)).collect::<Vec<_>>().join(", ")
}

fn limiter(l: PerfLimiter) -> &'static str {
    match l {
        PerfLimiter::Idle => "idle",
        PerfLimiter::Power => "power limit",
        PerfLimiter::Thermal => "thermal limit",
        PerfLimiter::HwSlowdown => "hardware slowdown",
        PerfLimiter::PowerBrake => "power brake (an external signal)",
        PerfLimiter::Applications => "application clocks",
        PerfLimiter::Display => "display clock",
        PerfLimiter::SyncBoost => "sync boost",
    }
}

/// Who drives the fans, in the glossary's words.
fn fan_mode(m: &FanModeView) -> String {
    match m {
        FanModeView::Firmware => "firmware control".into(),
        FanModeView::Fixed { duty } => format!("fixed at {duty}"),
        FanModeView::Curve { last_duty: Some(duty) } => format!("curve, now {duty}"),
        FanModeView::Curve { last_duty: None } => "curve".into(),
    }
}

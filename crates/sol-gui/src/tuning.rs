//! The tuning panel: drafts of named profiles, the bounds each control stops at, and what the
//! panel shows. Every value is already words or numbers to place (ADR 0005).

use crate::fans::{FanControl, FanMemory};
use crate::manager::{ManagerView, NoticeView};
use crate::results::{ApplyResult, ResultView};
use crate::store::ProfileFile;
use serde::{Deserialize, Serialize};
use sol_core::device::{Capabilities, ClockDomain, DeviceId, DeviceInfo};
use sol_core::profile::{PowerSetting, Profile};
use sol_ipc::{DeviceStatus, PolicyCaps};

/// How the power limit is set: as a percentage of the card's stock limit, or in watts (TUN-1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerUnit {
    Percent,
    Watts,
}

/// A profile being edited. It lives in the core, so closing the window keeps it.
#[derive(Debug, Clone)]
pub(crate) struct Draft {
    pub profile: Profile,
    /// The file in the profile folder it was opened from or saved to.
    pub file: Option<String>,
    /// What that file holds, as last read or written.
    pub saved: Option<Profile>,
    /// The power limit's unit while it isn't set, so the slider keeps the one the user chose.
    pub unit: PowerUnit,
    /// The fan settings the draft had before its fan mode last switched away from them.
    pub fan_memory: FanMemory,
}

impl Draft {
    pub fn unsaved(&self) -> bool {
        self.saved.as_ref() != Some(&self.profile)
    }

    pub fn unit(&self) -> PowerUnit {
        match self.profile.power {
            Some(PowerSetting::Percent(_)) => PowerUnit::Percent,
            Some(PowerSetting::Watts(_)) => PowerUnit::Watts,
            None => self.unit,
        }
    }
}

/// A question the window must put to the user before the core goes on. Only one at a time.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Question {
    /// `profile`, a draft or a file, applies to several GPUs (PRO-2): apply it to all of them?
    ApplyToSeveral { devices: Vec<String>, profile: Profile },
    /// The draft's file holds text the GUI wouldn't have written: overwrite it, or save a copy?
    OverwriteHandEdited { file: String },
    /// Renaming `file` to `name` rewrites it, and it holds text the GUI wouldn't have written.
    RenameHandEdited { file: String, name: String },
    /// Delete `file` from the profile folder, and the app rules for `rules`, which name it.
    Delete { file: String, rules: Vec<String> },
    /// Confirm a startup profile the current policy would refuse in whole or in part.
    StartupWarning { file: String, name: String, warning: String },
    /// Re-send the last apply to `device` with `allow_unverified`, once.
    ApplyAnyway { device: DeviceId, risk: String },
    /// Close the draft at `index`, named `name`, discarding its unsaved changes.
    Close { index: usize, name: String },
    /// Quit, discarding the unsaved drafts named.
    Quit { unsaved: Vec<String> },
}

/// The user's answer to the [`Question`] on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    /// Go on: apply to all, overwrite, apply anyway, quit.
    Confirm,
    /// Only for an overwrite or a rename of a hand-edited file: write a new file instead, and
    /// leave that one as it is.
    SaveAsCopy,
    Cancel,
}

/// What the shell does after an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterAnswer {
    Nothing,
    /// The user chose to quit.
    Quit,
}

#[derive(Debug, Default)]
pub(crate) struct Tuning {
    pub selected: Option<DeviceId>,
    pub drafts: Vec<Draft>,
    pub current: Option<usize>,
    pub question: Option<Question>,
    pub questions_asked: u64,
    pub result: Option<ApplyResult>,
    /// How many results have been shown: the last one's number.
    pub results_shown: u64,
}

impl Tuning {
    pub fn ask(&mut self, question: Question) {
        self.questions_asked += 1;
        self.question = Some(question);
    }

    /// Local save, delete and quit decisions do not depend on the service.
    pub fn discard_write_consent(&mut self) {
        if matches!(
            self.question,
            Some(
                Question::ApplyToSeveral { .. }
                    | Question::ApplyAnyway { .. }
                    | Question::StartupWarning { .. }
            )
        ) {
            self.question = None;
        }
    }

    /// Show `result` as a new one, with the next number.
    pub fn show(&mut self, mut result: ApplyResult) {
        if matches!(self.question, Some(Question::ApplyAnyway { .. })) {
            self.question = None;
        }
        self.results_shown += 1;
        result.number = self.results_shown;
        self.result = Some(result);
    }

    pub fn draft(&self) -> Option<&Draft> {
        self.current.and_then(|i| self.drafts.get(i))
    }

    pub fn draft_mut(&mut self) -> Option<&mut Draft> {
        self.current.and_then(|i| self.drafts.get_mut(i))
    }

    pub fn unsaved(&self) -> Vec<String> {
        self.drafts.iter().filter(|d| d.unsaved()).map(|d| d.profile.name.clone()).collect()
    }

    /// Whether a draft other than one of `except`'s file is named `name`, case aside.
    pub fn draft_named(&self, name: &str, except: Option<&str>) -> bool {
        self.drafts.iter().any(|d| {
            (except.is_none() || d.file.as_deref() != except) && d.profile.name.eq_ignore_ascii_case(name)
        })
    }

    /// The drafts open for `file`.
    pub fn drafts_of<'a>(&'a mut self, file: &'a str) -> impl Iterator<Item = &'a mut Draft> {
        self.drafts.iter_mut().filter(move |d| d.file.as_deref() == Some(file))
    }
}

/// Everything the tuning panel shows.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TuningView {
    /// Whether the controls work: only while the service answers.
    pub enabled: bool,
    /// Tuning requires a valid policy with available caps on this connection.
    pub can_apply: bool,
    /// The device picker. It scopes the panel, and a new profile targets the selected GPU.
    pub devices: Vec<DeviceChoice>,
    pub selected: Option<String>,
    /// The profiles in the profile folder, to open one.
    pub profiles: Vec<ProfileFile>,
    /// Every open draft, saved or not.
    pub drafts: Vec<DraftTab>,
    /// The draft being edited.
    pub draft: Option<DraftView>,
    /// A question to put to the user before anything else happens.
    pub question: Option<QuestionView>,
    /// The last apply's or return to stock's result, item by item (GUI-3).
    pub result: Option<ResultView>,
    /// The profile manager: every profile file, and autostart.
    pub manager: ManagerView,
    /// An administrator prompt being waited on, what came of it, or why a tray action didn't
    /// happen.
    pub notice: Option<NoticeView>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DeviceChoice {
    pub id: String,
    /// Its name and ID, as the picker shows it.
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DraftTab {
    pub index: usize,
    pub name: String,
    /// Its file, when it has one: the picker lists it as the draft, not as a file to open.
    pub file: Option<String>,
    pub unsaved: bool,
    pub current: bool,
}

/// The draft being edited.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DraftView {
    pub name: String,
    pub file: Option<String>,
    /// It differs from its file, or has none: closing the window keeps it, quitting asks first.
    pub unsaved: bool,
    /// Its state in words: saved where, or not.
    pub state: String,
    /// Which GPUs it targets, in words.
    pub applies_to: String,
    /// The GPUs the service manages that it applies to.
    pub matches: Vec<String>,
    pub power: PowerControl,
    pub core_offset: OffsetControl,
    pub memory_offset: OffsetControl,
    /// The fans: their mode, and the curve editor (FAN-1).
    pub fan: FanControl,
}

/// The power limit's slider (TUN-1), bounded by the driver's range and the policy cap (TUN-4).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PowerControl {
    /// Whether the profile sets it. When it doesn't, applying leaves the power limit as it is.
    pub set: bool,
    pub unit: PowerUnit,
    /// The profile's value; while it isn't set, stock, or the bottom of the range when stock isn't known.
    pub value: f32,
    pub min: f32,
    pub max: f32,
    /// The stock limit in this unit: 100 %, or the card's default watts. `None` in watts when
    /// the driver doesn't say what its default is.
    pub stock: Option<f32>,
    /// Whether it can be changed: there is a GPU to bound it, and its limit is adjustable.
    pub available: bool,
    /// Where the bounds come from, or why it can't be changed.
    pub bounds: String,
    /// The profile's value is outside the bounds, so the service would refuse it.
    pub warning: Option<String>,
}

/// A clock offset's slider (TUN-2), bounded by the driver's range and the policy cap (TUN-4).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OffsetControl {
    pub set: bool,
    /// The profile's offset in MHz, or 0 while it isn't set.
    pub value: i32,
    pub min: i32,
    pub max: i32,
    pub available: bool,
    pub bounds: String,
    pub warning: Option<String>,
}

/// A question for the user, with the answers to offer.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct QuestionView {
    pub number: u64,
    pub title: String,
    pub text: String,
    pub choices: Vec<Choice>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Choice {
    pub answer: Answer,
    pub label: String,
}

/// A GPU as the picker and the results name it.
pub(crate) fn label(info: &DeviceInfo) -> String {
    format!("{} ({})", info.name, info.id)
}

/// The GPUs the service manages that `profile` applies to.
pub(crate) fn matching<'a>(profile: &Profile, devices: &'a [DeviceStatus]) -> Vec<&'a DeviceStatus> {
    devices.iter().filter(|d| profile.target.matches(&d.info)).collect()
}

/// An inclusive range a slider stops at, and whether a policy cap narrowed it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Bounds {
    pub min: i32,
    pub max: i32,
    pub capped: bool,
}

/// Why a control can't be changed.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Unavailable {
    Unreachable,
    NoGpu,
    NoCapabilities,
    NotAdjustable,
    /// The GPUs it applies to have no value in common.
    NoCommonRange,
}

impl Unavailable {
    fn words(&self, what: &str) -> String {
        match self {
            Unavailable::Unreachable => "The service can't be reached.".into(),
            Unavailable::NoGpu => "It applies to no GPU the service manages.".into(),
            Unavailable::NoCapabilities => "The service couldn't read this GPU's limits.".into(),
            Unavailable::NotAdjustable => format!("The {what} isn't adjustable on this GPU."),
            Unavailable::NoCommonRange => {
                format!("No {what} suits every GPU it applies to: give it one GPU to target.")
            }
        }
    }
}

/// The range that suits every one of `devices`: the intersection of the bounds `per` gives for
/// each one's capabilities (its driver range, already narrowed by any policy cap).
fn common<F>(devices: &[&DeviceStatus], per: F) -> Result<Bounds, Unavailable>
where
    F: Fn(&Capabilities) -> Option<Bounds>,
{
    if devices.is_empty() {
        return Err(Unavailable::NoGpu);
    }
    let mut out: Option<Bounds> = None;
    for d in devices {
        let caps = d.capabilities.as_ref().ok_or(Unavailable::NoCapabilities)?;
        let b = per(caps).ok_or(Unavailable::NotAdjustable)?;
        out = Some(match out {
            None => b,
            Some(o) => Bounds { min: o.min.max(b.min), max: o.max.min(b.max), capped: o.capped || b.capped },
        });
    }
    match out {
        Some(b) if b.min <= b.max => Ok(b),
        _ => Err(Unavailable::NoCommonRange),
    }
}

/// The power limit's bounds on one GPU, in `unit`.
fn power_bounds(caps: &Capabilities, unit: PowerUnit, cap_percent: Option<f32>) -> Option<Bounds> {
    let pl = caps.power_limit?;
    let default = f64::from(pl.default.0);
    if default <= 0.0 {
        return None;
    }
    let (min, mut max, cap) = match unit {
        PowerUnit::Percent => (
            (f64::from(pl.min.0) * 100.0 / default).ceil(),
            (f64::from(pl.max.0) * 100.0 / default).floor(),
            cap_percent.map(|p| f64::from(p).floor()),
        ),
        PowerUnit::Watts => (
            (f64::from(pl.min.0) / 1000.0).ceil(),
            (f64::from(pl.max.0) / 1000.0).floor(),
            // The tuner rounds the cap to the milliwatt; a whole watt below it is always inside.
            cap_percent.map(|p| ((default * f64::from(p) / 100.0).round() / 1000.0).floor()),
        ),
    };
    let capped = cap.is_some_and(|c| c < max);
    if let Some(c) = cap {
        max = max.min(c);
    }
    Some(Bounds { min: min as i32, max: max as i32, capped })
}

fn offset_bounds(caps: &Capabilities, domain: ClockDomain, cap: Option<i32>) -> Option<Bounds> {
    let range = caps.offset(domain)?;
    let (mut min, mut max) = (range.min.0, range.max.0);
    let mut capped = false;
    if let Some(c) = cap.map(i32::unsigned_abs).and_then(|c| i32::try_from(c).ok()) {
        capped = -c > min || c < max;
        min = min.max(-c);
        max = max.min(c);
    }
    Some(Bounds { min, max, capped })
}

/// The stock power limit in `unit`, on the first GPU the draft applies to: `None` in watts when
/// no such GPU reports one.
fn stock(devices: &[&DeviceStatus], unit: PowerUnit) -> Option<f32> {
    match unit {
        PowerUnit::Percent => Some(100.0),
        PowerUnit::Watts => devices
            .iter()
            .find_map(|d| d.capabilities.as_ref()?.power_limit)
            .map(|pl| (pl.default.0 as f32 / 1000.0).round())
            .filter(|&w| w > 0.0),
    }
}

/// Local drafts use driver bounds when policy is unavailable. Only a valid policy
/// can enable Apply, independently of the values a draft can hold.
pub(crate) fn power_range(
    devices: Option<&[&DeviceStatus]>,
    unit: PowerUnit,
    policy: Option<PolicyCaps>,
) -> Result<Bounds, Unavailable> {
    let cap = policy.and_then(|p| p.max_power_percent);
    common(devices.ok_or(Unavailable::Unreachable)?, |c| power_bounds(c, unit, cap))
}

pub(crate) fn offset_range(
    devices: Option<&[&DeviceStatus]>,
    domain: ClockDomain,
    policy: Option<PolicyCaps>,
) -> Result<Bounds, Unavailable> {
    let cap = policy.and_then(|p| match domain {
        ClockDomain::Core => p.max_core_offset_mhz,
        ClockDomain::Memory => p.max_memory_offset_mhz,
    });
    common(devices.ok_or(Unavailable::Unreachable)?, |c| offset_bounds(c, domain, cap))
}

/// Converts the power limit to `to`, at the stock limit of the first GPU it applies to.
pub(crate) fn convert_power(value: f32, to: PowerUnit, devices: &[&DeviceStatus]) -> Option<f32> {
    let watts = stock(devices, PowerUnit::Watts)?;
    Some(match to {
        PowerUnit::Watts => (value * watts / 100.0).round(),
        PowerUnit::Percent => (value * 100.0 / watts).round(),
    })
}

fn unit_text(unit: PowerUnit, v: f32) -> String {
    match unit {
        PowerUnit::Percent => format!("{v} %"),
        PowerUnit::Watts => format!("{v} W"),
    }
}

fn mhz(v: i32) -> String {
    if v > 0 { format!("+{v} MHz") } else { format!("{v} MHz") }
}

/// Where the bounds come from, in words.
fn source(b: &Bounds, several: bool, cap: &str) -> String {
    let range = if several { "the range every GPU it applies to allows" } else { "the driver's range" };
    if b.capped { format!("{range}, capped by your service config at {cap}") } else { range.into() }
}

impl TuningView {
    pub(crate) fn build(
        tuning: &Tuning,
        devices: Option<&[DeviceStatus]>,
        policy: Option<PolicyCaps>,
        profiles: Vec<ProfileFile>,
        manager: ManagerView,
        notice: Option<NoticeView>,
    ) -> Self {
        let choices = devices
            .unwrap_or_default()
            .iter()
            .map(|d| DeviceChoice { id: d.info.id.to_string(), label: label(&d.info) })
            .collect();
        TuningView {
            enabled: devices.is_some(),
            can_apply: devices.is_some() && policy.is_some(),
            devices: choices,
            selected: tuning.selected.as_ref().map(ToString::to_string),
            profiles,
            drafts: tuning
                .drafts
                .iter()
                .enumerate()
                .map(|(index, d)| DraftTab {
                    index,
                    name: d.profile.name.clone(),
                    file: d.file.clone(),
                    unsaved: d.unsaved(),
                    current: tuning.current == Some(index),
                })
                .collect(),
            draft: tuning.draft().map(|d| DraftView::build(d, devices, policy, tuning.selected.as_ref())),
            question: tuning
                .question
                .as_ref()
                .map(|q| QuestionView::from_question(q, tuning.questions_asked)),
            result: tuning.result.as_ref().map(ApplyResult::view),
            manager,
            notice,
        }
    }
}

impl DraftView {
    fn build(
        draft: &Draft,
        devices: Option<&[DeviceStatus]>,
        policy: Option<PolicyCaps>,
        selected: Option<&DeviceId>,
    ) -> Self {
        let p = &draft.profile;
        let matched = devices.map(|all| matching(p, all));
        let several = matched.as_ref().is_some_and(|m| m.len() > 1);
        let matched_ref = matched.as_deref();
        let mut state = match (&draft.file, draft.unsaved()) {
            (None, _) => "Not saved yet".to_string(),
            (Some(f), true) => format!("Unsaved changes to {f}"),
            (Some(f), false) => format!("Saved in {f}"),
        };
        if devices.is_some() && policy.is_none() {
            state += ". Editing only. Policy limits are unavailable, so the sliders show driver limits.";
        }
        DraftView {
            name: p.name.clone(),
            file: draft.file.clone(),
            unsaved: draft.unsaved(),
            state,
            applies_to: applies_to(p, devices.unwrap_or_default()),
            matches: matched_ref.unwrap_or_default().iter().map(|d| label(&d.info)).collect(),
            power: power_control(draft, matched_ref, several, policy),
            core_offset: offset_control(
                p.clocks.core_offset_mhz,
                offset_range(matched_ref, ClockDomain::Core, policy),
                several,
                "core offset",
                policy.and_then(|p| p.max_core_offset_mhz),
            ),
            memory_offset: offset_control(
                p.clocks.memory_offset_mhz,
                offset_range(matched_ref, ClockDomain::Memory, policy),
                several,
                "memory offset",
                policy.and_then(|p| p.max_memory_offset_mhz),
            ),
            fan: FanControl::build(draft, matched_ref, selected),
        }
    }
}

fn power_control(
    draft: &Draft,
    matched: Option<&[&DeviceStatus]>,
    several: bool,
    policy: Option<PolicyCaps>,
) -> PowerControl {
    let unit = draft.unit();
    let stock = stock(matched.unwrap_or_default(), unit);
    let value = match draft.profile.power {
        Some(PowerSetting::Percent(v) | PowerSetting::Watts(v)) => Some(v),
        None => None,
    };
    let range = power_range(matched, unit, policy);
    let cap =
        policy.and_then(|p| p.max_power_percent).map_or_else(String::new, |c| format!("{c} % of stock"));
    let (available, min, max, bounds) = match &range {
        Ok(b) => (
            true,
            b.min as f32,
            b.max as f32,
            format!(
                "From {} to {}: {}.",
                unit_text(unit, b.min as f32),
                unit_text(unit, b.max as f32),
                source(b, several, &cap)
            ),
        ),
        Err(why) => (false, 0.0, 0.0, why.words("power limit")),
    };
    let warning = match (value, &range) {
        (Some(v), Ok(b)) if v < b.min as f32 || v > b.max as f32 => Some(format!(
            "The profile sets {}, outside these bounds: the service will refuse it.",
            unit_text(unit, v)
        )),
        (Some(_), Err(Unavailable::NotAdjustable | Unavailable::NoCommonRange)) => {
            Some("The profile sets a power limit this GPU can't take: the service will refuse it.".into())
        }
        _ => None,
    };
    PowerControl {
        set: value.is_some(),
        unit,
        value: value.or(stock).unwrap_or(min),
        min,
        max,
        stock,
        available,
        bounds,
        warning,
    }
}

fn offset_control(
    value: Option<i32>,
    range: Result<Bounds, Unavailable>,
    several: bool,
    what: &str,
    cap: Option<i32>,
) -> OffsetControl {
    let cap = cap.map_or_else(String::new, |c| format!("±{} MHz", c.unsigned_abs()));
    let (available, min, max, bounds) = match &range {
        Ok(b) => (
            true,
            b.min,
            b.max,
            format!("From {} to {}: {}.", mhz(b.min), mhz(b.max), source(b, several, &cap)),
        ),
        Err(why) => (false, 0, 0, why.words(what)),
    };
    let warning = match (value, &range) {
        (Some(v), Ok(b)) if v < b.min || v > b.max => {
            Some(format!("The profile sets {}, outside these bounds: the service will refuse it.", mhz(v)))
        }
        (Some(_), Err(Unavailable::NotAdjustable | Unavailable::NoCommonRange)) => {
            Some(format!("The profile sets a {what} this GPU can't take: the service will refuse it."))
        }
        _ => None,
    };
    OffsetControl { set: value.is_some(), value: value.unwrap_or(0), min, max, available, bounds, warning }
}

/// Which GPUs a profile targets, in words.
fn applies_to(p: &Profile, devices: &[DeviceStatus]) -> String {
    let t = &p.target;
    match (&t.id, &t.name_contains) {
        (Some(id), _) => match devices.iter().find(|d| d.info.id == *id) {
            Some(d) => format!("Only {}", label(&d.info)),
            None => format!("Only the GPU {id}, which the service doesn't manage now"),
        },
        (None, Some(needle)) => format!("Every GPU whose name contains \"{needle}\""),
        (None, None) => "Every GPU".into(),
    }
}

impl QuestionView {
    fn from_question(q: &Question, number: u64) -> Self {
        let choice = |answer, label: &str| Choice { answer, label: label.into() };
        match q {
            Question::ApplyToSeveral { devices, profile } => QuestionView {
                number,
                title: format!("Apply to {} GPUs?", devices.len()),
                text: format!("\"{}\" applies to {}. Apply it to all of them?", profile.name, list(devices)),
                choices: vec![
                    choice(Answer::Confirm, "Apply to all of them"),
                    choice(Answer::Cancel, "Cancel"),
                ],
            },
            Question::OverwriteHandEdited { file } => QuestionView {
                number,
                title: format!("Overwrite {file}?"),
                text: format!(
                    "{file} has text the GUI didn't write, such as comments or your own formatting. Saving rewrites it in the GUI's format and loses that text. Save a copy instead to keep the file as it is."
                ),
                choices: vec![
                    choice(Answer::Confirm, "Overwrite"),
                    choice(Answer::SaveAsCopy, "Save as copy"),
                    choice(Answer::Cancel, "Cancel"),
                ],
            },
            Question::RenameHandEdited { file, name } => QuestionView {
                number,
                title: format!("Rename {file}?"),
                text: format!(
                    "{file} has text the GUI didn't write, such as comments or your own formatting. Renaming it to \"{name}\" rewrites it in the GUI's format and loses that text. Save a renamed copy instead to keep the file as it is."
                ),
                choices: vec![
                    choice(Answer::Confirm, "Rename it"),
                    choice(Answer::SaveAsCopy, "Save a renamed copy"),
                    choice(Answer::Cancel, "Cancel"),
                ],
            },
            Question::Delete { file, rules } => QuestionView {
                number,
                title: format!("Delete {file}?"),
                text: format!(
                    "{file} is deleted from your profile folder. A GPU it was applied to keeps its settings, and a startup profile set from it stays set: the service keeps its own copy. If it's open in the tuning panel, it stays open there, unsaved.{}",
                    if rules.is_empty() {
                        String::new()
                    } else {
                        format!(" The app rules for {} apply it, so they're removed with it.", list(rules))
                    }
                ),
                choices: vec![choice(Answer::Confirm, "Delete it"), choice(Answer::Cancel, "Cancel")],
            },
            Question::StartupWarning { name, warning, .. } => QuestionView {
                number,
                title: format!("Use {name} at startup anyway?"),
                text: format!("{warning} Use it at startup anyway?"),
                choices: vec![
                    choice(Answer::Confirm, "Use it at startup anyway"),
                    choice(Answer::Cancel, "Cancel"),
                ],
            },
            Question::ApplyAnyway { risk, .. } => QuestionView {
                number,
                title: "Apply anyway?".into(),
                text: risk.clone(),
                choices: vec![
                    choice(Answer::Confirm, "Apply anyway, once"),
                    choice(Answer::Cancel, "Cancel"),
                ],
            },
            Question::Close { name, .. } => QuestionView {
                number,
                title: format!("Close {name} without saving?"),
                text: format!("{name} has changes you haven't saved. Closing it discards them."),
                choices: vec![
                    choice(Answer::Confirm, "Close and discard them"),
                    choice(Answer::Cancel, "Cancel"),
                ],
            },
            Question::Quit { unsaved } => QuestionView {
                number,
                title: "Quit with unsaved changes?".into(),
                text: format!(
                    "You have unsaved changes to {}. Quitting discards them. Your fans and settings carry on under the service either way.",
                    list(unsaved)
                ),
                choices: vec![
                    choice(Answer::Confirm, "Quit and discard them"),
                    choice(Answer::Cancel, "Cancel"),
                ],
            },
        }
    }
}

/// `a`, `a and b`, `a, b and c`.
pub(crate) fn list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

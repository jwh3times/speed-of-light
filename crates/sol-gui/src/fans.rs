//! The fan-curve editor: the draft's fan mode (FAN-1), its curve's points and tuning (FAN-2,
//! FAN-3), and what the editor draws from the GPUs it applies to: the driver's minimum duty as a
//! floor (FAN-5), the critical band and a live marker.
//!
//! There are no fan rules here. Every edit is checked with the profile validation the service runs
//! (`sol_core::profile::Profile::validate`), so a refusal is the service's own words, and the
//! critical band is the one the tuner enforces (`sol_core::tuner::curve_tuning`). The frontend
//! only draws what [`FanControl`] says.

use crate::tuning::{Draft, label};
use serde::{Deserialize, Serialize};
use sol_core::device::{DeviceId, FanCaps};
use sol_core::fan::FanTuning;
use sol_core::profile::{FanSetting, Profile, ProfileError};
use sol_core::tuner::curve_tuning;
use sol_core::units::{Celsius, Percent};
use sol_ipc::DeviceStatus;

/// Who drives the fans when the draft applies (FAN-1), or `Unset` to leave them as they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FanModeChoice {
    Unset,
    Firmware,
    Fixed,
    Curve,
}

impl FanModeChoice {
    const ALL: [FanModeChoice; 4] =
        [FanModeChoice::Unset, FanModeChoice::Firmware, FanModeChoice::Fixed, FanModeChoice::Curve];

    /// The mode a profile's fan setting is in.
    fn of(fan: Option<&FanSetting>) -> Self {
        match fan {
            None => FanModeChoice::Unset,
            Some(FanSetting::Auto) => FanModeChoice::Firmware,
            Some(FanSetting::Fixed { .. }) => FanModeChoice::Fixed,
            Some(FanSetting::Curve { .. }) => FanModeChoice::Curve,
        }
    }

    fn label(self) -> &'static str {
        match self {
            FanModeChoice::Unset => "Leave as they are",
            FanModeChoice::Firmware => "Firmware control",
            FanModeChoice::Fixed => "Fixed duty",
            FanModeChoice::Curve => "Curve",
        }
    }
}

/// One of a curve's [`FanTuning`] fields, as the Advanced section edits it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FanTuningField {
    Hysteresis,
    RampDown,
    RampUp,
    CriticalTemp,
    SensorFailReadings,
}

/// The curve a draft starts with: the one in the profile documentation.
const DEFAULT_CURVE: [(f32, f32); 4] = [(40.0, 30.0), (60.0, 45.0), (75.0, 70.0), (85.0, 100.0)];
const DEFAULT_DUTY: f32 = 50.0;
/// The temperatures the editor always shows, whatever the curve's points.
const AXIS: (f32, f32) = (20.0, 100.0);

/// What a draft's fans were set to before the mode switched away, so switching back finds them.
/// It isn't part of the profile: only the mode in force is saved or applied.
#[derive(Debug, Clone, Default)]
pub(crate) struct FanMemory {
    curve: Option<(Vec<(f32, f32)>, FanTuning)>,
    duty: Option<Percent>,
}

impl FanMemory {
    fn keep(&mut self, fan: Option<&FanSetting>) {
        match fan {
            Some(FanSetting::Curve { points, tuning }) => self.curve = Some((points.clone(), tuning.clone())),
            Some(FanSetting::Fixed { duty }) => self.duty = Some(*duty),
            _ => {}
        }
    }
}

/// Everything the fan part of the tuning panel shows.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FanControl {
    pub mode: FanModeChoice,
    /// Every mode, in the order to offer them, and whether it can be chosen now.
    pub modes: Vec<ModeOption>,
    /// What the draft does with the fans, in words.
    pub summary: String,
    /// Whether every GPU it applies to has fan control.
    pub available: bool,
    /// Why it isn't available, when it isn't.
    pub note: Option<String>,
    /// The profile sets the fans where the service will refuse it.
    pub warning: Option<String>,
    /// The fixed duty's slider, while the mode is `fixed`.
    pub fixed: Option<FixedDuty>,
    /// The curve editor, while the mode is `curve`.
    pub curve: Option<CurveView>,
    /// The driver's minimum duty (FAN-5), when a GPU it applies to reports one.
    pub floor: Option<Floor>,
    /// Where the card is now, when its temperature can be read.
    pub marker: Option<Marker>,
    /// The card's temperature and duty now in words, or why they can't be shown.
    pub now: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModeOption {
    pub mode: FanModeChoice,
    pub label: String,
    /// Whether it can be chosen: while the service answers, and, but for leaving the fans as they
    /// are, only where every GPU the draft applies to has fan control. The mode in force always is.
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FixedDuty {
    pub value: f32,
    pub min: f32,
    pub max: f32,
}

/// The curve as the editor draws it: temperature across, duty (0 to 100 %) up.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CurveView {
    pub points: Vec<PointView>,
    /// The temperatures the editor shows.
    pub min_temp: f32,
    pub max_temp: f32,
    /// From here to `max_temp` the fans run at 100 % (FAN-2).
    pub critical: Critical,
    /// The Advanced section: every [`FanTuning`] field.
    pub tuning: Vec<TuningFieldView>,
}

/// One point, and how far it can be dragged and keep the curve valid: between its neighbours,
/// in whole degrees and whole percent.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PointView {
    pub temp: f32,
    pub duty: f32,
    /// The point in words, for a screen reader.
    pub label: String,
    pub min_temp: f32,
    pub max_temp: f32,
    pub min_duty: f32,
    pub max_duty: f32,
    /// It is below the driver's minimum, so the fans run at the floor there.
    pub raised: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Critical {
    pub temp: f32,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Floor {
    pub duty: f32,
    pub text: String,
}

/// The card's temperature now, and its fans' duty when the driver reports one.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Marker {
    pub temp: f32,
    pub duty: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TuningFieldView {
    pub field: FanTuningField,
    pub label: String,
    /// `None` only for an optional field left empty.
    pub value: Option<f32>,
    pub unit: String,
    pub help: String,
    /// Whether it can be left empty.
    pub optional: bool,
}

/// A fan setting the service would refuse, in sol-core's words.
fn refused(why: impl std::fmt::Display) -> String {
    format!("The service would refuse that: {why}.")
}

/// The profile validation's issues, as one line.
fn refusal(e: ProfileError) -> String {
    match e {
        ProfileError::Invalid(issues) => refused(issues.join("; ")),
        ProfileError::Parse(e) => refused(e),
    }
}

/// Put `fan` in the draft if the service's validation accepts it; otherwise leave the draft as it
/// is and say why. The draft's power and clocks are left out of the check, so they can't be the
/// reason; its name and schema, checked when it was made or opened, stay in.
fn set(draft: &mut Draft, fan: Option<FanSetting>) -> Result<(), String> {
    let check =
        Profile { fan: fan.clone(), power: None, clocks: Default::default(), ..draft.profile.clone() };
    check.validate().map_err(refusal)?;
    draft.fan_memory.keep(draft.profile.fan.as_ref());
    draft.profile.fan = fan;
    Ok(())
}

fn curve(draft: &Draft) -> Result<(Vec<(f32, f32)>, FanTuning), String> {
    match &draft.profile.fan {
        Some(FanSetting::Curve { points, tuning }) => Ok((points.clone(), tuning.clone())),
        _ => Err("The fans aren't set to a curve.".into()),
    }
}

fn set_curve(draft: &mut Draft, points: Vec<(f32, f32)>, tuning: FanTuning) -> Result<(), String> {
    set(draft, Some(FanSetting::Curve { points, tuning }))
}

pub(crate) fn set_mode(draft: &mut Draft, mode: FanModeChoice) -> Result<(), String> {
    let memory = draft.fan_memory.clone();
    let fan = match mode {
        FanModeChoice::Unset => None,
        FanModeChoice::Firmware => Some(FanSetting::Auto),
        FanModeChoice::Fixed => match &draft.profile.fan {
            Some(f @ FanSetting::Fixed { .. }) => Some(f.clone()),
            _ => Some(FanSetting::Fixed {
                duty: memory.duty.unwrap_or_else(|| Percent::clamped(DEFAULT_DUTY)),
            }),
        },
        FanModeChoice::Curve => match &draft.profile.fan {
            Some(f @ FanSetting::Curve { .. }) => Some(f.clone()),
            _ => {
                let (points, tuning) =
                    memory.curve.unwrap_or_else(|| (DEFAULT_CURVE.to_vec(), FanTuning::default()));
                Some(FanSetting::Curve { points, tuning })
            }
        },
    };
    set(draft, fan)
}

pub(crate) fn set_duty(draft: &mut Draft, duty: f32) -> Result<(), String> {
    if !matches!(draft.profile.fan, Some(FanSetting::Fixed { .. })) {
        return Err("The fans aren't set to a fixed duty.".into());
    }
    let duty = Percent::new(duty).map_err(refused)?;
    set(draft, Some(FanSetting::Fixed { duty }))
}

fn point_index(points: &[(f32, f32)], index: usize) -> Result<(), String> {
    if index < points.len() { Ok(()) } else { Err(format!("The curve has no point {}.", index + 1)) }
}

pub(crate) fn set_point(draft: &mut Draft, index: usize, temp: f32, duty: f32) -> Result<(), String> {
    let (mut points, tuning) = curve(draft)?;
    point_index(&points, index)?;
    points[index] = (temp, duty);
    set_curve(draft, points, tuning)
}

/// Add a point at `temp`, in temperature order.
pub(crate) fn add_point(draft: &mut Draft, temp: f32, duty: f32) -> Result<(), String> {
    let (mut points, tuning) = curve(draft)?;
    let at = points.iter().position(|&(t, _)| t > temp).unwrap_or(points.len());
    points.insert(at, (temp, duty));
    set_curve(draft, points, tuning)
}

/// Add a point halfway between point `index` and the next one (the one before, for the last), on
/// the curve, in whole degrees and percent.
pub(crate) fn add_point_after(draft: &mut Draft, index: usize) -> Result<(), String> {
    let (points, _) = curve(draft)?;
    point_index(&points, index)?;
    let (a, b) = match (points.get(index), points.get(index + 1)) {
        (Some(&a), Some(&b)) => (a, b),
        (Some(&b), None) if index > 0 => (points[index - 1], b),
        _ => return Err("The curve has no neighbour to add a point beside.".into()),
    };
    let temp = ((a.0 + b.0) / 2.0).round();
    let frac = if b.0 > a.0 { (temp - a.0) / (b.0 - a.0) } else { 0.0 };
    add_point(draft, temp, (a.1 + frac * (b.1 - a.1)).round())
}

pub(crate) fn remove_point(draft: &mut Draft, index: usize) -> Result<(), String> {
    let (mut points, tuning) = curve(draft)?;
    point_index(&points, index)?;
    points.remove(index);
    set_curve(draft, points, tuning)
}

pub(crate) fn set_tuning(draft: &mut Draft, field: FanTuningField, value: Option<f32>) -> Result<(), String> {
    let (points, mut tuning) = curve(draft)?;
    let needed = || format!("The {} needs a value.", field_words(field).0.to_lowercase());
    match field {
        FanTuningField::RampUp => tuning.ramp_up_per_sec = value,
        FanTuningField::Hysteresis => tuning.hysteresis = Celsius(value.ok_or_else(needed)?),
        FanTuningField::RampDown => tuning.ramp_down_per_sec = value.ok_or_else(needed)?,
        FanTuningField::CriticalTemp => tuning.critical_temp = Celsius(value.ok_or_else(needed)?),
        FanTuningField::SensorFailReadings => {
            let v = value.ok_or_else(needed)?;
            if !(v.is_finite() && v >= 0.0 && v.fract() == 0.0 && v <= u32::MAX as f32) {
                return Err("The sensor-failure threshold is a whole number of readings.".into());
            }
            tuning.sensor_fail_ticks = v as u32;
        }
    }
    set_curve(draft, points, tuning)
}

/// Label, unit and help for each field.
fn field_words(field: FanTuningField) -> (&'static str, &'static str, &'static str) {
    match field {
        FanTuningField::Hysteresis => (
            "Hysteresis",
            "°C",
            "The fans slow down only once the temperature has fallen this far, so they don't hunt around a bend in the curve.",
        ),
        FanTuningField::RampDown => ("Ramp-down rate", "% a second", "How fast the fans may slow down."),
        FanTuningField::RampUp => (
            "Ramp-up rate",
            "% a second",
            "How fast the fans may speed up. Leave it empty to go straight to the curve's speed.",
        ),
        FanTuningField::CriticalTemp => (
            "Critical temperature",
            "°C",
            "At or above it the fans run at 100 %, whatever the curve says. The service lowers it to the GPU's slowdown temperature.",
        ),
        FanTuningField::SensorFailReadings => (
            "Sensor-failure threshold",
            "readings",
            "Failed temperature readings in a row, one a second, before the fans go back to firmware control.",
        ),
    }
}

fn tuning_fields(t: &FanTuning) -> Vec<TuningFieldView> {
    [
        (FanTuningField::Hysteresis, Some(t.hysteresis.0)),
        (FanTuningField::RampDown, Some(t.ramp_down_per_sec)),
        (FanTuningField::RampUp, t.ramp_up_per_sec),
        (FanTuningField::CriticalTemp, Some(t.critical_temp.0)),
        (FanTuningField::SensorFailReadings, Some(t.sensor_fail_ticks as f32)),
    ]
    .into_iter()
    .map(|(field, value)| {
        let (label, unit, help) = field_words(field);
        TuningFieldView {
            field,
            label: label.into(),
            value,
            unit: unit.into(),
            help: help.into(),
            optional: field == FanTuningField::RampUp,
        }
    })
    .collect()
}

fn pct(v: f32) -> String {
    format!("{v} %")
}

fn deg(v: f32) -> String {
    format!("{v} °C")
}

/// The fan setting in words.
pub(crate) fn summary(f: Option<&FanSetting>) -> String {
    match f {
        None => "Not set: applying it leaves the fans as they are.".into(),
        Some(FanSetting::Auto) => "Firmware control.".into(),
        Some(FanSetting::Fixed { duty }) => format!("Fixed at {duty}."),
        Some(FanSetting::Curve { points, .. }) => format!("A curve of {} points.", points.len()),
    }
}

impl FanControl {
    /// `matched` is the GPUs the draft applies to, or `None` while the service can't be reached;
    /// `selected` is the picker's GPU, whose temperature the marker shows when the draft applies
    /// to it.
    pub(crate) fn build(
        draft: &Draft,
        matched: Option<&[&DeviceStatus]>,
        selected: Option<&DeviceId>,
    ) -> Self {
        let fan = draft.profile.fan.as_ref();
        let mode = FanModeChoice::of(fan);
        let devices = matched.unwrap_or_default();
        let without: Vec<String> = devices
            .iter()
            .filter(|d| d.capabilities.as_ref().is_none_or(|c| c.fans.is_none()))
            .map(|d| label(&d.info))
            .collect();
        let note = match matched {
            None => Some("The service can't be reached.".to_string()),
            Some([]) => Some("It applies to no GPU the service manages.".to_string()),
            Some(_) if !without.is_empty() => {
                Some(format!("No fan control on {}.", crate::tuning::list(&without)))
            }
            Some(_) => None,
        };
        let available = note.is_none();
        let warning = (fan.is_some() && !without.is_empty()).then(|| {
            "The profile sets the fans, but a GPU it applies to has no fan control: the service will refuse it there."
                .to_string()
        });
        let modes = FanModeChoice::ALL
            .into_iter()
            .map(|m| ModeOption {
                mode: m,
                label: m.label().into(),
                enabled: matched.is_some() && (available || m == FanModeChoice::Unset || m == mode),
            })
            .collect();
        let fan_caps: Vec<FanCaps> = devices.iter().filter_map(|d| d.capabilities.as_ref()?.fans).collect();
        let floor =
            fan_caps.iter().map(|f| f.min_duty.get()).reduce(f32::max).filter(|&d| d > 0.0).map(|duty| {
                Floor {
                    duty,
                    text: format!(
                        "The driver's minimum duty is {}: anything lower runs at {}.",
                        pct(duty),
                        pct(duty)
                    ),
                }
            });
        let shown = devices.iter().find(|d| Some(&d.info.id) == selected).or(devices.first());
        let (marker, now) = match shown.and_then(|d| marker(d)) {
            Some((m, now)) => (Some(m), now),
            None => (None, "The GPU's temperature can't be read now.".to_string()),
        };
        let fixed = match fan {
            Some(FanSetting::Fixed { duty }) => Some(FixedDuty { value: duty.get(), min: 0.0, max: 100.0 }),
            _ => None,
        };
        let curve = match fan {
            Some(FanSetting::Curve { points, tuning }) => {
                Some(curve_view(points, tuning, devices, &fan_caps))
            }
            _ => None,
        };
        FanControl {
            mode,
            modes,
            summary: summary(fan),
            available,
            note,
            warning,
            fixed,
            curve,
            floor,
            marker,
            now,
        }
    }
}

/// Where `d` is now, and that in words.
fn marker(d: &DeviceStatus) -> Option<(Marker, String)> {
    // Stale telemetry from a failed read isn't shown, as on the dashboard.
    if d.telemetry_error.is_some() {
        return None;
    }
    let t = d.telemetry.as_ref()?;
    let temp = t.gpu_temp?;
    let duty = t.fans.iter().find_map(|f| f.duty);
    // In whole degrees and percent, as the dashboard reads them: the marker is drawn exactly.
    let fans = duty.map_or_else(|| "fan duty n/a".to_string(), |d| format!("fans at {d}"));
    let marker = Marker { temp: temp.0, duty: duty.map(Percent::get) };
    Some((marker, format!("{} now: {temp}, {fans}.", label(&d.info))))
}

/// `fan_caps` is the fan limits of every GPU the curve applies to that has fan control.
fn curve_view(
    points: &[(f32, f32)],
    tuning: &FanTuning,
    devices: &[&DeviceStatus],
    fan_caps: &[FanCaps],
) -> CurveView {
    // The band the service enforces: the lowest critical temperature any GPU it applies to runs.
    let critical = devices
        .iter()
        .filter_map(|d| d.capabilities.as_ref())
        .map(|c| curve_tuning(tuning, c).critical_temp.0)
        .reduce(f32::min)
        .unwrap_or(tuning.critical_temp.0);
    let critical_text = if critical < tuning.critical_temp.0 {
        format!(
            "From {} the fans run at 100 %: your critical temperature of {}, lowered to the GPU's slowdown temperature.",
            deg(critical),
            deg(tuning.critical_temp.0)
        )
    } else {
        format!("From {} the fans run at 100 %: the critical temperature.", deg(critical))
    };
    let first = points.first().map_or(AXIS.0, |p| p.0);
    let last = points.last().map_or(AXIS.1, |p| p.0);
    let min_temp = AXIS.0.min(first.floor());
    let max_temp = AXIS.1.max(last.ceil()).max(critical.ceil() + 5.0);
    let views = points
        .iter()
        .enumerate()
        .map(|(i, &(temp, duty))| {
            let prev = i.checked_sub(1).and_then(|j| points.get(j));
            let next = points.get(i + 1);
            let (min_t, max_t) = ordered(
                prev.map_or(min_temp, |p| p.0.floor() + 1.0),
                next.map_or(max_temp, |n| n.0.ceil() - 1.0),
                temp,
            );
            let (min_d, max_d) =
                ordered(prev.map_or(0.0, |p| p.1.ceil()), next.map_or(100.0, |n| n.1.floor()), duty);
            // What the service will write for this duty: the driver's clamp, highest of every GPU.
            let runs_at = fan_caps.iter().map(|fc| fc.clamp(Percent::clamped(duty)).get()).reduce(f32::max);
            let raised = runs_at.is_some_and(|r| r > duty);
            let mut label = format!("Point {} of {}: {}, {}", i + 1, points.len(), deg(temp), pct(duty));
            if let (true, Some(r)) = (raised, runs_at) {
                label += &format!(", runs at {} (the driver's minimum)", pct(r));
            }
            PointView {
                temp,
                duty,
                label,
                min_temp: min_t,
                max_temp: max_t,
                min_duty: min_d,
                max_duty: max_d,
                raised,
            }
        })
        .collect();
    CurveView {
        points: views,
        min_temp,
        max_temp,
        critical: Critical { temp: critical, text: critical_text },
        tuning: tuning_fields(tuning),
    }
}

/// `(lo, hi)`, or the point's own value both ways when no whole number fits between its
/// neighbours.
fn ordered(lo: f32, hi: f32, own: f32) -> (f32, f32) {
    if lo <= hi { (lo, hi) } else { (own, own) }
}

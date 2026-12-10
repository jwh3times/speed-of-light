//! The fan-curve editor's behaviour in the GUI core: the draft's fan mode, editing a curve's
//! points and its tuning, what the editor draws from the GPU's capabilities and telemetry, and
//! that every refusal is `sol-core`'s own. Against the real `Service` on simulated GPUs over
//! in-memory streams, with a temporary profile folder. No hardware.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use sol_core::backend::GpuDevice;
use sol_core::compat::CompatMatrix;
use sol_core::fan::{FanCurve, FanTuning};
use sol_core::profile::{FanSetting, Profile};
use sol_core::sim::{SimConfig, SimulatedGpu};
use sol_core::units::Celsius;
use sol_gui::{DraftView, FanControl, FanModeChoice, FanTuningField, GuiCore, Unreachable, View};
use sol_ipc::{Request, Response};
use sol_service::Service;
use std::path::Path;
use tempfile::TempDir;

mod common;
use common::*;

/// A service on simulated GPUs, and a GUI connected to it that has polled once.
struct Setup {
    running: Running,
    gui: GuiCore<Duplex>,
    link: Duplex,
    root: TempDir,
    _state: TempDir,
}

impl Setup {
    fn draft(&self) -> DraftView {
        self.gui.tuning().draft.expect("a draft is open")
    }

    fn fan(&self) -> FanControl {
        self.draft().fan
    }

    fn points(&self) -> Vec<(f32, f32)> {
        self.fan().curve.expect("the draft sets a curve").points.iter().map(|p| (p.temp, p.duty)).collect()
    }

    fn file(&self, name: &str) -> String {
        std::fs::read_to_string(self.root.path().join("profiles").join(name)).unwrap()
    }

    /// The service stops answering, and the GUI notices at its next poll.
    async fn link_down(&mut self) {
        self.link.take_down(Unreachable::Stopped);
        self.gui.poll().await;
    }

    /// Run the service for `secs`, then poll, as the window's next second would.
    async fn run_and_poll(&mut self, secs: u32) -> View {
        self.running.run(secs);
        self.gui.poll().await
    }
}

async fn setup_with(running: impl FnOnce(&Path) -> Running) -> Setup {
    let state = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let running = running(state.path());
    running.run(1);
    let (mut gui, link) = gui_with_profiles(&running, &root.path().join("profiles"));
    gui.poll().await;
    Setup { running, gui, link, root, _state: state }
}

async fn setup(gpus: usize) -> Setup {
    setup_with(|dir| Running::new(dir, gpus)).await
}

/// One GPU, and a new draft for it that sets the default curve.
async fn with_curve() -> Setup {
    let mut s = setup(1).await;
    s.gui.new_draft("quiet").unwrap();
    s.gui.set_fan_mode(FanModeChoice::Curve).unwrap();
    s
}

// A curve that applies.

#[tokio::test]
async fn a_curve_made_in_the_draft_applies_and_becomes_the_gpus_fan_mode() {
    let mut s = with_curve().await;
    assert_eq!(s.points(), [(40.0, 30.0), (60.0, 45.0), (75.0, 70.0), (85.0, 100.0)]);
    s.gui.set_curve_point(1, 55.0, 50.0).unwrap();

    s.gui.apply().await.unwrap();

    let r = s.gui.tuning().result.expect("something was applied");
    assert!(r.all_applied, "{r:#?}");
    let items: Vec<_> = r.devices[0].items.iter().map(|i| (i.item.as_str(), i.label.as_str())).collect();
    assert_eq!(items, [("fan curve", "Applied")]);
    let view = s.run_and_poll(2).await;
    assert!(view.devices[0].fan_mode.starts_with("curve, now "), "{:?}", view.devices[0].fan_mode);
    assert!(!s.running.gpus[0].fans_on_firmware());

    // What applied is what the editor shows, and what Save writes.
    s.gui.save().unwrap();
    let saved = Profile::from_toml(&s.file("quiet.toml")).unwrap();
    let Some(FanSetting::Curve { points, .. }) = saved.fan else { panic!("{saved:#?}") };
    assert_eq!(points, [(40.0, 30.0), (55.0, 50.0), (75.0, 70.0), (85.0, 100.0)]);
}

// Refusals are sol-core's.

#[tokio::test]
async fn an_invalid_curve_is_refused_with_the_services_own_message_and_changes_nothing() {
    let mut s = with_curve().await;
    let before = s.points();

    // Out of range: the words are sol-core's `CurveError::DutyOutOfRange`.
    let sol_core_says = FanCurve::from_pairs(&[(40.0, 30.0), (60.0, 120.0)]).unwrap_err().to_string();
    assert_eq!(sol_core_says, "duty 120 is outside 0..=100");
    assert_eq!(
        s.gui.set_curve_point(1, 60.0, 120.0),
        Err("The service would refuse that: fan curve: duty 120 is outside 0..=100.".into())
    );
    assert_eq!(s.points(), before);

    // A point dragged past its neighbour.
    assert_eq!(
        s.gui.set_curve_point(1, 80.0, 45.0),
        Err("The service would refuse that: fan curve: point 3: temperatures must strictly increase.".into())
    );
    assert_eq!(
        s.gui.set_curve_point(2, 75.0, 40.0),
        Err(
            "The service would refuse that: fan curve: point 3: duty must not decrease as temperature rises."
                .into()
        )
    );

    // Too few points.
    s.gui.remove_curve_point(0).unwrap();
    s.gui.remove_curve_point(0).unwrap();
    assert_eq!(s.points(), [(75.0, 70.0), (85.0, 100.0)]);
    assert_eq!(
        s.gui.remove_curve_point(0),
        Err("The service would refuse that: fan curve: a fan curve needs at least 2 points.".into())
    );
    assert_eq!(s.points(), [(75.0, 70.0), (85.0, 100.0)]);
}

#[tokio::test]
async fn the_service_refuses_what_the_editor_refuses() {
    // The editor's check and the service's are one: the curve the editor refuses, sent to the
    // service anyway, is refused there in the same words.
    let mut s = with_curve().await;
    let editor_says = s.gui.set_curve_point(1, 80.0, 45.0).unwrap_err();

    let mut bad = Profile::from_toml("schema = 1\nname = \"p\"\n").unwrap();
    bad.fan = Some(FanSetting::Curve {
        points: vec![(40.0, 30.0), (80.0, 45.0), (75.0, 70.0), (85.0, 100.0)],
        tuning: Default::default(),
    });
    let response = s
        .running
        .service
        .lock()
        .unwrap()
        .handle(Request::ApplyProfile { profile: bad, allow_unverified: false });
    let Response::Error { message } = response else { panic!("{response:?}") };
    let issue = editor_says.strip_prefix("The service would refuse that: ").unwrap().trim_end_matches('.');
    assert_eq!(issue, "fan curve: point 3: temperatures must strictly increase");
    assert!(message.ends_with(issue), "the service said {message:?}; the editor said {editor_says:?}");
}

// Editing points.

#[tokio::test]
async fn a_point_drags_between_its_neighbours_and_no_further() {
    let mut s = with_curve().await;
    let curve = s.fan().curve.unwrap();
    assert_eq!((curve.min_temp, curve.max_temp), (20.0, 100.0));
    let bounds: Vec<_> =
        curve.points.iter().map(|p| (p.min_temp, p.max_temp, p.min_duty, p.max_duty)).collect();
    assert_eq!(
        bounds,
        [
            (20.0, 59.0, 0.0, 45.0),
            (41.0, 74.0, 30.0, 70.0),
            (61.0, 84.0, 45.0, 100.0),
            (76.0, 100.0, 70.0, 100.0)
        ]
    );

    // Each bound is a curve the service takes; one past it isn't.
    for (temp, duty) in [(41.0, 30.0), (74.0, 70.0)] {
        s.gui.set_curve_point(1, temp, duty).unwrap();
        s.gui.set_curve_point(1, 60.0, 45.0).unwrap();
    }
    for (temp, duty) in [(40.0, 45.0), (75.0, 45.0), (60.0, 29.0), (60.0, 71.0)] {
        assert!(s.gui.set_curve_point(1, temp, duty).is_err(), "({temp}, {duty}) was taken");
    }
    assert_eq!(s.points(), [(40.0, 30.0), (60.0, 45.0), (75.0, 70.0), (85.0, 100.0)]);
}

#[tokio::test]
async fn points_are_added_where_the_mouse_puts_them_or_between_two_from_the_keyboard() {
    let mut s = with_curve().await;

    s.gui.add_curve_point(50.0, 40.0).unwrap();
    assert_eq!(s.points(), [(40.0, 30.0), (50.0, 40.0), (60.0, 45.0), (75.0, 70.0), (85.0, 100.0)]);
    assert_eq!(
        s.gui.add_curve_point(55.0, 80.0),
        Err(
            "The service would refuse that: fan curve: point 4: duty must not decrease as temperature rises."
                .into()
        )
    );

    // Halfway to the next point, on the curve, in whole numbers.
    s.gui.add_curve_point_after(2).unwrap();
    assert_eq!(s.points()[3], (68.0, 58.0));
    // From the last point, halfway back to the one before.
    s.gui.add_curve_point_after(5).unwrap();
    assert_eq!(s.points()[5..], [(80.0, 85.0), (85.0, 100.0)]);

    s.gui.remove_curve_point(1).unwrap();
    assert_eq!(s.points()[..2], [(40.0, 30.0), (60.0, 45.0)]);
    assert_eq!(s.gui.remove_curve_point(9), Err("The curve has no point 10.".into()));
}

// Modes (FAN-1).

#[tokio::test]
async fn the_mode_switches_on_the_draft_and_each_mode_keeps_its_settings() {
    let mut s = setup(1).await;
    s.gui.new_draft("fans").unwrap();
    assert_eq!(s.fan().mode, FanModeChoice::Unset);
    assert_eq!(s.fan().summary, "Not set: applying it leaves the fans as they are.");

    s.gui.set_fan_mode(FanModeChoice::Curve).unwrap();
    s.gui.set_curve_point(0, 35.0, 25.0).unwrap();
    s.gui.set_fan_mode(FanModeChoice::Fixed).unwrap();
    let f = s.fan();
    assert_eq!((f.mode, f.summary.as_str(), f.curve), (FanModeChoice::Fixed, "Fixed at 50 %.", None));
    assert_eq!(f.fixed.map(|d| (d.value, d.min, d.max)), Some((50.0, 0.0, 100.0)));
    s.gui.set_fan_duty(65.0).unwrap();

    s.gui.set_fan_mode(FanModeChoice::Curve).unwrap();
    assert_eq!(s.points()[0], (35.0, 25.0), "the curve comes back as it was");
    s.gui.set_fan_mode(FanModeChoice::Firmware).unwrap();
    assert_eq!(s.fan().summary, "Firmware control.");
    s.gui.set_fan_mode(FanModeChoice::Fixed).unwrap();
    assert_eq!(s.fan().fixed.map(|d| d.value), Some(65.0), "so does the duty");

    assert_eq!(
        s.gui.set_fan_duty(101.0),
        Err("The service would refuse that: 101 is not a percentage in 0..=100.".into())
    );
    assert_eq!(s.fan().fixed.map(|d| d.value), Some(65.0));
    s.gui.set_fan_mode(FanModeChoice::Curve).unwrap();
    assert_eq!(s.gui.set_fan_duty(40.0), Err("The fans aren't set to a fixed duty.".into()));
}

#[tokio::test]
async fn switching_back_to_what_the_file_holds_is_no_unsaved_change() {
    let mut s = setup(1).await;
    s.gui.new_draft("fans").unwrap();
    s.gui.save().unwrap();

    s.gui.set_fan_mode(FanModeChoice::Curve).unwrap();
    assert!(s.draft().unsaved);
    s.gui.set_fan_mode(FanModeChoice::Unset).unwrap();
    assert!(!s.draft().unsaved);
}

#[tokio::test]
async fn a_fixed_duty_and_firmware_control_apply_as_the_gpus_fan_mode() {
    let mut s = setup(1).await;
    s.gui.new_draft("fans").unwrap();
    s.gui.set_fan_mode(FanModeChoice::Fixed).unwrap();
    s.gui.set_fan_duty(65.0).unwrap();

    s.gui.apply().await.unwrap();
    let view = s.run_and_poll(1).await;
    assert_eq!(view.devices[0].fan_mode, "fixed at 65 %");

    s.gui.set_fan_mode(FanModeChoice::Firmware).unwrap();
    s.gui.apply().await.unwrap();
    let view = s.run_and_poll(1).await;
    assert_eq!(view.devices[0].fan_mode, "firmware control");
    assert!(s.running.gpus[0].fans_on_firmware());
}

// What the editor draws.

#[tokio::test]
async fn the_drivers_minimum_duty_is_drawn_as_a_floor_that_raises_lower_points() {
    let mut s = with_curve().await;
    let floor = s.fan().floor.expect("the simulated GPU has a minimum duty");
    assert_eq!(
        (floor.duty, floor.text.as_str()),
        (30.0, "The driver's minimum duty is 30 %: anything lower runs at 30 %.")
    );

    s.gui.set_curve_point(0, 40.0, 20.0).unwrap();
    let p = &s.fan().curve.unwrap().points[0];
    assert!(p.raised);
    assert_eq!(p.label, "Point 1 of 4: 40 °C, 20 %, runs at 30 % (the driver's minimum)");
    let p = &s.fan().curve.unwrap().points[1];
    assert!(!p.raised);
    assert_eq!(p.label, "Point 2 of 4: 60 °C, 45 %");
}

#[tokio::test]
async fn the_critical_band_is_the_one_the_service_enforces() {
    let mut s = with_curve().await;
    // The default 90 °C lies past the simulated GPU's 88 °C slowdown, so the service runs 88 °C.
    let c = s.fan().curve.unwrap().critical;
    assert_eq!(
        (c.temp, c.text.as_str()),
        (
            88.0,
            "From 88 °C the fans run at 100 %: your critical temperature of 90 °C, lowered to the GPU's slowdown temperature."
        )
    );

    s.gui.set_fan_tuning(FanTuningField::CriticalTemp, Some(80.0)).unwrap();
    let c = s.fan().curve.unwrap().critical;
    assert_eq!(
        (c.temp, c.text.as_str()),
        (80.0, "From 80 °C the fans run at 100 %: the critical temperature.")
    );

    // Past the default axis, the axis grows to show the band.
    s.gui.set_fan_tuning(FanTuningField::CriticalTemp, Some(110.0)).unwrap();
    s.link_down().await;
    let curve = s.fan().curve.unwrap();
    assert_eq!((curve.critical.temp, curve.max_temp), (110.0, 115.0));
}

#[tokio::test]
async fn the_live_marker_shows_the_selected_gpus_temperature_and_duty() {
    let mut s = setup(2).await;
    // A profile for every GPU: the marker follows the picker.
    s.gui.new_draft("every").unwrap();
    s.gui.save().unwrap();
    std::fs::write(s.root.path().join("profiles").join("every.toml"), "schema = 1\nname = \"every\"\n")
        .unwrap();
    s.gui.close_draft().unwrap();
    s.gui.open_profile("every.toml").unwrap();
    s.gui.set_fan_mode(FanModeChoice::Curve).unwrap();

    s.running.gpus[0].set_temp(50.0);
    s.running.gpus[1].set_temp(63.0);
    s.running.service.lock().unwrap().tick(SEC);
    s.gui.poll().await;

    s.gui.select_device("sim:1").unwrap();
    let f = s.fan();
    let m = f.marker.expect("the temperature can be read");
    // Under firmware control the simulated fans run 30 % + 2.5 % a degree over 45 °C.
    assert_eq!(
        (m.temp, m.duty, f.now.as_str()),
        (63.0, Some(75.0), "Simulated GPU (sim:1) now: 63 °C, fans at 75 %.")
    );
    s.gui.select_device("sim:0").unwrap();
    assert_eq!(s.fan().marker.map(|m| m.temp), Some(50.0));

    s.link_down().await;
    let f = s.fan();
    assert_eq!((f.marker, f.now.as_str()), (None, "The GPU's temperature can't be read now."));
    assert_eq!(f.note.as_deref(), Some("The service can't be reached."));
}

#[tokio::test]
async fn the_live_marker_reads_whole_degrees_and_percent_like_the_dashboard() {
    let mut s = setup(1).await;
    s.gui.new_draft("whole").unwrap();
    s.gui.set_fan_mode(FanModeChoice::Curve).unwrap();

    // Under firmware control the simulated fans run 30 % + 2.5 % a degree over 45 °C: 75.75 %.
    s.running.gpus[0].set_temp(63.3);
    s.running.service.lock().unwrap().tick(SEC);
    s.gui.poll().await;

    // A screen reader reads this line: never `63.3 °C, fans at 75.75 %`.
    assert_eq!(s.fan().now, "Simulated GPU (sim:0) now: 63 °C, fans at 76 %.");
}

/// Each mode as the picker offers it: its label, and whether it can be chosen.
fn modes(f: &FanControl) -> Vec<(&str, bool)> {
    f.modes.iter().map(|m| (m.label.as_str(), m.enabled)).collect()
}

#[tokio::test]
async fn every_mode_is_offered_while_the_service_answers_and_none_while_it_doesnt() {
    let mut s = with_curve().await;
    assert_eq!(
        modes(&s.fan()),
        [("Leave as they are", true), ("Firmware control", true), ("Fixed duty", true), ("Curve", true)]
    );
    s.link_down().await;
    assert!(modes(&s.fan()).iter().all(|&(_, enabled)| !enabled), "{:?}", modes(&s.fan()));
}

#[tokio::test]
async fn a_gpu_without_fan_control_says_so_and_warns_that_its_fans_will_be_refused() {
    let mut s = setup_with(|dir| {
        let gpu = SimulatedGpu::with_id(SimConfig { fan_count: 0, ..SimConfig::default() }, "sim:0");
        let devices = vec![Box::new(gpu.clone()) as Box<dyn GpuDevice>];
        Running::with(Service::with_devices(devices, options(dir), CompatMatrix::default()), vec![gpu])
    })
    .await;
    s.gui.new_draft("fans").unwrap();
    let f = s.fan();
    assert!(!f.available);
    assert_eq!(f.note.as_deref(), Some("No fan control on Simulated GPU (sim:0)."));
    assert_eq!((&f.warning, &f.floor), (&None, &None));
    // Only leaving the fans as they are, which is what the draft does now.
    assert_eq!(
        modes(&f),
        [("Leave as they are", true), ("Firmware control", false), ("Fixed duty", false), ("Curve", false)]
    );

    s.gui.set_fan_mode(FanModeChoice::Curve).unwrap();
    // The mode in force stays choosable, so the picker never shows a disabled selection, and so
    // does leaving the fans as they are, to take back a setting the service would refuse.
    assert_eq!(
        modes(&s.fan()),
        [("Leave as they are", true), ("Firmware control", false), ("Fixed duty", false), ("Curve", true)]
    );
    assert_eq!(
        s.fan().warning.as_deref(),
        Some(
            "The profile sets the fans, but a GPU it applies to has no fan control: the service will refuse it there."
        )
    );
}

/// One simulated GPU per config, `sim:0` upwards.
fn gpus(configs: Vec<SimConfig>) -> impl FnOnce(&Path) -> Running {
    move |dir| {
        let gpus: Vec<_> = configs
            .into_iter()
            .enumerate()
            .map(|(i, c)| SimulatedGpu::with_id(c, &format!("sim:{i}")))
            .collect();
        let devices = gpus.iter().map(|g| Box::new(g.clone()) as Box<dyn GpuDevice>).collect();
        Running::with(Service::with_devices(devices, options(dir), CompatMatrix::default()), gpus)
    }
}

/// Open a profile for every GPU, written by hand into the profile folder.
fn open_by_hand(s: &mut Setup, text: &str) {
    let folder = s.root.path().join("profiles");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("hand.toml"), text).unwrap();
    s.gui.open_profile("hand.toml").unwrap();
}

#[tokio::test]
async fn a_driver_with_no_minimum_duty_draws_no_floor() {
    let mut s = setup_with(gpus(vec![SimConfig { fan_min_duty: 0.0, ..SimConfig::default() }])).await;
    s.gui.new_draft("fans").unwrap();
    s.gui.set_fan_mode(FanModeChoice::Curve).unwrap();
    s.gui.set_curve_point(0, 40.0, 0.0).unwrap();
    let f = s.fan();
    assert_eq!(f.floor, None);
    assert!(!f.curve.unwrap().points[0].raised);
}

#[tokio::test]
async fn the_critical_band_is_the_lowest_of_every_gpu_the_curve_applies_to() {
    let mut s = setup_with(gpus(vec![
        SimConfig::default(),
        SimConfig { slowdown_temp: 80.0, ..SimConfig::default() },
    ]))
    .await;
    open_by_hand(
        &mut s,
        "schema = 1\nname = \"every\"\n[fan]\nmode = \"curve\"\npoints = [[40, 30], [85, 100]]\n",
    );
    let c = s.fan().curve.unwrap().critical;
    assert_eq!(c.temp, 80.0, "{c:?}");
}

#[tokio::test]
async fn a_hand_written_point_with_one_whole_degree_between_its_neighbours_drags_only_there() {
    let mut s = setup(1).await;
    open_by_hand(
        &mut s,
        "schema = 1\nname = \"tight\"\n[fan]\nmode = \"curve\"\npoints = [[60, 30], [61.5, 40], [62, 50], [85, 100]]\n",
    );
    let p = &s.fan().curve.unwrap().points[1];
    assert_eq!((p.min_temp, p.max_temp), (61.0, 61.0));
    s.gui.set_curve_point(1, 61.0, 40.0).unwrap();
}

// The Advanced section (FAN-2, FAN-3).

#[tokio::test]
async fn the_advanced_section_edits_every_tuning_field_and_they_are_saved() {
    let mut s = with_curve().await;
    let fields = |s: &Setup| -> Vec<(FanTuningField, Option<f32>)> {
        s.fan().curve.unwrap().tuning.iter().map(|f| (f.field, f.value)).collect()
    };
    assert_eq!(
        fields(&s),
        [
            (FanTuningField::Hysteresis, Some(3.0)),
            (FanTuningField::RampDown, Some(10.0)),
            (FanTuningField::RampUp, None),
            (FanTuningField::CriticalTemp, Some(90.0)),
            (FanTuningField::SensorFailReadings, Some(3.0)),
        ]
    );
    let ramp_up = s.fan().curve.unwrap().tuning[2].clone();
    assert!(ramp_up.optional);
    assert_eq!((ramp_up.label.as_str(), ramp_up.unit.as_str()), ("Ramp-up rate", "% a second"));

    for (field, value) in [
        (FanTuningField::Hysteresis, 5.0),
        (FanTuningField::RampDown, 4.0),
        (FanTuningField::RampUp, 20.0),
        (FanTuningField::CriticalTemp, 85.0),
        (FanTuningField::SensorFailReadings, 5.0),
    ] {
        s.gui.set_fan_tuning(field, Some(value)).unwrap();
    }
    s.gui.save().unwrap();

    let saved = Profile::from_toml(&s.file("quiet.toml")).unwrap();
    let Some(FanSetting::Curve { tuning, .. }) = saved.fan else { panic!("{saved:#?}") };
    assert_eq!(
        tuning,
        FanTuning {
            hysteresis: Celsius(5.0),
            ramp_down_per_sec: 4.0,
            ramp_up_per_sec: Some(20.0),
            critical_temp: Celsius(85.0),
            sensor_fail_ticks: 5,
        }
    );

    // Empty is unlimited, for the ramp-up rate only.
    s.gui.set_fan_tuning(FanTuningField::RampUp, None).unwrap();
    assert_eq!(fields(&s)[2], (FanTuningField::RampUp, None));
}

#[tokio::test]
async fn a_tuning_value_the_service_would_refuse_is_refused_in_its_words() {
    let mut s = with_curve().await;
    for (field, value, why) in [
        (
            FanTuningField::Hysteresis,
            Some(25.0),
            "The service would refuse that: fan.tuning.hysteresis must be in 0..=20 °C.",
        ),
        (
            FanTuningField::RampDown,
            Some(0.0),
            "The service would refuse that: fan.tuning.ramp_down_per_sec must be > 0.",
        ),
        (
            FanTuningField::RampUp,
            Some(-1.0),
            "The service would refuse that: fan.tuning.ramp_up_per_sec must be > 0.",
        ),
        (
            FanTuningField::CriticalTemp,
            Some(120.0),
            "The service would refuse that: fan.tuning.critical_temp must be in 50..=110 °C.",
        ),
        (
            FanTuningField::SensorFailReadings,
            Some(0.0),
            "The service would refuse that: fan.tuning.sensor_fail_ticks must be at least 1.",
        ),
        (
            FanTuningField::SensorFailReadings,
            Some(2.5),
            "The sensor-failure threshold is a whole number of readings.",
        ),
        (FanTuningField::RampDown, None, "The ramp-down rate needs a value."),
    ] {
        assert_eq!(s.gui.set_fan_tuning(field, value), Err(why.into()), "{field:?} = {value:?}");
    }
    assert_eq!(
        s.fan().curve.unwrap().tuning.iter().map(|f| f.value).collect::<Vec<_>>(),
        [Some(3.0), Some(10.0), None, Some(90.0), Some(3.0)]
    );

    s.gui.set_fan_mode(FanModeChoice::Firmware).unwrap();
    assert_eq!(
        s.gui.set_fan_tuning(FanTuningField::Hysteresis, Some(4.0)),
        Err("The fans aren't set to a curve.".into())
    );
}

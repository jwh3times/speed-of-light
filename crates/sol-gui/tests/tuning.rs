//! The tuning panel's behaviour in the GUI core: drafts of named profiles, the profile folder,
//! apply results, the one-shot unverified opt-in, several GPUs and Return to stock. Against the
//! real `Service` on simulated GPUs over in-memory streams, with a temporary profile folder. No
//! hardware.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use sol_core::backend::GpuDevice;
use sol_core::compat::CompatMatrix;
use sol_core::device::ClockDomain;
use sol_core::profile::{PowerSetting, Profile};
use sol_core::sim::SimulatedGpu;
use sol_core::tuner::SafetyPolicy;
use sol_core::units::{MhzOffset, Milliwatts};
use sol_gui::{
    AfterAnswer, Answer, DraftView, GuiCore, ItemView, OutcomeKind, PowerUnit, ResultView, TuningView,
    Unreachable,
};
use std::path::{Path, PathBuf};
use tempfile::TempDir;

mod common;
use common::*;

/// A service on simulated GPUs, a GUI connected to it that has polled once, and the GUI's profile
/// folder.
struct Setup {
    running: Running,
    gui: GuiCore<Duplex>,
    link: Duplex,
    /// Holds the profile folder, `profiles`, so a test can put files just outside it.
    root: TempDir,
    _state: TempDir,
}

impl Setup {
    fn gpu(&self, i: usize) -> &SimulatedGpu {
        &self.running.gpus[i]
    }

    fn view(&self) -> TuningView {
        self.gui.tuning()
    }

    fn draft(&self) -> DraftView {
        self.view().draft.expect("a draft is open")
    }

    fn result(&self) -> ResultView {
        self.view().result.expect("something was applied")
    }

    fn folder(&self) -> PathBuf {
        self.root.path().join("profiles")
    }

    fn file(&self, name: &str) -> String {
        std::fs::read_to_string(self.folder().join(name)).unwrap()
    }

    /// Put a profile file in the folder by hand, as a user editing it in Notepad would.
    fn write_file(&self, name: &str, text: &str) {
        std::fs::create_dir_all(self.folder()).unwrap();
        std::fs::write(self.folder().join(name), text).unwrap();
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

/// One GPU under `policy`, with no compatibility-matrix entry for anything.
async fn setup_policy(policy: SafetyPolicy) -> Setup {
    setup_with(|dir| Running::with_policy(dir, 1, policy, CompatMatrix::default())).await
}

fn core_offset(gpu: &SimulatedGpu) -> Option<MhzOffset> {
    gpu.tuning_state().unwrap().core_offset
}

fn power_limit(gpu: &SimulatedGpu) -> Option<Milliwatts> {
    gpu.tuning_state().unwrap().power_limit
}

/// The one item of the result's only GPU.
fn only_item(r: &ResultView) -> &ItemView {
    assert_eq!(r.devices.len(), 1, "{r:#?}");
    assert_eq!(r.devices[0].items.len(), 1, "{r:#?}");
    &r.devices[0].items[0]
}

// Drafts.

#[tokio::test]
async fn a_new_profile_targets_the_selected_gpu_and_starts_unsaved() {
    let mut s = setup(2).await;

    s.gui.select_device("sim:1").unwrap();
    s.gui.new_draft("quiet").unwrap();

    let d = s.draft();
    assert_eq!(d.name, "quiet");
    assert!(d.unsaved);
    assert_eq!(d.state, "Not saved yet");
    assert_eq!(d.applies_to, "Only Simulated GPU (sim:1)");
    assert_eq!(d.matches, ["Simulated GPU (sim:1)"]);
    assert_eq!(s.view().selected.as_deref(), Some("sim:1"));
    // It sets nothing until a control is moved.
    assert!(!d.power.set && !d.core_offset.set && !d.memory_offset.set, "{d:#?}");
}

#[tokio::test]
async fn a_draft_lives_in_the_core_so_closing_the_window_or_losing_the_service_keeps_it() {
    let mut s = setup(1).await;
    s.gui.new_draft("quiet").unwrap();
    s.gui.set_power(Some(90.0)).unwrap();

    // Closing the window destroys the webview; a new one reads the core again.
    let reopened = s.gui.tuning();
    assert_eq!(reopened.draft.as_ref().map(|d| (d.name.as_str(), d.power.value)), Some(("quiet", 90.0)));

    s.link.take_down(Unreachable::Stopped);
    s.gui.poll().await;
    let t = s.view();
    assert!(!t.enabled);
    let d = t.draft.expect("the draft outlives the service");
    assert!(d.unsaved && d.power.value == 90.0, "{d:#?}");
    assert!(!d.power.available, "{:?}", d.power);
    assert_eq!(d.power.bounds, "The service can't be reached.");

    s.link.bring_up();
    s.gui.poll().await;
    assert!(s.draft().power.available);
    assert_eq!(s.draft().power.value, 90.0);
}

#[tokio::test]
async fn quitting_with_unsaved_drafts_asks_first() {
    let mut s = setup(1).await;
    assert!(s.gui.request_quit(), "nothing unsaved: quit at once");

    s.gui.new_draft("quiet").unwrap();
    s.gui.set_power(Some(90.0)).unwrap();
    s.gui.new_draft("saved").unwrap();
    s.gui.save().unwrap();

    assert!(!s.gui.request_quit());
    let q = s.view().question.expect("quit asks");
    assert_eq!(q.title, "Quit with unsaved changes?");
    assert!(q.text.starts_with("You have unsaved changes to quiet. Quitting discards them."), "{}", q.text);
    assert_eq!(s.gui.answer(Answer::Cancel).await, Ok(AfterAnswer::Nothing));
    assert_eq!(s.view().drafts.len(), 2, "cancelling keeps every draft");

    assert!(!s.gui.request_quit());
    assert_eq!(s.gui.answer(Answer::Confirm).await, Ok(AfterAnswer::Quit));
}

#[tokio::test]
async fn closing_an_unsaved_draft_asks_first() {
    let mut s = setup(1).await;
    s.gui.new_draft("saved").unwrap();
    s.gui.save().unwrap();
    s.gui.close_draft().unwrap();
    assert_eq!((s.view().drafts.len(), s.view().question), (0, None), "a saved draft closes at once");

    s.gui.new_draft("quiet").unwrap();
    s.gui.set_power(Some(90.0)).unwrap();
    s.gui.close_draft().unwrap();

    let q = s.view().question.expect("closing asks");
    assert_eq!(q.title, "Close quiet without saving?");
    assert_eq!(s.gui.answer(Answer::Cancel).await, Ok(AfterAnswer::Nothing));
    assert_eq!(s.draft().name, "quiet", "cancelling keeps the draft");

    s.gui.close_draft().unwrap();
    assert_eq!(s.gui.answer(Answer::Confirm).await, Ok(AfterAnswer::Nothing));
    assert_eq!(s.view().drafts.len(), 0);
}

// The sliders' bounds (TUN-1, TUN-2, TUN-4).

#[tokio::test]
async fn the_sliders_stop_at_the_drivers_range() {
    let mut s = setup(1).await;
    s.gui.new_draft("quiet").unwrap();

    // The simulated card: 100 W to 350 W around a 320 W stock limit, offsets of ±1000 MHz on the
    // core and ±2000 MHz on the memory.
    let d = s.draft();
    assert_eq!(
        (d.power.unit, d.power.min, d.power.max, d.power.stock),
        (PowerUnit::Percent, 32.0, 109.0, Some(100.0))
    );
    assert_eq!(d.power.bounds, "From 32 % to 109 %: the driver's range.");
    assert_eq!((d.core_offset.min, d.core_offset.max), (-1000, 1000));
    assert_eq!(d.core_offset.bounds, "From -1000 MHz to +1000 MHz: the driver's range.");
    assert_eq!((d.memory_offset.min, d.memory_offset.max), (-2000, 2000));

    s.gui.set_power_unit(PowerUnit::Watts).unwrap();
    let p = s.draft().power;
    assert_eq!((p.unit, p.min, p.max, p.stock), (PowerUnit::Watts, 100.0, 350.0, Some(320.0)));
    assert_eq!(p.bounds, "From 100 W to 350 W: the driver's range.");

    // A value past the end stops at it.
    s.gui.set_power(Some(400.0)).unwrap();
    s.gui.set_offset(ClockDomain::Core, Some(-5000)).unwrap();
    assert_eq!((s.draft().power.value, s.draft().core_offset.value), (350.0, -1000));
}

#[tokio::test]
async fn the_sliders_stop_at_the_policy_caps() {
    let mut s = setup_policy(SafetyPolicy {
        allow_unverified: true,
        max_power_percent: Some(100.0),
        max_core_offset_mhz: Some(150),
        max_memory_offset_mhz: Some(500),
    })
    .await;
    s.gui.new_draft("capped").unwrap();

    let d = s.draft();
    assert_eq!((d.power.min, d.power.max), (32.0, 100.0));
    assert_eq!(
        d.power.bounds,
        "From 32 % to 100 %: the driver's range, capped by your service config at 100 % of stock."
    );
    assert_eq!((d.core_offset.min, d.core_offset.max), (-150, 150));
    assert_eq!(
        d.core_offset.bounds,
        "From -150 MHz to +150 MHz: the driver's range, capped by your service config at ±150 MHz."
    );
    assert_eq!((d.memory_offset.min, d.memory_offset.max), (-500, 500));

    s.gui.set_power(Some(120.0)).unwrap();
    s.gui.set_offset(ClockDomain::Core, Some(400)).unwrap();
    assert_eq!((s.draft().power.value, s.draft().core_offset.value), (100.0, 150));

    // In watts, the cap is 100 % of the 320 W stock limit.
    s.gui.set_power_unit(PowerUnit::Watts).unwrap();
    assert_eq!((s.draft().power.max, s.draft().power.value), (320.0, 320.0));

    // What the slider allows, the service takes.
    s.gui.apply().await.unwrap();
    assert!(s.result().all_applied, "{:#?}", s.result());
}

#[tokio::test]
async fn a_profile_whose_value_is_past_a_cap_says_the_service_will_refuse_it() {
    let mut s =
        setup_policy(SafetyPolicy { max_power_percent: Some(100.0), ..SafetyPolicy::default() }).await;
    s.write_file("loud.toml", "schema = 1\nname = \"loud\"\n[power]\npercent = 105\n");
    s.gui.open_profile("loud.toml").unwrap();

    let p = s.draft().power;
    assert_eq!((p.set, p.value), (true, 105.0));
    assert_eq!(
        p.warning.as_deref(),
        Some("The profile sets 105 %, outside these bounds: the service will refuse it.")
    );

    s.gui.apply().await.unwrap();
    let item = only_item(&s.result()).clone();
    assert_eq!((item.outcome, item.label.as_str()), (OutcomeKind::Rejected, "Rejected"));
    assert_eq!(
        item.explanation,
        "Not written: the service checked it and refused it before touching the card. The reason is below: a value outside the driver's range or your service config's caps, or a setting this card doesn't have."
    );
    assert_eq!(item.detail.as_deref(), Some("336.0 W exceeds the policy cap 320.0 W"));
    assert_eq!(power_limit(s.gpu(0)), Some(Milliwatts(320_000)), "nothing was written");
}

// The profile folder.

#[tokio::test]
async fn saving_writes_canonical_toml_that_sol_apply_reads() {
    let mut s = setup(1).await;
    s.gui.new_draft("Quiet 90%").unwrap();
    s.gui.set_power(Some(90.0)).unwrap();

    s.gui.save().unwrap();

    let text = s.file("Quiet 90%.toml");
    let read = Profile::from_toml(&text).unwrap();
    assert_eq!(read.name, "Quiet 90%");
    assert_eq!(read.power, Some(PowerSetting::Percent(90.0)));
    assert_eq!(read.target.id.as_ref().map(|id| id.0.as_str()), Some("sim:0"));
    assert_eq!(text, read.to_toml().unwrap(), "the GUI writes canonical TOML");
    let d = s.draft();
    assert_eq!((d.unsaved, d.state.as_str()), (false, "Saved in Quiet 90%.toml"));
    let listed: Vec<_> = s.view().profiles.iter().map(|p| (p.file.clone(), p.name.clone())).collect();
    assert_eq!(listed, [("Quiet 90%.toml".to_string(), Some("Quiet 90%".to_string()))]);

    s.gui.set_power(Some(80.0)).unwrap();
    let d = s.draft();
    assert_eq!((d.unsaved, d.state.as_str()), (true, "Unsaved changes to Quiet 90%.toml"));
    s.gui.set_power(Some(90.0)).unwrap();
    assert!(!s.draft().unsaved, "back to what the file holds");
}

#[tokio::test]
async fn a_saved_profile_opens_as_a_draft_of_its_file() {
    let mut s = setup(1).await;
    s.write_file("oc.toml", "schema = 1\nname = \"oc\"\n[clocks]\ncore_offset_mhz = 100\n");

    s.gui.open_profile("oc.toml").unwrap();

    let d = s.draft();
    assert_eq!((d.name.as_str(), d.file.as_deref(), d.unsaved), ("oc", Some("oc.toml"), false));
    assert_eq!((d.core_offset.set, d.core_offset.value), (true, 100));
    assert_eq!(d.applies_to, "Every GPU");
    assert_eq!(d.fan.summary, "Not set: applying it leaves the fans as they are.");

    // Opening it again goes back to the same draft, edits and all.
    s.gui.set_offset(ClockDomain::Core, Some(120)).unwrap();
    s.gui.new_draft("other").unwrap();
    s.gui.open_profile("oc.toml").unwrap();
    assert_eq!((s.draft().name.as_str(), s.draft().core_offset.value), ("oc", 120));
    assert_eq!(s.view().drafts.len(), 2);
}

#[tokio::test]
async fn a_file_that_isnt_a_valid_profile_is_listed_with_why_and_wont_open() {
    let mut s = setup(1).await;
    s.write_file("typo.toml", "schema = 1\nname = \"typo\"\n[clocks]\ncore_ofset_mhz = 100\n");

    let listed = s.view().profiles;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name, None);
    let problem = listed[0].problem.clone().unwrap();
    assert!(problem.starts_with("typo.toml isn't a valid profile: "), "{problem}");
    assert_eq!(s.gui.open_profile("typo.toml"), Err(problem));
    assert!(s.view().draft.is_none());
}

#[tokio::test]
async fn a_profile_file_is_only_ever_one_in_the_profile_folder() {
    let mut s = setup(1).await;
    // Valid profiles, each where a path could reach it: beside the folder, in a folder below it,
    // at an absolute path, and in the folder under a name that isn't a profile file's.
    let valid = "schema = 1\nname = \"x\"\n";
    std::fs::write(s.root.path().join("elsewhere.toml"), valid).unwrap();
    std::fs::create_dir_all(s.folder().join("sub")).unwrap();
    std::fs::write(s.folder().join("sub").join("inner.toml"), valid).unwrap();
    s.write_file("notes.txt", valid);
    let absolute = s.root.path().join("elsewhere.toml").display().to_string();
    for outside in [
        "..\\elsewhere.toml",
        "../elsewhere.toml",
        "sub\\inner.toml",
        "sub/inner.toml",
        "notes.txt",
        &absolute,
    ] {
        assert!(s.gui.open_profile(outside).is_err(), "{outside}");
    }
    assert!(s.view().drafts.is_empty(), "nothing outside the folder opened");
}

#[tokio::test]
async fn a_new_profile_cant_take_the_name_of_one_in_the_folder() {
    let mut s = setup(1).await;
    s.write_file("mine.toml", "schema = 1\nname = \"Quiet\"\n");

    assert_eq!(
        s.gui.new_draft("quiet"),
        Err("A profile named \"quiet\" already exists: open it to change it.".into())
    );
    assert_eq!(s.gui.new_draft(" "), Err("Give the profile a name.".into()));
}

const HAND_EDITED: &str = "# My overclock. Keep under 150 or it crashes in Cyberpunk.\nschema = 1\nname = \"oc\"\n\n[clocks]\ncore_offset_mhz = 100\n";

#[tokio::test]
async fn the_first_overwrite_of_a_hand_edited_file_asks_first() {
    let mut s = setup(1).await;
    s.write_file("oc.toml", HAND_EDITED);
    s.gui.open_profile("oc.toml").unwrap();
    s.gui.set_offset(ClockDomain::Core, Some(120)).unwrap();

    s.gui.save().unwrap();

    let q = s.view().question.expect("overwriting asks");
    assert_eq!(q.title, "Overwrite oc.toml?");
    let answers: Vec<_> = q.choices.iter().map(|c| c.answer).collect();
    assert_eq!(answers, [Answer::Confirm, Answer::SaveAsCopy, Answer::Cancel]);
    assert_eq!(s.file("oc.toml"), HAND_EDITED, "nothing is written before the answer");

    s.gui.answer(Answer::Confirm).await.unwrap();
    let text = s.file("oc.toml");
    assert_eq!(Profile::from_toml(&text).unwrap().clocks.core_offset_mhz, Some(120));
    assert!(!s.draft().unsaved);

    // Now the file is the GUI's own: the next save doesn't ask.
    s.gui.set_offset(ClockDomain::Core, Some(130)).unwrap();
    s.gui.save().unwrap();
    assert_eq!(s.view().question, None);
    assert_eq!(Profile::from_toml(&s.file("oc.toml")).unwrap().clocks.core_offset_mhz, Some(130));
}

#[tokio::test]
async fn a_file_edited_into_something_that_isnt_a_profile_asks_before_it_is_overwritten() {
    let mut s = setup(1).await;
    s.write_file("oc.toml", HAND_EDITED);
    s.gui.open_profile("oc.toml").unwrap();
    s.gui.set_offset(ClockDomain::Core, Some(120)).unwrap();
    // While the draft is open, the user breaks the file in an editor.
    let broken = "# half-way through an edit\nschema = 1\nname = \"oc\"\n[clocks\n";
    s.write_file("oc.toml", broken);

    s.gui.save().unwrap();

    assert_eq!(s.view().question.expect("overwriting asks").title, "Overwrite oc.toml?");
    assert_eq!(s.file("oc.toml"), broken, "nothing is written before the answer");
}

#[tokio::test]
async fn a_file_the_gui_wrote_is_still_its_own_with_windows_line_endings() {
    let mut s = setup(1).await;
    s.gui.new_draft("oc").unwrap();
    s.gui.set_offset(ClockDomain::Core, Some(100)).unwrap();
    s.gui.save().unwrap();
    s.gui.close_draft().unwrap();
    // As git's autocrlf, or an editor that keeps Windows line endings, leaves it.
    let crlf = s.file("oc.toml").replace('\n', "\r\n");
    s.write_file("oc.toml", &crlf);

    s.gui.open_profile("oc.toml").unwrap();
    s.gui.set_offset(ClockDomain::Core, Some(120)).unwrap();
    s.gui.save().unwrap();

    assert_eq!(s.view().question, None, "nothing of the user's to lose: no question");
    assert_eq!(Profile::from_toml(&s.file("oc.toml")).unwrap().clocks.core_offset_mhz, Some(120));
}

#[tokio::test]
async fn save_as_copy_leaves_the_hand_edited_file_as_it_is() {
    let mut s = setup(1).await;
    s.write_file("oc.toml", HAND_EDITED);
    s.gui.open_profile("oc.toml").unwrap();
    s.gui.set_offset(ClockDomain::Core, Some(120)).unwrap();
    s.gui.save().unwrap();

    s.gui.answer(Answer::SaveAsCopy).await.unwrap();

    assert_eq!(s.file("oc.toml"), HAND_EDITED);
    let copy = Profile::from_toml(&s.file("oc (copy).toml")).unwrap();
    assert_eq!(copy.clocks.core_offset_mhz, Some(120));
    let d = s.draft();
    assert_eq!((d.file.as_deref(), d.unsaved), (Some("oc (copy).toml"), false));
}

#[tokio::test]
async fn cancelling_the_overwrite_writes_nothing() {
    let mut s = setup(1).await;
    s.write_file("oc.toml", HAND_EDITED);
    s.gui.open_profile("oc.toml").unwrap();
    s.gui.set_offset(ClockDomain::Core, Some(120)).unwrap();
    s.gui.save().unwrap();

    s.gui.answer(Answer::Cancel).await.unwrap();

    assert_eq!(s.file("oc.toml"), HAND_EDITED);
    assert!(s.draft().unsaved);
    assert_eq!(s.view().profiles.len(), 1);
}

// Apply results (GUI-3).

#[tokio::test]
async fn an_apply_shows_each_item_in_effect() {
    let mut s = setup(1).await;
    s.gui.new_draft("oc").unwrap();
    s.gui.set_power(Some(90.0)).unwrap();
    s.gui.set_offset(ClockDomain::Core, Some(100)).unwrap();

    s.gui.apply().await.unwrap();

    let r = s.result();
    assert_eq!(
        (r.title.as_str(), r.summary.as_str(), r.all_applied),
        ("Applied \"oc\"", "Every item is in effect.", true)
    );
    let items: Vec<_> = r.devices[0].items.iter().map(|i| (i.item.as_str(), i.label.as_str())).collect();
    assert_eq!(items, [("power limit 288.0 W", "Applied"), ("core offset +100 MHz", "Applied")]);
    assert_eq!(r.devices[0].items[0].explanation, "In effect: the service set it, and the driver took it.");
    assert!(!r.devices[0].apply_anyway);
    assert_eq!(core_offset(s.gpu(0)), Some(MhzOffset(100)));
    assert!(s.draft().unsaved, "applying doesn't save");
}

#[tokio::test]
async fn a_value_the_driver_ignores_is_not_enforced_with_both_values_shown() {
    let mut s = setup(1).await;
    s.gpu(0).with_faults(|f| f.ignore_offset_writes = true);
    s.gui.new_draft("oc").unwrap();
    s.gui.set_offset(ClockDomain::Core, Some(100)).unwrap();

    s.gui.apply().await.unwrap();

    let r = s.result();
    assert_eq!((r.title.as_str(), r.all_applied), ("Applied \"oc\" in part", false));
    assert_eq!(r.summary, "Not every item is in effect: each one below says why.");
    let item = only_item(&r);
    assert_eq!((item.outcome, item.label.as_str()), (OutcomeKind::NotEnforced, "Not enforced"));
    assert_eq!(
        item.explanation,
        "Not in effect: the driver accepted the value but reads back a different one, so the card isn't running what you asked for."
    );
    assert_eq!((item.wanted.as_deref(), item.reads_back.as_deref()), (Some("+100 MHz"), Some("+0 MHz")));
}

#[tokio::test]
async fn a_driver_error_is_failed_with_its_words() {
    let mut s = setup(1).await;
    s.gpu(0).with_faults(|f| f.permission_denied = true);
    s.gui.new_draft("oc").unwrap();
    s.gui.set_offset(ClockDomain::Core, Some(100)).unwrap();

    s.gui.apply().await.unwrap();

    let item = only_item(&s.result()).clone();
    assert_eq!((item.outcome, item.label.as_str()), (OutcomeKind::Failed, "Failed"));
    assert_eq!(item.explanation, "Not in effect: the driver returned an error when the service wrote it.");
    assert!(item.detail.is_some_and(|d| !d.is_empty()));
}

#[tokio::test]
async fn a_profile_that_matches_no_gpu_says_nothing_was_applied() {
    let mut s = setup(1).await;
    let other = "schema = 1\nname = \"other\"\n\n[target]\nname_contains = \"RTX 9090\"\n\n[clocks]\ncore_offset_mhz = 100\n";
    s.write_file("other.toml", other);
    s.gui.open_profile("other.toml").unwrap();

    s.gui.apply().await.unwrap();

    let r = s.result();
    assert_eq!((r.title.as_str(), r.all_applied), ("\"other\" wasn't applied", false));
    assert_eq!(r.summary, "It applies to no GPU the service manages, so nothing changed.");
    // The tray opens the window on a result that isn't all applied.
    assert_eq!(s.gui.result_all_applied(), Some(false));
    assert_eq!(core_offset(s.gpu(0)), Some(MhzOffset(0)));
}

#[tokio::test]
async fn nothing_is_applied_while_the_service_cant_be_reached() {
    let mut s = setup(1).await;
    s.gui.new_draft("oc").unwrap();
    s.gui.set_offset(ClockDomain::Core, Some(100)).unwrap();
    s.link.take_down(Unreachable::Stopped);
    s.gui.poll().await;

    assert!(s.gui.apply().await.is_err());
    assert!(s.gui.set_offset(ClockDomain::Core, Some(150)).is_err(), "no bounds to stop at");
    assert_eq!(core_offset(s.gpu(0)), Some(MhzOffset(0)));
}

// The unverified opt-in.

const NO_OPT_IN: SafetyPolicy = SafetyPolicy {
    allow_unverified: false,
    max_power_percent: None,
    max_core_offset_mhz: None,
    max_memory_offset_mhz: None,
};

#[tokio::test]
async fn an_item_blocked_as_unverified_is_explained_and_offers_apply_anyway() {
    let mut s = setup_policy(NO_OPT_IN).await;
    s.gui.new_draft("oc").unwrap();
    s.gui.set_offset(ClockDomain::Core, Some(100)).unwrap();

    s.gui.apply().await.unwrap();

    let r = s.result();
    let item = only_item(&r);
    assert_eq!((item.outcome, item.label.as_str()), (OutcomeKind::Blocked, "Blocked"));
    assert_eq!(
        item.explanation,
        "Not written: the compatibility matrix has no verified entry for this on your driver and card, so the service won't write it unless you say so. It's a safety check, not a fault. You can apply it anyway, once, and a hardware report gets it verified for everyone."
    );
    assert!(item.hardware_report);
    // The service's own reason tells a command-line user to pass `--allow-unverified`.
    assert_eq!(item.detail, None);
    assert!(r.devices[0].apply_anyway);
    assert_eq!(core_offset(s.gpu(0)), Some(MhzOffset(0)));
}

#[tokio::test]
async fn apply_anyway_asks_naming_the_risk_then_applies_that_once() {
    let mut s = setup_policy(NO_OPT_IN).await;
    s.gui.new_draft("oc").unwrap();
    s.gui.set_offset(ClockDomain::Core, Some(100)).unwrap();
    s.gui.apply().await.unwrap();

    s.gui.apply_anyway("sim:0").unwrap();

    let q = s.view().question.expect("apply anyway asks first");
    assert_eq!(q.title, "Apply anyway?");
    assert_eq!(
        q.text,
        "Apply \"oc\" to Simulated GPU (sim:0) anyway, this once? Nobody has verified core offset +100 MHz on driver 0.0 (Simulated) yet. An unverified write can be ignored by the driver, make the card unstable or crash the PC. If the PC crashes, the crash guard leaves the card at stock when the service starts again, and Return to stock undoes it at any time. This is for this one apply only: it isn't remembered."
    );
    assert_eq!(core_offset(s.gpu(0)), Some(MhzOffset(0)), "nothing before the answer");

    s.gui.answer(Answer::Confirm).await.unwrap();
    let r = s.result();
    assert_eq!(only_item(&r).outcome, OutcomeKind::Applied);
    assert!(!r.devices[0].apply_anyway);
    assert_eq!(core_offset(s.gpu(0)), Some(MhzOffset(100)));

    // The opt-in isn't remembered: the next apply is blocked again.
    s.gui.set_offset(ClockDomain::Core, Some(150)).unwrap();
    s.gui.apply().await.unwrap();
    assert_eq!(only_item(&s.result()).outcome, OutcomeKind::Blocked);
    assert_eq!(core_offset(s.gpu(0)), Some(MhzOffset(100)));
}

#[tokio::test]
async fn tray_apply_cannot_replace_the_profile_awaiting_one_time_consent() {
    let mut s = setup_policy(NO_OPT_IN).await;
    s.gui.new_draft("oc").unwrap();
    s.gui.set_offset(ClockDomain::Core, Some(100)).unwrap();
    s.gui.apply().await.unwrap();
    s.gui.apply_anyway("sim:0").unwrap();
    s.write_file("other.toml", "schema = 1\nname = \"other\"\n[clocks]\ncore_offset_mhz = 200\n");
    assert!(s.gui.apply_from_tray("other.toml").await);
    s.gui.answer(Answer::Confirm).await.unwrap();
    assert_eq!(core_offset(s.gpu(0)), Some(MhzOffset(100)));
}

#[tokio::test]
async fn cancelling_apply_anyway_writes_nothing() {
    let mut s = setup_policy(NO_OPT_IN).await;
    s.gui.new_draft("oc").unwrap();
    s.gui.set_offset(ClockDomain::Core, Some(100)).unwrap();
    s.gui.apply().await.unwrap();
    s.gui.apply_anyway("sim:0").unwrap();

    s.gui.answer(Answer::Cancel).await.unwrap();

    assert_eq!(core_offset(s.gpu(0)), Some(MhzOffset(0)));
    assert!(s.result().devices[0].apply_anyway, "still on offer");
}

#[tokio::test]
async fn each_new_result_has_a_new_number_even_when_it_reads_the_same() {
    // The window announces a result when its number changes: a second apply that comes out the
    // same must still be heard, and a poll or a cancelled question must not repeat one.
    let mut s = setup_policy(NO_OPT_IN).await;
    s.gui.new_draft("oc").unwrap();
    s.gui.set_offset(ClockDomain::Core, Some(100)).unwrap();
    s.gui.apply().await.unwrap();
    let first = s.result();

    s.gui.apply().await.unwrap();
    let second = s.result();
    assert_eq!(
        (second.title.as_str(), second.summary.as_str()),
        (first.title.as_str(), first.summary.as_str())
    );
    assert_ne!(second.number, first.number, "the same words, but a new result");

    s.gui.poll().await;
    s.gui.apply_anyway("sim:0").unwrap();
    s.gui.answer(Answer::Cancel).await.unwrap();
    assert_eq!(s.result().number, second.number, "nothing new to hear");

    // Apply anyway changes the shown result in place: that is a new result too.
    s.gui.apply_anyway("sim:0").unwrap();
    s.gui.answer(Answer::Confirm).await.unwrap();
    let anyway = s.result().number;
    assert_ne!(anyway, second.number);

    // Return to stock twice reads the same both times: each is heard.
    s.gui.reset_selected().await.unwrap();
    let reset = s.result();
    assert_ne!(reset.number, anyway);
    s.gui.reset_selected().await.unwrap();
    let again = s.result();
    assert_eq!(again.title, reset.title);
    assert_ne!(again.number, reset.number, "a second return to stock is a new result");
}

#[tokio::test]
async fn an_item_known_broken_never_offers_apply_anyway() {
    let broken = CompatMatrix::from_toml(
        "[[entry]]\nvendor = \"simulated\"\nfeature = \"clock_offset\"\nstatus = \"broken\"\nnote = \"offsets hang the sim\"\nevidence = \"test\"\n",
    )
    .unwrap();
    // Even a service config that allows unverified writes can't get past broken.
    let mut s = setup_with(|dir| Running::with_policy(dir, 1, options(dir).policy, broken)).await;
    s.gui.new_draft("oc").unwrap();
    s.gui.set_offset(ClockDomain::Core, Some(100)).unwrap();

    s.gui.apply().await.unwrap();

    let r = s.result();
    let item = only_item(&r);
    assert_eq!(item.outcome, OutcomeKind::Blocked);
    assert_eq!(
        item.explanation,
        "Not written: the compatibility matrix lists this as known broken on your driver and card, so the service never writes it, and it can't be applied anyway. Return to stock still works."
    );
    assert_eq!(
        item.detail.as_deref(),
        Some("clock_offset is known broken on driver 0.0: offsets hang the sim")
    );
    assert!(!r.devices[0].apply_anyway);
    assert_eq!(
        s.gui.apply_anyway("sim:0"),
        Err("Nothing on Simulated GPU (sim:0) was blocked as unverified, so there is nothing to apply anyway.".into())
    );
    assert_eq!(s.view().question, None);
    assert_eq!(core_offset(s.gpu(0)), Some(MhzOffset(0)));
}

// Several GPUs (PRO-2).

const EVERY_GPU: &str = "schema = 1\nname = \"every\"\n[power]\npercent = 90\n";

#[tokio::test]
async fn a_profile_for_several_gpus_asks_before_it_applies() {
    let mut s = setup(2).await;
    s.write_file("every.toml", EVERY_GPU);
    s.gui.open_profile("every.toml").unwrap();
    assert_eq!(s.draft().matches, ["Simulated GPU (sim:0)", "Simulated GPU (sim:1)"]);

    s.gui.apply().await.unwrap();

    let q = s.view().question.expect("several GPUs: ask first");
    assert_eq!(q.title, "Apply to 2 GPUs?");
    assert_eq!(
        q.text,
        "This profile applies to Simulated GPU (sim:0) and Simulated GPU (sim:1). Apply it to all of them?"
    );
    assert_eq!(power_limit(s.gpu(0)), Some(Milliwatts(320_000)), "nothing before the answer");

    s.gui.answer(Answer::Confirm).await.unwrap();
    assert_eq!(s.result().devices.len(), 2);
    assert!(s.result().all_applied);
    for i in 0..2 {
        assert_eq!(power_limit(s.gpu(i)), Some(Milliwatts(288_000)));
    }
}

#[tokio::test]
async fn cancelling_an_apply_to_several_gpus_writes_nothing() {
    let mut s = setup(2).await;
    s.write_file("every.toml", EVERY_GPU);
    s.gui.open_profile("every.toml").unwrap();
    s.gui.apply().await.unwrap();

    s.gui.answer(Answer::Cancel).await.unwrap();

    assert_eq!(s.view().result, None);
    for i in 0..2 {
        assert_eq!(power_limit(s.gpu(i)), Some(Milliwatts(320_000)));
    }
}

#[tokio::test]
async fn a_new_profile_applies_only_to_the_selected_gpu_without_asking() {
    let mut s = setup(2).await;
    s.gui.select_device("sim:1").unwrap();
    s.gui.new_draft("one").unwrap();
    s.gui.set_offset(ClockDomain::Core, Some(100)).unwrap();

    s.gui.apply().await.unwrap();

    assert_eq!(s.view().question, None);
    assert_eq!(s.result().devices.iter().map(|d| d.device.as_str()).collect::<Vec<_>>(), ["sim:1"]);
    assert_eq!((core_offset(s.gpu(0)), core_offset(s.gpu(1))), (Some(MhzOffset(0)), Some(MhzOffset(100))));
}

// Return to stock (TUN-3).

/// Two GPUs, each with a +100 MHz core offset applied.
async fn two_tuned_gpus() -> Setup {
    let mut s = setup(2).await;
    for id in ["sim:0", "sim:1"] {
        s.gui.select_device(id).unwrap();
        s.gui.new_draft(&format!("oc {id}")).unwrap();
        s.gui.set_offset(ClockDomain::Core, Some(100)).unwrap();
        s.gui.apply().await.unwrap();
    }
    s
}

#[tokio::test]
async fn return_to_stock_resets_the_selected_gpu_without_asking() {
    let mut s = two_tuned_gpus().await;
    s.gui.select_device("sim:0").unwrap();

    s.gui.reset_selected().await.unwrap();

    assert_eq!(s.view().question, None);
    let r = s.result();
    assert_eq!((r.title.as_str(), r.all_applied), ("Returned to stock", true));
    assert_eq!(
        r.summary,
        "Back to the default power limit, no clock offsets, and the fans under firmware control."
    );
    assert_eq!((core_offset(s.gpu(0)), core_offset(s.gpu(1))), (Some(MhzOffset(0)), Some(MhzOffset(100))));
    assert!(s.gpu(0).fans_on_firmware());
}

#[tokio::test]
async fn return_to_stock_from_the_tray_resets_every_gpu() {
    let mut s = two_tuned_gpus().await;

    s.gui.reset_all().await.unwrap();

    assert_eq!(s.result().devices.len(), 2);
    assert_eq!((core_offset(s.gpu(0)), core_offset(s.gpu(1))), (Some(MhzOffset(0)), Some(MhzOffset(0))));
}

#[tokio::test]
async fn return_to_stock_works_even_where_tuning_is_known_broken() {
    let broken = CompatMatrix::from_toml(
        "[[entry]]\nvendor = \"simulated\"\nfeature = \"power_limit\"\nstatus = \"broken\"\nnote = \"sim\"\nevidence = \"test\"\n",
    )
    .unwrap();
    let mut s = setup_with(|dir| Running::with_policy(dir, 1, options(dir).policy, broken)).await;
    // Off stock by some other means: the matrix blocks the GUI from setting it.
    s.gpu(0).clone().set_power_limit(Milliwatts(250_000)).unwrap();

    s.gui.reset_selected().await.unwrap();

    assert!(s.result().all_applied, "{:#?}", s.result());
    assert_eq!(power_limit(s.gpu(0)), Some(Milliwatts(320_000)));
}

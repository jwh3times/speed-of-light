//! The profile manager in the GUI core: create, rename, duplicate, delete and apply the user's
//! profiles, the tray's *Apply profile*, and the actions that need an administrator (*Use at
//! startup*, *Clear*, *Install the service*) and autostart, which reach a fake per-OS module.
//! Against the real `Service` on simulated GPUs over in-memory streams, with a temporary profile
//! folder. No hardware, and nothing is ever run elevated.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use sol_core::backend::GpuDevice;
use sol_core::compat::CompatMatrix;
use sol_core::device::ClockDomain;
use sol_core::profile::Profile;
use sol_core::sim::SimulatedGpu;
use sol_core::tuner::SafetyPolicy;
use sol_core::units::Milliwatts;
use sol_gui::{
    Answer, GuiCore, ManagedProfile, ManagerView, NotRun, NoticeKind, NoticeView, ServiceView, StartupState,
    TuningView, Unreachable, View,
};
use sol_service::{Service, StartupProfile};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tempfile::TempDir;

mod common;
use common::*;

/// A service on simulated GPUs, a GUI connected to it that has polled once, the GUI's profile
/// folder and its fake per-OS module.
struct Setup {
    running: Running,
    gui: GuiCore<Duplex>,
    link: Duplex,
    platform: Arc<FakePlatform>,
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

    fn manager(&self) -> ManagerView {
        self.view().manager
    }

    fn notice(&self) -> NoticeView {
        self.view().notice.expect("a notice is shown")
    }

    fn folder(&self) -> PathBuf {
        self.root.path().join("profiles")
    }

    fn path(&self, file: &str) -> PathBuf {
        self.folder().join(file)
    }

    fn file(&self, name: &str) -> String {
        std::fs::read_to_string(self.path(name)).unwrap()
    }

    fn profile(&self, name: &str) -> Profile {
        Profile::from_toml(&self.file(name)).unwrap()
    }

    /// Put a profile file in the folder by hand, as a user editing it in Notepad would.
    fn write_file(&self, name: &str, text: &str) {
        std::fs::create_dir_all(self.folder()).unwrap();
        std::fs::write(self.path(name), text).unwrap();
    }

    /// Each file the manager lists, by name.
    fn listed(&self) -> Vec<String> {
        self.manager().profiles.iter().map(|p| p.file.clone()).collect()
    }

    fn listed_as(&self, file: &str) -> ManagedProfile {
        self.manager().profiles.into_iter().find(|p| p.file == file).expect("the file is listed")
    }

    /// Run the elevated command the core queued, as the shell does, off the core.
    async fn elevate(&mut self) {
        let elevation = self.gui.take_elevation().expect("an elevated command is queued");
        let done = elevation.run().await;
        self.gui.elevation_done(done);
    }
}

async fn setup_with(running: impl FnOnce(&Path) -> Running) -> Setup {
    let state = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let running = running(state.path());
    running.run(1);
    let platform = Arc::new(FakePlatform::default());
    let (mut gui, link) = gui_with_platform(&running, &root.path().join("profiles"), Arc::clone(&platform));
    gui.poll().await;
    Setup { running, gui, link, platform, root, _state: state }
}

async fn setup(gpus: usize) -> Setup {
    setup_with(|dir| Running::new(dir, gpus)).await
}

/// One GPU, under policy caps of 100 % power and ±150 MHz core.
async fn setup_capped() -> Setup {
    let policy = SafetyPolicy {
        allow_unverified: true,
        max_power_percent: Some(100.0),
        max_core_offset_mhz: Some(150),
        ..SafetyPolicy::default()
    };
    setup_with(|dir| Running::with_policy(dir, 1, policy, CompatMatrix::default())).await
}

/// A simulated GPU's power limit before anything is applied.
const STOCK: Milliwatts = Milliwatts(320_000);

fn power_limit(gpu: &SimulatedGpu) -> Option<Milliwatts> {
    gpu.tuning_state().unwrap().power_limit
}

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|a| (*a).to_string()).collect()
}

const QUIET: &str = "schema = 1\nname = \"quiet\"\n\n[power]\npercent = 80\n";
const HAND_EDITED: &str =
    "# my quiet profile\nschema = 1\nname = \"quiet\"\n\n[power]\npercent = 80 # cooler\n";

// The list.

#[tokio::test]
async fn the_manager_lists_every_profile_in_the_folder() {
    let s = setup(1).await;
    s.write_file("quiet.toml", QUIET);
    s.write_file("broken.toml", "schema = 1\nname = ");

    assert_eq!(s.listed(), ["broken.toml", "quiet.toml"]);
    let quiet = s.listed_as("quiet.toml");
    assert_eq!(quiet.name.as_deref(), Some("quiet"));
    assert_eq!(quiet.problem, None);
    let broken = s.listed_as("broken.toml");
    assert_eq!(broken.name, None);
    assert!(!broken.startup, "with no startup profile, no file is it");
    assert!(
        broken.problem.as_deref().unwrap().starts_with("broken.toml isn't a valid profile"),
        "{broken:?}"
    );
}

// Create.

#[tokio::test]
async fn create_writes_a_profile_for_the_selected_gpu_and_opens_it() {
    let mut s = setup(2).await;
    s.gui.select_device("sim:1").unwrap();

    s.gui.create_profile("quiet").unwrap();

    let written = s.profile("quiet.toml");
    assert_eq!(written.name, "quiet");
    assert_eq!(written.target.id.as_ref().map(ToString::to_string).as_deref(), Some("sim:1"));
    assert_eq!(s.listed(), ["quiet.toml"]);
    let d = s.view().draft.expect("the new profile is open in the tuning panel");
    assert_eq!(d.file.as_deref(), Some("quiet.toml"));
    assert!(!d.unsaved);
}

#[tokio::test]
async fn create_refuses_a_name_a_profile_already_has() {
    let mut s = setup(1).await;
    s.write_file("mine.toml", QUIET);

    let err = s.gui.create_profile("Quiet").unwrap_err();

    assert!(err.contains("already exists"), "{err}");
    assert_eq!(s.listed(), ["mine.toml"]);
    assert_eq!(s.view().draft, None);
}

// Rename.

#[tokio::test]
async fn rename_moves_the_file_and_renames_the_profile_in_it() {
    let mut s = setup(1).await;
    s.gui.create_profile("quiet").unwrap();
    s.gui.set_offset(ClockDomain::Core, Some(50)).unwrap();

    s.gui.rename_profile("quiet.toml", "silent").unwrap();

    assert_eq!(s.listed(), ["silent.toml"]);
    // The file holds what was saved, under its new name: the draft's unsaved change isn't saved.
    let renamed = s.profile("silent.toml");
    assert_eq!(renamed.name, "silent");
    assert_eq!(renamed.clocks.core_offset_mhz, None);
    // The open draft follows it, its unsaved change kept.
    let d = s.view().draft.unwrap();
    assert_eq!((d.name.as_str(), d.file.as_deref()), ("silent", Some("silent.toml")));
    assert!(d.unsaved);
    assert_eq!(d.core_offset.value, 50);
}

#[tokio::test]
async fn rename_to_the_same_name_moves_a_file_named_otherwise_to_that_names_file() {
    let mut s = setup(1).await;
    s.write_file("my quiet.toml", QUIET);

    s.gui.rename_profile("my quiet.toml", "quiet").unwrap();
    // Written by hand, so it asks first.
    s.gui.answer(Answer::Confirm).await.unwrap();

    assert_eq!(s.listed(), ["quiet.toml"]);
    assert_eq!(s.profile("quiet.toml").name, "quiet");
}

#[tokio::test]
async fn rename_can_change_only_the_case_of_a_name() {
    let mut s = setup(1).await;
    s.write_file("quiet.toml", QUIET);
    s.gui.open_profile("quiet.toml").unwrap();

    s.gui.rename_profile("quiet.toml", "Quiet").unwrap();
    s.gui.answer(Answer::Confirm).await.unwrap();

    assert_eq!(s.profile(&s.listed()[0]).name, "Quiet");
    assert_eq!(s.view().draft.unwrap().name, "Quiet", "its own open draft is no clash");
}

#[tokio::test]
async fn rename_refuses_a_name_an_unsaved_draft_has() {
    let mut s = setup(1).await;
    s.write_file("quiet.toml", QUIET);
    s.write_file("loud.toml", &QUIET.replace("quiet", "loud"));
    s.gui.open_profile("quiet.toml").unwrap();
    s.gui.delete_profile("quiet.toml").unwrap();
    s.gui.answer(Answer::Confirm).await.unwrap();

    let err = s.gui.rename_profile("loud.toml", "quiet").unwrap_err();

    assert!(err.contains("already"), "{err}");
    assert_eq!(s.listed(), ["loud.toml"]);
}

#[tokio::test]
async fn rename_refuses_a_name_another_profile_has() {
    let mut s = setup(1).await;
    s.write_file("quiet.toml", QUIET);
    s.write_file("loud.toml", &QUIET.replace("quiet", "loud"));

    let err = s.gui.rename_profile("quiet.toml", "LOUD").unwrap_err();

    assert!(err.contains("already"), "{err}");
    assert_eq!(s.listed(), ["loud.toml", "quiet.toml"]);
    assert_eq!(s.file("quiet.toml"), QUIET);
}

#[tokio::test]
async fn renaming_a_hand_edited_file_asks_before_it_rewrites_it() {
    let mut s = setup(1).await;
    s.write_file("quiet.toml", HAND_EDITED);

    s.gui.rename_profile("quiet.toml", "silent").unwrap();
    let q = s.view().question.expect("renaming a hand-edited file asks");
    assert_eq!(q.title, "Rename quiet.toml?");
    assert_eq!(s.listed(), ["quiet.toml"], "nothing changes before the answer");

    s.gui.answer(Answer::Cancel).await.unwrap();
    assert_eq!(s.file("quiet.toml"), HAND_EDITED);

    s.gui.rename_profile("quiet.toml", "silent").unwrap();
    s.gui.answer(Answer::Confirm).await.unwrap();
    assert_eq!(s.listed(), ["silent.toml"]);
    assert_eq!(s.profile("silent.toml").name, "silent");
}

#[tokio::test]
async fn a_hand_edited_file_can_be_kept_by_saving_a_renamed_copy() {
    let mut s = setup(1).await;
    s.write_file("quiet.toml", HAND_EDITED);

    s.gui.rename_profile("quiet.toml", "silent").unwrap();
    let answers: Vec<_> = s.view().question.unwrap().choices.iter().map(|c| c.answer).collect();
    assert_eq!(answers, [Answer::Confirm, Answer::SaveAsCopy, Answer::Cancel]);
    s.gui.answer(Answer::SaveAsCopy).await.unwrap();

    assert_eq!(s.listed(), ["quiet.toml", "silent.toml"]);
    assert_eq!(s.file("quiet.toml"), HAND_EDITED, "the original is kept, comments and all");
    assert_eq!(s.profile("silent.toml").name, "silent");
}

// Duplicate.

#[tokio::test]
async fn duplicate_writes_a_copy_under_a_new_name_and_leaves_the_original() {
    let mut s = setup(1).await;
    s.write_file("quiet.toml", HAND_EDITED);

    let first = s.gui.duplicate_profile("quiet.toml").unwrap();
    let second = s.gui.duplicate_profile("quiet.toml").unwrap();

    assert_eq!(first, "quiet (copy).toml");
    assert_eq!(second, "quiet (copy 2).toml");
    assert_eq!(s.file("quiet.toml"), HAND_EDITED, "the original is untouched, comments and all");
    let copy = s.profile("quiet (copy 2).toml");
    assert_eq!(copy.name, "quiet (copy 2)");
    assert_eq!(copy.power, s.profile("quiet.toml").power);
}

// Delete.

#[tokio::test]
async fn delete_asks_first_then_removes_the_file() {
    let mut s = setup(1).await;
    s.write_file("quiet.toml", QUIET);

    s.gui.delete_profile("quiet.toml").unwrap();
    let q = s.view().question.expect("deleting asks first");
    assert_eq!(q.title, "Delete quiet.toml?");
    s.gui.answer(Answer::Cancel).await.unwrap();
    assert_eq!(s.listed(), ["quiet.toml"]);

    s.gui.delete_profile("quiet.toml").unwrap();
    s.gui.answer(Answer::Confirm).await.unwrap();
    assert!(s.listed().is_empty());
    assert!(!s.path("quiet.toml").exists());
}

#[tokio::test]
async fn deleting_an_open_profiles_file_keeps_its_draft_as_unsaved() {
    let mut s = setup(1).await;
    s.write_file("quiet.toml", QUIET);
    s.gui.open_profile("quiet.toml").unwrap();

    s.gui.delete_profile("quiet.toml").unwrap();
    s.gui.answer(Answer::Confirm).await.unwrap();

    let d = s.view().draft.expect("the draft stays open");
    assert_eq!(d.file, None);
    assert!(d.unsaved);
    assert_eq!(s.gui.unsaved(), ["quiet"]);
}

// Apply.

#[tokio::test]
async fn apply_from_the_list_applies_the_file_not_its_unsaved_draft() {
    let mut s = setup(1).await;
    s.write_file("quiet.toml", QUIET);
    s.gui.open_profile("quiet.toml").unwrap();
    s.gui.set_power(Some(90.0)).unwrap();

    s.gui.apply_profile("quiet.toml").await.unwrap();

    assert_eq!(power_limit(s.gpu(0)), Some(Milliwatts(256_000)), "80 % of 320 W, as the file says");
    assert!(s.view().result.unwrap().all_applied);
}

#[tokio::test]
async fn applying_a_profile_for_several_gpus_from_the_list_asks_first() {
    let mut s = setup(2).await;
    s.write_file("quiet.toml", QUIET);

    s.gui.apply_profile("quiet.toml").await.unwrap();
    assert_eq!(s.view().question.expect("it asks").title, "Apply to 2 GPUs?");
    assert_eq!(power_limit(s.gpu(0)), Some(STOCK), "nothing is applied before the answer");

    s.gui.answer(Answer::Confirm).await.unwrap();
    assert_eq!(power_limit(s.gpu(0)), Some(Milliwatts(256_000)));
    assert_eq!(power_limit(s.gpu(1)), Some(Milliwatts(256_000)));
}

// The tray's Apply profile.

#[tokio::test]
async fn the_tray_lists_the_profiles_it_can_apply() {
    let s = setup(1).await;
    s.write_file("quiet.toml", QUIET);
    s.write_file("broken.toml", "nope");

    let tray: Vec<_> = s.manager().tray_profiles().into_iter().map(|p| (p.file, p.name)).collect();

    assert_eq!(tray, [("quiet.toml".to_string(), "quiet".to_string())]);
}

#[tokio::test]
async fn a_tray_apply_that_fully_applies_leaves_the_window_closed() {
    let mut s = setup(1).await;
    s.write_file("quiet.toml", QUIET);

    let open_window = s.gui.apply_from_tray("quiet.toml").await;

    assert!(!open_window);
    assert_eq!(power_limit(s.gpu(0)), Some(Milliwatts(256_000)));
}

#[tokio::test]
async fn a_tray_apply_that_isnt_fully_applied_opens_the_window_on_its_results() {
    let mut s = setup_capped().await;
    s.write_file("hot.toml", "schema = 1\nname = \"hot\"\n\n[power]\npercent = 105\n");

    let open_window = s.gui.apply_from_tray("hot.toml").await;

    assert!(open_window);
    let r = s.view().result.expect("the window opens on the result");
    assert!(!r.all_applied, "{r:#?}");
}

#[tokio::test]
async fn a_tray_apply_that_cant_happen_opens_the_window_on_why() {
    let mut s = setup(1).await;
    s.write_file("quiet.toml", QUIET);
    s.link.take_down(Unreachable::Stopped);
    s.gui.poll().await;

    let open_window = s.gui.apply_from_tray("quiet.toml").await;

    assert!(open_window);
    let n = s.notice();
    assert_eq!(n.kind, NoticeKind::Failed);
    assert!(n.text.contains("quiet"), "{n:?}");
}

#[tokio::test]
async fn a_tray_apply_to_several_gpus_opens_the_window_on_its_question() {
    let mut s = setup(2).await;
    s.write_file("quiet.toml", QUIET);

    let open_window = s.gui.apply_from_tray("quiet.toml").await;

    assert!(open_window);
    assert!(s.view().question.is_some());
    assert_eq!(power_limit(s.gpu(0)), Some(STOCK), "nothing is applied before the answer");
}

#[tokio::test]
async fn a_tray_apply_opens_the_window_on_its_question_after_an_earlier_full_apply() {
    let mut s = setup(2).await;
    let only_first = QUIET.replace("name = \"quiet\"\n", "name = \"first\"\n\n[target]\nid = \"sim:0\"\n");
    s.write_file("first.toml", &only_first);
    s.write_file("quiet.toml", QUIET);
    assert!(!s.gui.apply_from_tray("first.toml").await, "the earlier apply fully applied");

    let open_window = s.gui.apply_from_tray("quiet.toml").await;

    assert!(open_window);
    assert_eq!(s.view().question.unwrap().title, "Apply to 2 GPUs?");
}

#[tokio::test]
async fn a_tray_apply_never_replaces_a_question_the_window_is_asking() {
    let mut s = setup(2).await;
    s.write_file("quiet.toml", QUIET);
    s.gui.delete_profile("quiet.toml").unwrap();

    let open_window = s.gui.apply_from_tray("quiet.toml").await;

    assert!(open_window, "the window opens on the question still waiting");
    assert_eq!(s.view().question.unwrap().title, "Delete quiet.toml?");
    assert_eq!(s.notice().kind, NoticeKind::Failed);
    assert_eq!(power_limit(s.gpu(0)), Some(STOCK));
}

// Use at startup and Clear.

#[tokio::test]
async fn use_at_startup_runs_the_installed_services_set_startup_profile_on_the_file() {
    let mut s = setup(1).await;
    s.write_file("quiet.toml", QUIET);

    s.gui.use_at_startup("quiet.toml").unwrap();
    assert!(s.platform.ran().is_empty(), "nothing runs until the shell takes it");
    assert_eq!(s.notice().kind, NoticeKind::Waiting);
    assert!(!s.notice().dismissable, "answering the prompt ends it");
    s.gui.dismiss_notice();
    assert_eq!(s.notice().kind, NoticeKind::Waiting);
    s.elevate().await;

    let full = s.path("quiet.toml").to_string_lossy().into_owned();
    assert_eq!(
        s.platform.ran(),
        [Ran { program: PathBuf::from(INSTALLED_SERVICE), args: args(&["set-startup-profile", &full]) }]
    );
    let n = s.notice();
    assert_eq!(n.kind, NoticeKind::Done);
    assert_eq!(
        n.text,
        "\"quiet\" is the startup profile now. It takes effect at the next service start: nothing changes now."
    );
}

#[tokio::test]
async fn clear_runs_set_startup_profile_clear() {
    let mut s = setup(1).await;

    s.gui.clear_startup_profile().unwrap();
    s.elevate().await;

    assert_eq!(
        s.platform.ran(),
        [Ran { program: PathBuf::from(INSTALLED_SERVICE), args: args(&["set-startup-profile", "--clear"]) }]
    );
    assert_eq!(
        s.notice().text,
        "The startup profile is cleared. From the next service start, the GPUs start at stock."
    );
}

#[tokio::test]
async fn a_failed_elevated_command_says_nothing_changed_and_how_to_see_why() {
    let mut s = setup(1).await;
    s.platform.will(Ok(1));

    s.gui.clear_startup_profile().unwrap();
    s.elevate().await;

    let n = s.notice();
    assert_eq!(n.kind, NoticeKind::Failed);
    assert_eq!(
        n.text,
        format!(
            "Clearing the startup profile failed (exit code 1), so nothing changed. To see why, run `{INSTALLED_SERVICE} set-startup-profile --clear` as an administrator."
        )
    );
    assert!(n.dismissable);
}

#[tokio::test]
async fn a_declined_administrator_prompt_changes_nothing() {
    let mut s = setup(1).await;
    s.write_file("quiet.toml", QUIET);
    s.platform.will(Err(NotRun::Declined));

    s.gui.use_at_startup("quiet.toml").unwrap();
    s.elevate().await;

    let n = s.notice();
    assert_eq!(n.kind, NoticeKind::Failed);
    assert_eq!(n.text, "You said no to the administrator prompt, so nothing changed.");
}

#[tokio::test]
async fn only_one_administrator_prompt_at_a_time() {
    let mut s = setup(1).await;
    s.write_file("quiet.toml", QUIET);
    s.gui.use_at_startup("quiet.toml").unwrap();
    let pending = s.gui.take_elevation().unwrap();

    let err = s.gui.clear_startup_profile().unwrap_err();
    assert!(err.contains("administrator prompt"), "{err}");
    assert!(s.gui.take_elevation().is_none());

    s.gui.elevation_done(pending.run().await);
    s.gui.clear_startup_profile().unwrap();
    assert!(s.gui.take_elevation().is_some());
}

#[tokio::test]
async fn a_queued_prompt_the_shell_hasnt_taken_yet_still_blocks_another() {
    let mut s = setup(1).await;
    s.write_file("quiet.toml", QUIET);
    s.gui.use_at_startup("quiet.toml").unwrap();

    let err = s.gui.clear_startup_profile().unwrap_err();

    assert!(err.contains("administrator prompt"), "{err}");
    s.elevate().await;
    let ran = s.platform.ran();
    assert_eq!(ran.len(), 1, "{ran:?}");
    assert_eq!(ran[0].args[0], "set-startup-profile");
    assert_ne!(ran[0].args[1], "--clear", "the first one queued is the one that runs");
}

#[tokio::test]
async fn use_at_startup_refuses_a_file_that_isnt_a_valid_profile_without_a_prompt() {
    let mut s = setup(1).await;
    s.write_file("broken.toml", "schema = 1\nname = ");

    let err = s.gui.use_at_startup("broken.toml").unwrap_err();

    assert!(err.contains("isn't a valid profile"), "{err}");
    assert!(s.gui.take_elevation().is_none());
}

#[tokio::test]
async fn use_at_startup_warns_first_when_the_profile_breaks_a_policy_cap() {
    let mut s = setup_capped().await;
    s.write_file(
        "hot.toml",
        "schema = 1\nname = \"hot\"\n\n[power]\npercent = 105\n\n[clocks]\ncore_offset_mhz = 200\n",
    );

    s.gui.use_at_startup("hot.toml").unwrap();

    let q = s.view().question.expect("it warns before the prompt");
    assert_eq!(q.title, "Use hot at startup anyway?");
    // 105 % of 320 W is inside the driver's range (up to 350 W), past the 100 % cap.
    assert!(q.text.contains("power limit 336.0 W: 336.0 W exceeds the policy cap 320.0 W"), "{}", q.text);
    assert!(q.text.contains("core offset +200 MHz"), "{}", q.text);
    assert!(s.gui.take_elevation().is_none(), "no prompt before the answer");

    s.gui.answer(Answer::Cancel).await.unwrap();
    assert!(s.gui.take_elevation().is_none());

    s.gui.use_at_startup("hot.toml").unwrap();
    s.gui.answer(Answer::Confirm).await.unwrap();
    s.elevate().await;
    assert_eq!(s.platform.ran().len(), 1);
    assert_eq!(s.platform.ran()[0].args[0], "set-startup-profile");
}

#[tokio::test]
async fn a_profile_within_the_caps_goes_straight_to_the_prompt() {
    let mut s = setup_capped().await;
    s.write_file("quiet.toml", QUIET);

    s.gui.use_at_startup("quiet.toml").unwrap();

    assert_eq!(s.view().question, None);
    assert!(s.gui.take_elevation().is_some());
}

#[tokio::test]
async fn the_dashboard_names_the_file_the_startup_profile_came_from() {
    let state = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let gpu = sim("sim:0");
    let mut opts = options(state.path());
    opts.startup_profile = Some(StartupProfile::Trusted(Profile::from_toml(QUIET).unwrap()));
    let running = Running::with(
        Service::with_devices(vec![Box::new(gpu.clone())], opts, CompatMatrix::default()),
        vec![gpu],
    );
    let folder = root.path().join("profiles");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("my quiet.toml"), QUIET).unwrap();
    let (mut gui, _) = gui_with_profiles(&running, &folder);

    let view: View = gui.poll().await;

    let startup = view.startup_profile.unwrap();
    assert_eq!(startup.name.as_deref(), Some("quiet"));
    assert_eq!(startup.file.as_deref(), Some("my quiet.toml"));
    // The service keeps its own copy, so the file is only named as the profile of that name.
    assert_eq!(startup.label, "quiet: the name of your profile my quiet.toml");
    let manager = gui.tuning().manager;
    assert!(manager.profiles[0].startup, "{manager:?}");
    assert!(manager.clear_offered, "there is a startup profile to clear");
}

/// An installed service on one simulated GPU, started with the startup profile stored in `state`
/// (`startup-profile.toml`, a file the test changes the way `set-startup-profile` does), and a
/// GUI whose profile folder holds `quiet.toml`. Returns the stored file's path.
async fn installed_service(state: &Path, root: &Path) -> (Running, GuiCore<Duplex>, PathBuf) {
    let stored = state.join("startup-profile.toml");
    let load = {
        let stored = stored.clone();
        // As `host::stored_startup_profile` loads it, but a test's file isn't administrator-owned.
        move || stored.exists().then(|| sol_service::host::load_startup_profile(&stored, false))
    };
    let mut opts = options(state);
    opts.startup_profile = load.clone()();
    let gpu = sim("sim:0");
    let service = Service::with_devices(vec![Box::new(gpu.clone())], opts, CompatMatrix::default())
        .with_stored_startup_profile(load);
    let running = Running::with(service, vec![gpu]);
    let folder = root.join("profiles");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("quiet.toml"), QUIET).unwrap();
    let (mut gui, _) = gui_with_profiles(&running, &folder);
    gui.poll().await;
    (running, gui, stored)
}

#[tokio::test]
async fn a_startup_profile_set_while_the_service_runs_shows_before_its_next_start() {
    let (state, root) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (_running, mut gui, stored) = installed_service(state.path(), root.path()).await;
    let manager = gui.tuning().manager;
    assert!(!manager.profiles[0].startup && !manager.clear_offered, "{manager:?}");

    // *Use at startup* on quiet.toml, once the administrator prompt is answered.
    std::fs::write(&stored, QUIET).unwrap();
    let view = gui.poll().await;

    let manager = gui.tuning().manager;
    assert!(manager.profiles[0].startup, "the badge moves at once: {manager:?}");
    assert!(manager.clear_offered, "there is a startup profile to clear");
    let startup = view.startup_profile.unwrap();
    assert_eq!(startup.state, StartupState::None, "nothing was applied at this start");
    assert_eq!(
        startup.next.as_deref(),
        Some("\"quiet\", set since this start: the service applies it when it next starts.")
    );
}

#[tokio::test]
async fn a_startup_profile_cleared_while_the_service_runs_shows_before_its_next_start() {
    let (state, root) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    std::fs::write(state.path().join("startup-profile.toml"), QUIET).unwrap();
    let (_running, mut gui, stored) = installed_service(state.path(), root.path()).await;
    assert!(gui.tuning().manager.profiles[0].startup);

    // *Clear startup profile*, once the administrator prompt is answered.
    std::fs::remove_file(&stored).unwrap();
    let view = gui.poll().await;

    let manager = gui.tuning().manager;
    assert!(!manager.profiles[0].startup, "the badge goes at once: {manager:?}");
    assert!(!manager.clear_offered, "there is nothing left to clear");
    let startup = view.startup_profile.unwrap();
    assert_eq!(startup.state, StartupState::Applied, "this start applied it");
    assert_eq!(startup.name.as_deref(), Some("quiet"));
    assert_eq!(
        startup.next.as_deref(),
        Some("None, cleared since this start: the GPUs start at stock from the next start.")
    );
}

#[tokio::test]
async fn the_next_start_goes_unsaid_while_it_is_what_this_start_loaded() {
    let (state, root) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    std::fs::write(state.path().join("startup-profile.toml"), QUIET).unwrap();
    let (_running, mut gui, _) = installed_service(state.path(), root.path()).await;
    assert_eq!(gui.poll().await.startup_profile.unwrap().next, None);
}

#[tokio::test]
async fn clear_is_offered_only_when_there_is_a_startup_profile() {
    let mut s = setup(1).await;
    assert!(!s.manager().clear_offered, "the service has none");

    s.link.take_down(Unreachable::Stopped);
    s.gui.poll().await;
    assert!(!s.manager().clear_offered, "while the service can't say, it isn't offered");
}

// Install the service.

fn install_offered(view: &View) -> bool {
    matches!(view.service, ServiceView::Unreachable { install: true, .. })
}

#[tokio::test]
async fn install_is_offered_only_when_the_service_isnt_installed() {
    let mut s = setup(1).await;
    assert!(!install_offered(&s.gui.poll().await));
    assert!(s.gui.install_service().is_err());

    s.link.take_down(Unreachable::Stopped);
    assert!(!install_offered(&s.gui.poll().await));
    assert!(s.gui.install_service().is_err());

    s.link.take_down(Unreachable::NotInstalled);
    assert!(install_offered(&s.gui.poll().await));
    s.gui.install_service().unwrap();
    s.elevate().await;

    assert_eq!(s.platform.ran(), [Ran { program: PathBuf::from(BUNDLED_SERVICE), args: args(&["install"]) }]);
    assert_eq!(s.notice().kind, NoticeKind::Done);
}

#[tokio::test]
async fn a_development_build_can_install_a_simulated_service() {
    let mut s = setup(1).await;
    s.gui.set_install_simulation(Some(2));
    s.link.take_down(Unreachable::NotInstalled);
    s.gui.poll().await;

    s.gui.install_service().unwrap();
    s.elevate().await;

    assert_eq!(s.platform.ran()[0].args, args(&["install", "--simulate", "2"]));
}

// Autostart.

#[tokio::test]
async fn autostart_is_off_by_default_and_the_toggle_adds_and_removes_it() {
    let mut s = setup(1).await;
    assert!(!s.manager().autostart.on);
    assert!(!s.platform.autostart_on());

    s.gui.set_autostart(true).unwrap();
    assert!(s.platform.autostart_on());
    assert!(s.manager().autostart.on);

    s.gui.set_autostart(false).unwrap();
    assert!(!s.platform.autostart_on());
    assert!(!s.manager().autostart.on);
}

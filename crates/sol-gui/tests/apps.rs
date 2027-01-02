//! App rules in the GUI core (#19, ADR 0007): switching to an application's profile when it starts
//! and back when it exits, through the same requests a click sends. Against the real `Service` on
//! simulated GPUs over in-memory streams, with a temporary profile folder and a fake per-OS module
//! whose process list the tests edit. No hardware.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use sol_core::backend::GpuDevice;
use sol_core::compat::CompatMatrix;
use sol_core::profile::Profile;
use sol_core::sim::SimulatedGpu;
use sol_core::tuner::SafetyPolicy;
use sol_core::units::Milliwatts;
use sol_gui::{Answer, AppsView, GuiCore, Unreachable};
use sol_ipc::{Request, Response};
use sol_service::{Service, ServiceOptions, StartupProfile};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tempfile::TempDir;

mod common;
use common::*;

/// A simulated GPU's power limit at stock, and under the profiles every setup saves.
const STOCK: Milliwatts = Milliwatts(320_000);
const GAMING: Milliwatts = Milliwatts(336_000);
const BENCH: Milliwatts = Milliwatts(288_000);
const QUIET: Milliwatts = Milliwatts(256_000);

const GAME: &str = "Cyberpunk2077.exe";
const BENCHMARK: &str = "bench.exe";

/// A profile setting the power limit to `percent` of stock on every GPU.
fn power_profile(name: &str, percent: u32) -> String {
    format!("schema = 1\nname = \"{name}\"\n\n[power]\npercent = {percent}\n")
}

fn parsed(text: &str) -> Profile {
    Profile::from_toml(text).unwrap()
}

#[derive(Clone, Copy, Default)]
enum StatusFault {
    #[default]
    None,
    InvalidPolicy,
    ExitDuringStatus,
    GuardAfterReset,
    Guard,
}

struct Setup {
    running: Running,
    gui: GuiCore<Duplex>,
    link: Duplex,
    platform: Arc<FakePlatform>,
    writes: Arc<Mutex<Vec<Request>>>,
    fault: Arc<Mutex<StatusFault>>,
    root: TempDir,
    state: TempDir,
}

impl Setup {
    /// `gpus` simulated GPUs, the profiles `gaming` (105 %), `bench` (90 %) and `quiet` (80 %)
    /// saved, and a GUI that has polled once. No rules yet.
    async fn new(gpus: usize) -> Setup {
        Setup::with(|dir| Running::new(dir, gpus)).await
    }

    async fn with(running: impl FnOnce(&Path) -> Running) -> Setup {
        let state = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let running = running(state.path());
        running.run(1);
        let platform = Arc::new(FakePlatform::default());
        let writes = Arc::new(Mutex::new(Vec::new()));
        let sent = writes.clone();
        let fault = Arc::new(Mutex::new(StatusFault::None));
        let scripted = fault.clone();
        let processes = platform.clone();
        let handle = running.handler();
        let link = Duplex::to(Arc::new(move |req| {
            let mut fault = scripted.lock().unwrap();
            if matches!(req, Request::Reset { .. }) && matches!(*fault, StatusFault::GuardAfterReset) {
                *fault = StatusFault::Guard;
            }
            if matches!(req, Request::ApplyProfile { .. } | Request::Reset { .. } | Request::SetFan { .. }) {
                sent.lock().unwrap().push(req.clone());
            }
            let mut response = handle(req);
            if let Response::Status { policy, guard, .. } = &mut response {
                match *fault {
                    StatusFault::ExitDuringStatus => processes.exit(GAME),
                    StatusFault::InvalidPolicy => *policy = None,
                    StatusFault::Guard => {
                        *guard = Some(sol_core::crashguard::Sentinel {
                            profile: "gaming".into(),
                            armed_at_unix: 1,
                            pid: 1,
                        })
                    }
                    _ => {}
                }
            }
            response
        }));
        let gui = GuiCore::new(link.clone(), root.path().join("profiles"), platform.clone());
        let mut s = Setup { running, gui, link, platform, writes, fault, root, state };
        s.save("gaming", &power_profile("gaming", 105));
        s.save("bench", &power_profile("bench", 90));
        s.save("quiet", &power_profile("quiet", 80));
        s.gui.poll().await;
        s
    }

    fn take_writes(&self) -> Vec<Request> {
        std::mem::take(&mut *self.writes.lock().unwrap())
    }

    fn gpu(&self, i: usize) -> &SimulatedGpu {
        &self.running.gpus[i]
    }

    fn power(&self, i: usize) -> Milliwatts {
        self.gpu(i).tuning_state().unwrap().power_limit.unwrap()
    }

    fn folder(&self) -> PathBuf {
        self.root.path().join("profiles")
    }

    fn rules_path(&self) -> PathBuf {
        self.root.path().join("app-rules.toml")
    }

    fn save(&self, name: &str, text: &str) {
        std::fs::create_dir_all(self.folder()).unwrap();
        std::fs::write(self.folder().join(format!("{name}.toml")), text).unwrap();
    }

    fn remove(&self, name: &str) {
        std::fs::remove_file(self.folder().join(format!("{name}.toml"))).unwrap();
    }

    fn apps(&self) -> AppsView {
        self.gui.tuning().manager.apps
    }

    fn line(&self) -> Option<String> {
        self.apps().line
    }

    async fn rule(&mut self, app: &str, profile: &str) {
        self.gui.add_app_rule(app, profile).await.unwrap();
    }

    async fn launch(&mut self, exe: &str) {
        self.platform.launch(exe);
        self.gui.check_apps().await;
    }

    async fn exit(&mut self, exe: &str) {
        self.platform.exit(exe);
        self.gui.check_apps().await;
    }

    /// The profile the service says is active on each GPU.
    fn active(&self) -> Vec<Option<String>> {
        match self.running.service.lock().unwrap().handle(Request::Status) {
            Response::Status { devices, .. } => devices.into_iter().map(|d| d.active_profile).collect(),
            other => panic!("unexpected reply {other:?}"),
        }
    }

    /// Another client applies the saved profile `name` (as `sol apply` would), straight to the
    /// service.
    fn applied_elsewhere(&self, name: &str) {
        let text = std::fs::read_to_string(self.folder().join(format!("{name}.toml"))).unwrap();
        let reply = self
            .running
            .service
            .lock()
            .unwrap()
            .handle(Request::ApplyProfile { profile: parsed(&text), allow_unverified: false });
        assert!(matches!(reply, Response::Applied { .. }), "{reply:?}");
    }

    /// From now on the service refuses every apply, as it does when its config was rejected. The
    /// GUI's connection stays up.
    fn block_writes(&self) {
        let mut svc = self.running.service.lock().unwrap();
        let devices = self.running.gpus.iter().map(|g| Box::new(g.clone()) as Box<dyn GpuDevice>).collect();
        let opts = ServiceOptions {
            policy_inputs: sol_service::config::ConfigOrigin::Rejected(sol_ipc::RejectCause::Invalid).into(),
            ..options(self.state.path())
        };
        *svc = Service::with_devices(devices, opts, CompatMatrix::default());
    }

    /// The service stops gracefully and starts again, applying `startup` if given, while the GUI's
    /// connection is down.
    fn restart(&self, startup: Option<&str>) {
        self.link.take_down(Unreachable::Stopped);
        let mut svc = self.running.service.lock().unwrap();
        svc.shutdown();
        let devices = self.running.gpus.iter().map(|g| Box::new(g.clone()) as Box<dyn GpuDevice>).collect();
        let startup_profile = startup.map(|n| {
            let text = std::fs::read_to_string(self.folder().join(format!("{n}.toml"))).unwrap();
            StartupProfile::Trusted(parsed(&text))
        });
        let opts = ServiceOptions { startup_profile, ..options(self.state.path()) };
        *svc = Service::with_devices(devices, opts, CompatMatrix::default());
        svc.startup().unwrap();
        drop(svc);
        self.link.bring_up();
    }
}

#[tokio::test]
async fn an_applications_profile_is_applied_while_it_runs_and_the_earlier_one_comes_back_when_it_exits() {
    let mut s = Setup::new(1).await;
    s.gui.apply_profile("quiet.toml").await.unwrap();
    s.rule(GAME, "gaming").await;
    assert_eq!(s.power(0), QUIET, "nothing switches before the game starts");

    s.launch(GAME).await;
    assert_eq!(s.power(0), GAMING);
    assert_eq!(s.active(), [Some("gaming".to_string())]);
    assert_eq!(s.line().as_deref(), Some("quiet → Cyberpunk2077.exe: gaming"));
    assert!(s.apps().rules[0].active);
    let view = s.gui.poll().await;
    assert_eq!(view.switching.as_deref(), Some("quiet → Cyberpunk2077.exe: gaming"));
    assert_eq!(view.status_line, "quiet → Cyberpunk2077.exe: gaming");
    assert!(
        view.tooltip.starts_with("Speed of Light\nquiet → Cyberpunk2077.exe: gaming\n"),
        "{}",
        view.tooltip
    );

    s.exit(GAME).await;
    assert_eq!(s.power(0), QUIET);
    assert_eq!(s.active(), [Some("quiet".to_string())]);
    assert_eq!(s.line(), None);
    assert_eq!(s.gui.poll().await.status_line, "Connected to the service.");
}

#[tokio::test]
async fn a_rule_matches_the_executable_whatever_the_case_of_its_name() {
    let mut s = Setup::new(1).await;
    s.rule("cyberpunk2077.EXE", "gaming").await;
    s.launch(GAME).await;
    assert_eq!(s.power(0), GAMING);
}

#[tokio::test]
async fn the_most_recent_launch_wins_and_an_exit_falls_back_to_the_application_still_running() {
    let mut s = Setup::new(1).await;
    s.gui.apply_profile("quiet.toml").await.unwrap();
    s.rule(GAME, "gaming").await;
    s.rule(BENCHMARK, "bench").await;

    s.launch(GAME).await;
    assert_eq!(s.power(0), GAMING);
    s.launch(BENCHMARK).await;
    assert_eq!(s.power(0), BENCH);
    assert_eq!(s.line().as_deref(), Some("quiet → bench.exe: bench"));

    s.exit(BENCHMARK).await;
    assert_eq!(s.power(0), GAMING);
    assert_eq!(s.line().as_deref(), Some("quiet → Cyberpunk2077.exe: gaming"));
    s.exit(GAME).await;
    assert_eq!(s.power(0), QUIET);
}

#[tokio::test]
async fn applying_a_profile_or_returning_to_stock_by_hand_ends_the_switch_and_the_exit_changes_nothing() {
    let mut s = Setup::new(1).await;
    s.gui.apply_profile("quiet.toml").await.unwrap();
    s.rule(GAME, "gaming").await;
    s.launch(GAME).await;
    assert_eq!(s.power(0), GAMING);

    s.gui.apply_profile("bench.toml").await.unwrap();
    assert_eq!(s.power(0), BENCH);
    assert_eq!(
        s.line().as_deref(),
        Some(
            "Automatic switching stepped aside: you applied a profile by hand, so it stays when Cyberpunk2077.exe exits."
        )
    );
    s.gui.check_apps().await;
    assert_eq!(s.power(0), BENCH, "the game still runs, and the choice by hand stands");
    s.exit(GAME).await;
    assert_eq!(s.power(0), BENCH);

    // The next launch switches again, and returning to stock by hand ends that switch too.
    s.launch(GAME).await;
    assert_eq!(s.power(0), GAMING);
    assert_eq!(s.line().as_deref(), Some("bench → Cyberpunk2077.exe: gaming"));
    s.gui.reset_all().await.unwrap();
    assert_eq!(s.power(0), STOCK);
    assert_eq!(
        s.line().as_deref(),
        Some(
            "Automatic switching stepped aside: you returned to stock by hand, so it stays when Cyberpunk2077.exe exits."
        )
    );
    s.exit(GAME).await;
    assert_eq!(s.power(0), STOCK);
    assert_eq!(s.active(), [None]);
}

#[tokio::test]
async fn recovery_checks_which_apps_are_still_running_after_status_arrives() {
    let mut s = Setup::new(1).await;
    s.rule(GAME, "gaming").await;
    *s.fault.lock().unwrap() = StatusFault::InvalidPolicy;
    s.launch(GAME).await;
    assert!(s.take_writes().is_empty());
    assert!(s.line().unwrap().contains("invalid write policy"));
    *s.fault.lock().unwrap() = StatusFault::ExitDuringStatus;
    s.gui.check_apps().await;
    assert!(s.take_writes().is_empty(), "the game exited during the status request");
    assert_eq!(s.power(0), STOCK);
    *s.fault.lock().unwrap() = StatusFault::None;
    s.launch(GAME).await;
    assert_eq!(s.power(0), GAMING);
}

#[tokio::test]
async fn a_manual_reset_while_paused_stands_when_policy_recovers() {
    let mut s = Setup::new(1).await;
    s.rule(GAME, "gaming").await;
    s.launch(GAME).await;
    *s.fault.lock().unwrap() = StatusFault::InvalidPolicy;
    s.gui.check_apps().await;
    assert!(!s.apps().rules[0].active);
    s.gui.reset_all().await.unwrap();
    assert_eq!(s.power(0), STOCK);
    s.take_writes();
    *s.fault.lock().unwrap() = StatusFault::None;
    s.gui.check_apps().await;
    s.exit(GAME).await;
    assert!(s.take_writes().is_empty());
    assert_eq!(s.power(0), STOCK);
    s.launch(GAME).await;
    assert_eq!(s.power(0), GAMING);
}

#[tokio::test]
async fn another_clients_reset_during_a_pause_stands_after_recovery() {
    let mut s = Setup::new(1).await;
    s.rule(GAME, "gaming").await;
    s.launch(GAME).await;
    assert_eq!(s.power(0), GAMING);
    *s.fault.lock().unwrap() = StatusFault::InvalidPolicy;
    s.gui.check_apps().await;
    assert_eq!(s.take_writes().len(), 1);
    let reply = s.running.service.lock().unwrap().handle(Request::Reset { device: None });
    assert!(matches!(reply, Response::Applied { .. }));
    assert_eq!(s.power(0), STOCK);
    *s.fault.lock().unwrap() = StatusFault::None;
    s.gui.check_apps().await;
    // The override must outlast the first healthy poll.
    s.gui.check_apps().await;
    assert!(s.line().unwrap().contains("stepped aside"));
    s.exit(GAME).await;
    assert!(s.take_writes().is_empty());
    assert_eq!(s.power(0), STOCK);
}

#[tokio::test]
async fn a_new_launch_applies_the_saved_profile_even_when_startup_has_the_same_name() {
    let mut s = Setup::new(1).await;
    s.save("gaming", &power_profile("gaming", 80));
    s.restart(Some("gaming"));
    assert_eq!(s.power(0), QUIET);
    s.save("gaming", &power_profile("gaming", 105));
    s.rule(GAME, "gaming").await;
    s.launch(GAME).await;
    assert_eq!(s.power(0), GAMING);
}

#[tokio::test]
async fn a_game_that_exited_and_restarted_while_disabled_gets_a_fresh_switch() {
    let mut s = Setup::new(1).await;
    s.rule(GAME, "gaming").await;
    s.launch(GAME).await;
    s.gui.reset_all().await.unwrap();
    s.gui.set_switching(false).await.unwrap();
    s.exit(GAME).await;
    s.launch(GAME).await;
    assert_eq!(s.power(0), STOCK);
    s.gui.set_switching(true).await.unwrap();
    assert_eq!(s.power(0), GAMING);
}

#[tokio::test]
async fn a_reconnect_checks_from_scratch_even_after_a_change_by_hand() {
    let mut s = Setup::new(1).await;
    s.rule(GAME, "gaming").await;
    s.launch(GAME).await;
    s.gui.reset_all().await.unwrap();
    s.gui.check_apps().await;
    assert_eq!(s.power(0), STOCK, "on the same connection, the change by hand stands");

    // Across a reconnect, nothing seen counts as a change by hand: the game still runs, so its
    // profile is applied again.
    s.link.take_down(Unreachable::Stopped);
    s.link.bring_up();
    s.gui.check_apps().await;
    assert_eq!(s.power(0), GAMING);
    assert_eq!(s.line().as_deref(), Some("stock → Cyberpunk2077.exe: gaming"));
}

#[tokio::test]
async fn an_apply_by_hand_the_service_refuses_leaves_the_switch_in_place() {
    let mut s = Setup::new(1).await;
    s.gui.apply_profile("quiet.toml").await.unwrap();
    s.rule(GAME, "gaming").await;
    s.launch(GAME).await;

    s.block_writes();
    let _ = s.gui.apply_profile("bench.toml").await;
    assert_eq!(
        s.line().as_deref(),
        Some("quiet → Cyberpunk2077.exe: gaming"),
        "a refused apply changed nothing, so the switch stands"
    );
}

#[tokio::test]
async fn a_rule_that_cant_take_over_says_why_beside_the_switch_still_in_effect() {
    let mut s = Setup::new(1).await;
    s.gui.apply_profile("quiet.toml").await.unwrap();
    s.rule(GAME, "gaming").await;
    s.rule(BENCHMARK, "bench").await;
    s.launch(GAME).await;
    s.launch(BENCHMARK).await;
    assert_eq!(s.power(0), BENCH);

    std::fs::remove_file(s.folder().join("gaming.toml")).unwrap();
    s.exit(BENCHMARK).await;
    assert_eq!(s.power(0), BENCH, "the GPUs stay as they are");
    assert_eq!(
        s.line().as_deref(),
        Some(
            "Cyberpunk2077.exe wasn't switched to \"gaming\": there's no profile named \"gaming\" in your profile folder (still in effect: quiet → bench.exe: bench)"
        )
    );
}

#[tokio::test]
async fn another_matched_application_starting_after_a_change_by_hand_switches_again() {
    let mut s = Setup::new(1).await;
    s.rule(GAME, "gaming").await;
    s.rule(BENCHMARK, "bench").await;
    s.launch(GAME).await;
    s.gui.apply_profile("quiet.toml").await.unwrap();
    s.gui.check_apps().await;
    assert_eq!(s.power(0), QUIET, "the choice by hand stands while the game runs");

    s.launch(BENCHMARK).await;
    assert_eq!(s.power(0), BENCH);
    assert_eq!(s.line().as_deref(), Some("quiet → bench.exe: bench"));
}

#[tokio::test]
async fn a_change_another_client_makes_ends_the_switch_too() {
    let mut s = Setup::new(1).await;
    s.gui.apply_profile("quiet.toml").await.unwrap();
    s.rule(GAME, "gaming").await;
    s.launch(GAME).await;

    s.applied_elsewhere("bench");
    s.gui.check_apps().await;
    assert_eq!(s.power(0), BENCH);
    assert_eq!(
        s.line().as_deref(),
        Some(
            "Automatic switching stepped aside: the profile was changed by hand, so it stays when Cyberpunk2077.exe exits."
        )
    );
    s.exit(GAME).await;
    assert_eq!(s.power(0), BENCH);
}

/// A service that applied `gaming` and then "crashed" inside the stability window: its crash guard
/// tripped at this start.
fn after_gaming_crashed(dir: &Path) -> Running {
    let first = Running::new(dir, 1);
    let reply = first.service.lock().unwrap().handle(Request::ApplyProfile {
        profile: parsed(&power_profile("gaming", 105)),
        allow_unverified: false,
    });
    assert!(matches!(reply, Response::Applied { .. }), "{reply:?}");
    drop(first);
    Running::new(dir, 1)
}

#[tokio::test]
async fn clearing_the_guard_does_not_resume_rejected_rules_and_only_live_apps_resume() {
    let mut s = Setup::new(1).await;
    s.rule(GAME, "gaming").await;
    s.rule(BENCHMARK, "bench").await;
    s.launch(GAME).await;
    assert_eq!(s.take_writes().len(), 1);
    // Restart without disarming the guard. This service also rejects its config.
    s.block_writes();
    assert!(s.gui.poll().await.guard.is_some());
    assert!(!s.apps().rules[0].active);
    s.gui.clear_guard().await.unwrap();
    s.exit(GAME).await;
    s.launch(BENCHMARK).await;
    assert!(s.line().unwrap().contains("settings are invalid"));
    assert!(s.take_writes().is_empty());
    assert_eq!(s.apps().rules.len(), 2);
    s.restart(Some("quiet"));
    s.gui.check_apps().await;
    assert_eq!(s.power(0), BENCH);
    assert!(
        matches!(&s.take_writes()[..], [Request::ApplyProfile { profile, .. }] if profile.name == "bench")
    );
    s.exit(BENCHMARK).await;
    assert_eq!(s.power(0), QUIET);
}

#[tokio::test]
async fn switching_pauses_while_the_crash_guard_is_tripped_and_resumes_once_it_is_cleared() {
    let mut s = Setup::with(after_gaming_crashed).await;
    s.rule(GAME, "gaming").await;
    s.launch(GAME).await;
    assert_eq!(s.power(0), STOCK);
    assert_eq!(
        s.line().as_deref(),
        Some(
            "Automatic switching is paused: the crash guard tripped on \"gaming\". Clear it to switch again."
        )
    );
    let view = s.gui.poll().await;
    assert!(view.status_line.starts_with("The crash guard tripped"), "the guard comes first");
    assert!(
        view.status_line.ends_with(" Automatic switching is paused until it is cleared."),
        "{}",
        view.status_line
    );

    s.gui.clear_guard().await.unwrap();
    s.gui.check_apps().await;
    assert_eq!(s.power(0), GAMING);
}

#[tokio::test]
async fn an_automatic_switch_never_lets_an_unverified_write_through_and_says_it_was_partial() {
    let mut s =
        Setup::with(|dir| Running::with_policy(dir, 1, SafetyPolicy::default(), CompatMatrix::default()))
            .await;
    s.rule(GAME, "gaming").await;
    s.launch(GAME).await;
    assert_eq!(s.power(0), STOCK, "the driver isn't in the compatibility matrix");
    assert_eq!(s.line().as_deref(), Some("stock → Cyberpunk2077.exe: gaming (partly applied)"));
    let tuning = s.gui.tuning();
    assert_eq!(tuning.question, None, "no apply-anyway question");
    assert_eq!(tuning.result, None, "nothing offers to apply it anyway");
}

#[tokio::test]
async fn a_rule_whose_profile_is_gone_switches_nothing_and_says_why() {
    let mut s = Setup::new(1).await;
    s.rule(GAME, "gaming").await;
    s.remove("gaming");
    s.launch(GAME).await;
    assert_eq!(s.power(0), STOCK);
    assert_eq!(
        s.line().as_deref(),
        Some(
            "Cyberpunk2077.exe wasn't switched to \"gaming\": there's no profile named \"gaming\" in your profile folder"
        )
    );
    assert!(s.apps().rules[0].missing);
}

#[tokio::test]
async fn a_rules_file_that_doesnt_read_turns_switching_off_and_is_never_saved_over() {
    let mut s = Setup::new(1).await;
    let broken =
        "schema = 1\n[[rule]]\napp = \"Cyberpunk2077.exe\"\nprofile = \"gaming\"\ncolour = \"red\"\n";
    std::fs::write(s.rules_path(), broken).unwrap();
    s.launch(GAME).await;
    assert_eq!(s.power(0), STOCK);
    let apps = s.apps();
    assert!(!apps.switching);
    assert!(apps.problem.as_deref().unwrap().starts_with("app-rules.toml can't be read: "), "{apps:?}");
    assert!(
        apps.line
            .as_deref()
            .unwrap()
            .starts_with("Automatic switching is off: app-rules.toml can't be read: ")
    );

    let why = s.gui.add_app_rule(BENCHMARK, "bench").await.unwrap_err();
    assert!(
        why.ends_with("Fix or delete it first: the GUI doesn't save over a file it can't read."),
        "{why}"
    );
    assert!(s.gui.set_switching(false).await.is_err());
    assert_eq!(std::fs::read_to_string(s.rules_path()).unwrap(), broken);
}

#[tokio::test]
async fn a_guard_between_gpu_resets_stops_the_rest_of_the_restoration() {
    let mut s = Setup::new(2).await;
    s.rule(GAME, "gaming").await;
    s.launch(GAME).await;
    s.take_writes();
    *s.fault.lock().unwrap() = StatusFault::GuardAfterReset;
    s.exit(GAME).await;
    assert!(matches!(&s.take_writes()[..], [Request::Reset { device: Some(_) }]));
    assert!(s.line().unwrap().contains("crash guard"));
    *s.fault.lock().unwrap() = StatusFault::None;
    s.gui.check_apps().await;
    s.gui.end_switch().await;
    assert!(s.take_writes().is_empty(), "no queued second reset");
}

#[tokio::test]
async fn with_no_profile_before_the_switch_the_gpus_return_to_stock() {
    let mut s = Setup::new(1).await;
    s.rule(GAME, "gaming").await;
    s.launch(GAME).await;
    assert_eq!(s.line().as_deref(), Some("stock → Cyberpunk2077.exe: gaming"));
    s.exit(GAME).await;
    assert_eq!(s.power(0), STOCK);
    assert_eq!(s.active(), [None]);
    assert_eq!(s.line(), None);
}

#[tokio::test]
async fn the_gpus_go_back_to_stock_and_say_why_when_the_earlier_profile_is_gone() {
    let mut s = Setup::new(1).await;
    s.gui.apply_profile("quiet.toml").await.unwrap();
    s.rule(GAME, "gaming").await;
    s.launch(GAME).await;
    s.remove("quiet");
    s.exit(GAME).await;
    assert_eq!(s.power(0), STOCK);
    assert_eq!(
        s.line().as_deref(),
        Some(
            "Back to stock after Cyberpunk2077.exe: \"quiet\", the profile in effect before, isn't in your profile folder any more."
        )
    );
}

#[tokio::test]
async fn gpus_with_different_profiles_before_the_switch_go_back_to_stock() {
    let mut s = Setup::new(2).await;
    s.save("quiet0", "schema = 1\nname = \"quiet0\"\n\n[target]\nid = \"sim:0\"\n\n[power]\npercent = 80\n");
    s.save("bench1", "schema = 1\nname = \"bench1\"\n\n[target]\nid = \"sim:1\"\n\n[power]\npercent = 90\n");
    s.applied_elsewhere("quiet0");
    s.applied_elsewhere("bench1");
    s.rule(GAME, "gaming").await;
    s.launch(GAME).await;
    assert_eq!((s.power(0), s.power(1)), (GAMING, GAMING));
    assert_eq!(s.line().as_deref(), Some("mixed profiles → Cyberpunk2077.exe: gaming"));

    s.exit(GAME).await;
    assert_eq!((s.power(0), s.power(1)), (STOCK, STOCK));
    assert_eq!(
        s.line().as_deref(),
        Some(
            "Back to stock after Cyberpunk2077.exe: the GPUs had different profiles before it, so there's no one profile to go back to."
        )
    );
}

#[tokio::test]
async fn the_startup_profile_comes_back_from_the_services_own_copy() {
    let mut s = Setup::new(1).await;
    s.restart(Some("quiet"));
    s.platform.set_startup_copy(Some(&power_profile("quiet", 80)));
    // Only the service's copy has it now.
    s.remove("quiet");
    s.gui.poll().await;
    assert_eq!(s.power(0), QUIET);

    s.rule(GAME, "gaming").await;
    s.launch(GAME).await;
    assert_eq!(s.power(0), GAMING);
    s.exit(GAME).await;
    assert_eq!(s.power(0), QUIET);
    assert_eq!(s.active(), [Some("quiet".to_string())]);
    assert_eq!(s.line(), None);
}

#[tokio::test]
async fn after_the_service_restarts_the_running_applications_profile_is_applied_again() {
    let mut s = Setup::new(1).await;
    s.gui.apply_profile("quiet.toml").await.unwrap();
    s.rule(GAME, "gaming").await;
    s.launch(GAME).await;

    // The restarted service applies its startup profile.
    s.restart(Some("bench"));
    assert_eq!(s.power(0), BENCH);
    s.gui.check_apps().await;
    assert_eq!(s.power(0), GAMING, "a restart isn't a change by hand");
    assert_eq!(s.line().as_deref(), Some("bench → Cyberpunk2077.exe: gaming"));

    s.exit(GAME).await;
    assert_eq!(s.power(0), BENCH);
}

#[tokio::test]
async fn nothing_switches_while_the_service_cant_be_reached_and_it_catches_up_on_reconnect() {
    let mut s = Setup::new(1).await;
    s.rule(GAME, "gaming").await;
    s.link.take_down(Unreachable::Stopped);
    s.launch(GAME).await;
    assert_eq!(s.power(0), STOCK);
    assert!(s.line().unwrap().starts_with("Automatic switching is waiting: "), "{:?}", s.line());

    s.link.bring_up();
    s.gui.check_apps().await;
    assert_eq!(s.power(0), GAMING);
    // The matching profile is already active. The old restoration no longer belongs to us.
    assert_eq!(s.take_writes().len(), 1);
    s.link.take_down(Unreachable::Stopped);
    s.link.bring_up();
    s.gui.check_apps().await;
    assert!(!s.apps().rules[0].active);
    s.exit(GAME).await;
    assert!(s.take_writes().is_empty());
    assert_eq!(s.power(0), GAMING);
}

#[tokio::test]
async fn an_application_already_running_is_switched_for_as_soon_as_its_rule_is_added_or_the_gui_looks() {
    let mut s = Setup::new(1).await;
    s.platform.launch(GAME);
    s.rule(GAME, "gaming").await;
    assert_eq!(s.power(0), GAMING, "switched as the rule was added");

    // A GUI started after the game, with the rule already saved.
    s.platform.launch(BENCHMARK);
    std::fs::write(s.rules_path(), "schema = 1\n\n[[rule]]\napp = \"bench.exe\"\nprofile = \"bench\"\n")
        .unwrap();
    let (mut fresh, _link) = gui_with_platform(&s.running, &s.folder(), Arc::clone(&s.platform));
    fresh.check_apps().await;
    assert_eq!(s.power(0), BENCH);
}

#[tokio::test]
async fn turning_switching_off_returns_to_the_earlier_profile_and_on_switches_again_and_it_is_remembered() {
    let mut s = Setup::new(1).await;
    s.gui.apply_profile("quiet.toml").await.unwrap();
    s.rule(GAME, "gaming").await;
    s.launch(GAME).await;

    s.gui.set_switching(false).await.unwrap();
    assert_eq!(s.power(0), QUIET);
    assert!(!s.apps().switching);
    assert!(std::fs::read_to_string(s.rules_path()).unwrap().contains("switching = false"));
    s.gui.check_apps().await;
    assert_eq!(s.power(0), QUIET, "off stays off");

    s.gui.set_switching(true).await.unwrap();
    assert_eq!(s.power(0), GAMING);
}

#[tokio::test]
async fn invalid_policy_prevents_automatic_reset_and_restoration_even_at_shutdown() {
    for earlier in [false, true] {
        for action in ["exit", "disable", "quit"] {
            let mut s = Setup::new(1).await;
            if earlier {
                s.gui.apply_profile("quiet.toml").await.unwrap();
            }
            s.rule(GAME, "gaming").await;
            s.launch(GAME).await;
            assert_eq!(s.power(0), GAMING);
            s.take_writes();
            *s.fault.lock().unwrap() = StatusFault::InvalidPolicy;
            match action {
                "exit" => s.exit(GAME).await,
                "disable" => s.gui.set_switching(false).await.unwrap(),
                "quit" => s.gui.end_switch().await,
                _ => panic!("unknown action {action}"),
            }
            assert!(s.take_writes().is_empty(), "{action}, earlier={earlier}");
            assert!(!s.apps().rules[0].active);
            assert!(s.line().unwrap().contains("invalid write policy"));
            *s.fault.lock().unwrap() = StatusFault::None;
            s.gui.check_apps().await;
            s.gui.end_switch().await;
            assert!(s.take_writes().is_empty(), "stale restoration after {action}");
        }
    }
}

#[tokio::test]
async fn quitting_during_a_switch_switches_back_first() {
    let mut s = Setup::new(1).await;
    s.gui.apply_profile("quiet.toml").await.unwrap();
    s.rule(GAME, "gaming").await;
    s.launch(GAME).await;
    s.gui.end_switch().await;
    assert_eq!(s.power(0), QUIET);
    assert_eq!(s.line(), None);
    // A check that runs between switching back and the exit, with the game still running.
    s.gui.check_apps().await;
    assert_eq!(s.power(0), QUIET, "nothing switches again on the way out");
}

#[tokio::test]
async fn disabling_offline_discards_the_restoration_instead_of_replaying_it_on_reconnect() {
    let mut s = Setup::new(1).await;
    s.gui.apply_profile("quiet.toml").await.unwrap();
    s.rule(GAME, "gaming").await;
    s.launch(GAME).await;

    s.link.take_down(Unreachable::Stopped);
    s.gui.set_switching(false).await.unwrap();
    assert_eq!(s.power(0), GAMING, "nothing reached the service");
    assert!(s.line().unwrap().starts_with("Automatic switching is waiting: "), "{:?}", s.line());

    s.link.bring_up();
    s.gui.check_apps().await;
    assert_eq!(s.power(0), GAMING, "no queued restoration");
    assert!(!s.apps().rules[0].active);
    assert!(!s.apps().switching);
}

#[tokio::test]
async fn a_rules_file_that_breaks_during_a_switch_switches_back() {
    let mut s = Setup::new(1).await;
    s.gui.apply_profile("quiet.toml").await.unwrap();
    s.rule(GAME, "gaming").await;
    s.launch(GAME).await;
    assert_eq!(s.power(0), GAMING);

    let broken = std::fs::read_to_string(s.rules_path()).unwrap() + "colour = \"red\"\n";
    std::fs::write(s.rules_path(), &broken).unwrap();
    s.gui.check_apps().await;
    assert_eq!(s.power(0), QUIET);
    assert!(
        s.line().unwrap().starts_with("Automatic switching is off: app-rules.toml can't be read: "),
        "{:?}",
        s.line()
    );
    assert_eq!(std::fs::read_to_string(s.rules_path()).unwrap(), broken);
}

#[tokio::test]
async fn removing_a_rule_ends_its_switch_and_changing_its_profile_switches_at_once() {
    let mut s = Setup::new(1).await;
    s.rule(GAME, "gaming").await;
    s.launch(GAME).await;
    s.gui.set_app_rule_profile(GAME, "bench").await.unwrap();
    assert_eq!(s.power(0), BENCH);
    assert_eq!(s.apps().rules[0].profile, "bench");
    s.gui.remove_app_rule("cyberpunk2077.exe").await.unwrap();
    assert_eq!(s.power(0), STOCK);
    assert!(s.apps().rules.is_empty());
}

#[tokio::test]
async fn adding_a_rule_needs_a_saved_profile_and_keeps_only_the_executables_name() {
    let mut s = Setup::new(1).await;
    let why = s.gui.add_app_rule(GAME, "nope").await.unwrap_err();
    assert_eq!(why, "there's no profile named \"nope\" in your profile folder.");
    s.gui.add_app_rule(r"D:\Games\Cyberpunk 2077\bin\x64\Cyberpunk2077.exe", "gaming").await.unwrap();
    assert_eq!(s.apps().rules[0].app, GAME);
    let why = s.gui.add_app_rule("CYBERPUNK2077.exe", "bench").await.unwrap_err();
    assert_eq!(why, "Cyberpunk2077.exe already has a rule: change its profile instead.");
}

#[tokio::test]
async fn add_offers_the_running_executables_without_the_ones_that_have_a_rule() {
    let mut s = Setup::new(1).await;
    s.platform.launch(GAME);
    s.platform.launch(BENCHMARK);
    s.platform.launch("Bench.exe");
    s.rule(GAME, "gaming").await;
    assert_eq!(s.gui.running_apps().unwrap(), ["bench.exe", "explorer.exe"]);
}

#[tokio::test]
async fn renaming_a_profile_carries_its_rules_and_deleting_it_names_them_and_removes_them() {
    let mut s = Setup::new(1).await;
    s.rule(GAME, "gaming").await;
    s.rule(BENCHMARK, "gaming").await;
    s.rule("other.exe", "quiet").await;

    s.gui.rename_profile("gaming.toml", "fast").unwrap();
    // The file was written by hand, not by the GUI, so renaming it asks first.
    assert_eq!(s.gui.tuning().question.unwrap().title, "Rename gaming.toml?");
    s.gui.answer(Answer::Confirm).await.unwrap();
    let profiles: Vec<_> = s.apps().rules.into_iter().map(|r| (r.app, r.profile, r.missing)).collect();
    assert_eq!(
        profiles,
        [
            (GAME.to_string(), "fast".to_string(), false),
            (BENCHMARK.to_string(), "fast".to_string(), false),
            ("other.exe".to_string(), "quiet".to_string(), false),
        ]
    );

    s.gui.delete_profile("fast.toml").unwrap();
    let question = s.gui.tuning().question.unwrap();
    assert!(
        question.text.ends_with(
            " The app rules for Cyberpunk2077.exe and bench.exe apply it, so they're removed with it."
        ),
        "{}",
        question.text
    );
    s.gui.answer(Answer::Confirm).await.unwrap();
    let left: Vec<_> = s.apps().rules.into_iter().map(|r| r.app).collect();
    assert_eq!(left, ["other.exe"]);
}

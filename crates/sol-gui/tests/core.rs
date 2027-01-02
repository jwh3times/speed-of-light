//! The GUI core against the real `Service` on simulated GPUs, over in-memory duplex streams served
//! by `sol-ipc`'s `serve_connection`: the pipe's framing, with no pipe. No hardware.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use sol_core::backend::GpuDevice;
use sol_core::compat::CompatMatrix;
use sol_core::device::Telemetry;
use sol_core::profile::Profile;
use sol_core::sim::{SimConfig, SimulatedGpu};
use sol_core::units::Celsius;
use sol_gui::{GuiCore, ServiceView, StartupProfileView, StartupState, Unreachable, View};
use sol_ipc::framing::Handler;
use sol_ipc::{
    BackendState, BackendStatus, DeviceStatus, FanModeView, PROTOCOL_VERSION, PolicyCaps, RejectCause,
    Request, Response, StartupProfileStatus,
};
use sol_service::backends::Opened;
use sol_service::{Service, StartupProfile};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

mod common;
use common::*;

/// These tests never save a profile, so the folder is never made.
fn gui(running: &Running) -> (GuiCore<Duplex>, Duplex) {
    gui_with_profiles(running, &no_profiles())
}

fn no_profiles() -> PathBuf {
    std::env::temp_dir().join("sol-gui-tests-save-no-profiles")
}

fn no_platform() -> Arc<FakePlatform> {
    Arc::new(FakePlatform::default())
}

fn reading<'a>(view: &'a View, device: usize, label: &str) -> &'a str {
    let d = &view.devices[device];
    match d.readings.iter().find(|r| r.label == label) {
        Some(r) => &r.value,
        None => panic!("{} has no {label:?} reading: {:?}", d.name, d.readings),
    }
}

#[tokio::test]
async fn a_poll_shows_every_gpu_the_service_manages() {
    let dir = tempfile::tempdir().unwrap();
    let running = Running::new(dir.path(), 2);
    running.run(1);
    let (mut gui, _) = gui(&running);

    let view = gui.poll().await;

    assert!(view.controls_enabled, "{view:?}");
    let ids: Vec<_> = view.devices.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(ids, ["sim:0", "sim:1"]);
    let temp = reading(&view, 0, "Temperature");
    assert!(temp.ends_with("°C"), "{temp}");
    assert_eq!(view.devices[0].fan_mode, "firmware control");
    assert_eq!(view.devices[0].active_profile, "none");
}

#[tokio::test]
async fn a_sensor_the_driver_doesnt_expose_is_na_never_zero() {
    let dir = tempfile::tempdir().unwrap();
    let running = Running::new(dir.path(), 1);
    running.gpus[0].with_faults(|f| f.temp_sensor_fails = true);
    running.run(1);
    let (mut gui, _) = gui(&running);

    let view = gui.poll().await;

    assert_eq!(reading(&view, 0, "Temperature"), "n/a");
    assert!(view.tooltip.contains("Simulated GPU: n/a"), "{}", view.tooltip);
    // The sensors it does expose still read.
    assert!(reading(&view, 0, "Core clock").ends_with("MHz"));
}

fn startup(view: &View) -> &StartupProfileView {
    view.startup_profile.as_ref().expect("the service answered, so its startup profile is known")
}

fn with_startup_profile(dir: &Path, startup: StartupProfile) -> Running {
    let gpu = sim("sim:0");
    let mut opts = options(dir);
    opts.startup_profile = Some(startup);
    let service = Service::with_devices(vec![Box::new(gpu.clone())], opts, CompatMatrix::default());
    Running::with(service, vec![gpu])
}

#[tokio::test]
async fn the_service_notices_are_shown_for_each_gpu() {
    let dir = tempfile::tempdir().unwrap();
    let why = "non-administrators can change it (BUILTIN\\Users)";
    let running = with_startup_profile(
        dir.path(),
        StartupProfile::Rejected { cause: RejectCause::Untrusted, reason: why.into() },
    );
    let (mut gui, _) = gui(&running);

    let view = gui.poll().await;

    let notices = &view.devices[0].notices;
    assert!(
        notices.iter().any(|n| n.starts_with("startup profile not applied") && n.contains(why)),
        "{notices:?}"
    );
    assert_eq!(startup(&view).name, None);
    assert_eq!(startup(&view).state, StartupState::Rejected);
    assert_eq!(startup(&view).summary, format!("Not used at this start: {why}"));
}

#[tokio::test]
async fn the_startup_profile_shows_its_name_and_what_the_service_did_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let quiet = Profile::from_toml("schema = 1\nname = \"quiet\"\n[power]\npercent = 90\n").unwrap();
    let running = with_startup_profile(dir.path(), StartupProfile::Trusted(quiet));
    let (mut gui, _) = gui(&running);

    let view = gui.poll().await;

    assert_eq!(startup(&view).name.as_deref(), Some("quiet"));
    assert_eq!(startup(&view).state, StartupState::Applied);
    assert_eq!(startup(&view).summary, "Applied at this start.");
    assert_eq!(view.devices[0].active_profile, "quiet");
}

#[tokio::test]
async fn with_no_startup_profile_the_gpus_start_at_stock() {
    let dir = tempfile::tempdir().unwrap();
    let running = Running::new(dir.path(), 1);
    let (mut gui, _) = gui(&running);

    let s = gui.poll().await.startup_profile.expect("the service answered");

    assert_eq!(
        (s.name, s.state, s.summary.as_str()),
        (None, StartupState::None, "None set: the GPUs start at stock.")
    );
}

/// A service whose crash guard tripped: its startup profile `oc` was applied at the last start,
/// then the PC "crashed" inside the stability window (the service was dropped, never stopped).
fn after_a_crash(dir: &Path) -> Running {
    let oc = Profile::from_toml("schema = 1\nname = \"oc\"\n[clocks]\ncore_offset_mhz = 150\n").unwrap();
    drop(with_startup_profile(dir, StartupProfile::Trusted(oc.clone())));
    with_startup_profile(dir, StartupProfile::Trusted(oc))
}

#[tokio::test]
async fn a_tripped_crash_guard_is_a_banner_naming_the_profile() {
    let dir = tempfile::tempdir().unwrap();
    let running = after_a_crash(dir.path());
    let (mut gui, _) = gui(&running);

    let view = gui.poll().await;

    let guard = view.guard.as_ref().expect("the crash guard tripped");
    assert_eq!(guard.profile, "oc");
    assert_eq!(
        guard.message,
        "The crash guard tripped: profile \"oc\" didn't survive its stability window, so it wasn't applied again."
    );
    // The line a screen reader hears when it changes.
    assert_eq!(view.status_line, guard.message);
    assert_eq!((startup(&view).name.as_deref(), startup(&view).state), (Some("oc"), StartupState::Skipped));
    assert!(view.tooltip.contains("crash guard tripped"), "{}", view.tooltip);
}

#[tokio::test]
async fn clear_resets_the_crash_guard() {
    let dir = tempfile::tempdir().unwrap();
    let running = after_a_crash(dir.path());
    let (mut gui, _) = gui(&running);
    assert!(gui.poll().await.guard.is_some());

    let cleared = gui.clear_guard().await;

    assert!(cleared.is_ok(), "{cleared:?}");
    assert!(running.service.lock().unwrap().tripped().is_none());
    let view = gui.poll().await;
    assert_eq!(view.guard, None);
    // The status describes this start: the skipped profile applies at the next one.
    assert_eq!(startup(&view).state, StartupState::Skipped);
}

fn unreachable(view: &View) -> (&str, &str) {
    match &view.service {
        ServiceView::Unreachable { title, fix, .. } => (title, fix),
        other => panic!("expected the service to be unreachable, got {other:?}"),
    }
}

/// With the service unreachable, the GUI shows why and its fix, shows no GPU, and disables every
/// control.
fn assert_unreachable(view: &View, title: &str, fix: &str) {
    assert_eq!(unreachable(view), (title, fix));
    assert!(!view.controls_enabled);
    assert!(view.devices.is_empty(), "{:?}", view.devices);
    assert_eq!(view.guard, None);
    assert_eq!(view.tooltip, format!("Speed of Light\n{title}"));
    assert_eq!(view.status_line, title);
}

#[tokio::test]
async fn a_service_that_isnt_installed_says_so_with_its_fix() {
    let dir = tempfile::tempdir().unwrap();
    let running = Running::new(dir.path(), 1);
    let (mut gui, link) = gui(&running);
    link.take_down(Unreachable::NotInstalled);

    assert_unreachable(
        &gui.poll().await,
        "The Speed of Light service isn't installed.",
        "Install it: in the folder you unzipped, run `.\\sol-service.exe install` from a terminal opened with \"Run as administrator\".",
    );
}

#[tokio::test]
async fn a_stopped_service_says_so_with_its_fix() {
    let dir = tempfile::tempdir().unwrap();
    let running = Running::new(dir.path(), 1);
    let (mut gui, link) = gui(&running);
    link.take_down(Unreachable::Stopped);

    assert_unreachable(
        &gui.poll().await,
        "The Speed of Light service is installed but stopped.",
        "Start it: run `sc start SpeedOfLight` from a terminal opened with \"Run as administrator\", or start \"Speed of Light\" in the Services app.",
    );
}

#[tokio::test]
async fn a_development_pipe_nothing_serves_names_the_console_session_to_start() {
    let dir = tempfile::tempdir().unwrap();
    let running = Running::new(dir.path(), 1);
    let (mut gui, link) = gui(&running);
    link.take_down(Unreachable::NoConsoleSession { pipe: r"\\.\pipe\sol-dev".into() });

    assert_unreachable(
        &gui.poll().await,
        r"Nothing is serving \\.\pipe\sol-dev.",
        r"Start a console session on it: `sol-service run --pipe \\.\pipe\sol-dev`, with `--simulate 2` for simulated GPUs.",
    );
}

#[tokio::test]
async fn an_impostor_on_the_pipe_is_named_with_no_install_offered_and_the_gui_connects_once_it_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let running = Running::new(dir.path(), 1);
    running.run(1);
    let (mut gui, link) = gui(&running);
    // As the pipe connector reports a refused server.
    link.take_down(Unreachable::from(sol_ipc::identity::Impostor {
        pipe: sol_ipc::PIPE_NAME.into(),
        kind: sol_ipc::identity::PipeKind::Default,
        pid: Some(4321),
        account: r"DESKTOP\sam".into(),
    }));

    let view = gui.poll().await;
    assert_unreachable(
        &view,
        "Something else is answering as the Speed of Light service.",
        r#"Process 4321, running as DESKTOP\sam, holds the service's pipe, so the service can't start while it runs. End it in Task Manager (Details tab, PID 4321), then start "Speed of Light" in the Services app."#,
    );
    // Installing isn't the fix.
    assert!(matches!(view.service, ServiceView::Unreachable { install: false, .. }), "{:?}", view.service);

    link.bring_up();
    let view = gui.poll().await;
    assert!(matches!(view.service, ServiceView::Connected { .. }), "{:?}", view.service);
    assert_eq!(view.devices.len(), 1);
}

#[test]
fn an_impostor_on_a_console_sessions_pipe_whose_process_windows_didnt_name_is_found_by_its_account() {
    let why = Unreachable::from(sol_ipc::identity::Impostor {
        pipe: r"\\.\pipe\sol-dev".into(),
        kind: sol_ipc::identity::PipeKind::Custom,
        pid: None,
        account: "S-1-5-21-1-2-3-1002".into(),
    });
    assert_eq!(serde_json::to_value(why.clone()).unwrap()["kind"], "impostor");
    // A console session's pipe: the installed service and the Services app are beside the point.
    assert_eq!(
        why.fix(),
        r"A process running as S-1-5-21-1-2-3-1002 holds \\.\pipe\sol-dev. End it in Task Manager (Details tab, User name column), then start your console session again: `sol-service run --pipe \\.\pipe\sol-dev`."
    );
}

#[tokio::test]
async fn a_service_that_stops_mid_session_is_shown_stopped_then_reconnects_when_back() {
    let dir = tempfile::tempdir().unwrap();
    let running = Running::new(dir.path(), 1);
    running.run(1);
    let (mut gui, link) = gui(&running);
    assert_eq!(gui.poll().await.devices.len(), 1);

    link.take_down(Unreachable::Stopped);
    let view = gui.poll().await;
    assert_eq!(unreachable(&view).0, "The Speed of Light service is installed but stopped.");
    assert!(!view.controls_enabled && view.devices.is_empty());

    link.bring_up();
    let view = gui.poll().await;
    assert!(view.controls_enabled);
    assert_eq!(view.devices.len(), 1);
    assert!(matches!(view.service, ServiceView::Connected { .. }), "{:?}", view.service);
}

#[tokio::test]
async fn clear_does_nothing_while_the_service_is_unreachable() {
    let dir = tempfile::tempdir().unwrap();
    let running = after_a_crash(dir.path());
    let (mut gui, link) = gui(&running);
    link.take_down(Unreachable::Stopped);

    assert_eq!(gui.clear_guard().await, Err("The Speed of Light service is installed but stopped.".into()));
    assert!(running.service.lock().unwrap().tripped().is_some());
}

/// Answers the handshake the way a service that speaks protocol `speaks` does, and counts every
/// other request.
fn service_speaking(speaks: u32, others: Arc<AtomicUsize>) -> Handler {
    Arc::new(move |req| match req {
        Request::Hello { protocol } if protocol == speaks => {
            Response::Hello { protocol: speaks, service_version: "0.3.0".into() }
        }
        Request::Hello { protocol } => {
            Response::Error { message: format!("protocol {protocol} not supported; service speaks {speaks}") }
        }
        _ => {
            others.fetch_add(1, Ordering::SeqCst);
            Response::Error { message: "not this test's request".into() }
        }
    })
}

#[tokio::test]
async fn a_service_speaking_another_protocol_version_names_the_fix_and_gets_no_requests() {
    let others = Arc::new(AtomicUsize::new(0));
    let mut gui = GuiCore::new(
        Duplex::to(service_speaking(PROTOCOL_VERSION - 1, Arc::clone(&others))),
        no_profiles(),
        no_platform(),
    );

    let view = gui.poll().await;

    // The service's own words, as it sent them: the GUI doesn't read meaning out of prose.
    let refusal =
        format!("protocol {PROTOCOL_VERSION} not supported; service speaks {}", PROTOCOL_VERSION - 1);
    assert_unreachable(
        &view,
        "The service and this GUI come from different releases.",
        &format!(
            "Install the service from the same release as this GUI: in this release's folder, run `.\\sol-service.exe install` from a terminal opened with \"Run as administrator\". (The service said: {refusal}.)"
        ),
    );
    assert!(gui.clear_guard().await.is_err());
    assert_eq!(others.load(Ordering::SeqCst), 0, "nothing but the handshake reached the service");
}

#[tokio::test]
async fn a_service_that_answers_the_handshake_with_another_version_is_a_mismatch_too() {
    let others = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&others);
    let older = PROTOCOL_VERSION - 1;
    // A service that answers any Hello, but with its own version.
    let handler: Handler = Arc::new(move |req| match req {
        Request::Hello { .. } => Response::Hello { protocol: older, service_version: "0.3.0".into() },
        _ => {
            counted.fetch_add(1, Ordering::SeqCst);
            Response::Error { message: "not this test's request".into() }
        }
    });
    let mut gui = GuiCore::new(Duplex::to(handler), no_profiles(), no_platform());

    let view = gui.poll().await;

    assert_unreachable(
        &view,
        "The service and this GUI come from different releases.",
        &format!(
            "Install the service from the same release as this GUI: in this release's folder, run `.\\sol-service.exe install` from a terminal opened with \"Run as administrator\". (The service said: it speaks protocol {older}.)"
        ),
    );
    assert_eq!(others.load(Ordering::SeqCst), 0, "nothing but the handshake reached the service");
}

/// A service that answers `Status` with `devices`, as it is: for states the simulator can't reach.
fn service_reporting(devices: Vec<DeviceStatus>) -> Handler {
    Arc::new(move |req| match req {
        Request::Hello { protocol } => Response::Hello { protocol, service_version: "test".into() },
        Request::Status => Response::Status {
            devices: devices.clone(),
            guard: None,
            backends: Vec::new(),
            startup_profile: StartupProfileStatus::None,
            next_startup_profile: None,
            policy: Some(sol_ipc::StatusPolicy {
                policy_caps: Some(PolicyCaps::default()),
                write_policy: Box::new(sol_ipc::WritePolicy {
                    origin: sol_ipc::PolicyOrigin::Defaults,
                    overrides: vec![],
                    unverified: sol_ipc::UnverifiedRule::RequiresOptIn,
                    rejection: None,
                }),
            }),
        },
        other => Response::Error { message: format!("not this test's request: {other:?}") },
    })
}

fn device_status(telemetry: Option<Telemetry>, telemetry_error: Option<&str>) -> DeviceStatus {
    DeviceStatus {
        info: sim("sim:0").info().clone(),
        capabilities: None,
        telemetry,
        telemetry_error: telemetry_error.map(Into::into),
        fan_mode: FanModeView::Firmware,
        active_profile: None,
        notices: Vec::new(),
    }
}

#[tokio::test]
async fn reconnect_requires_a_fresh_policy_before_tuning() {
    let dir = tempfile::tempdir().unwrap();
    let running = Running::new(dir.path(), 1);
    running.run(1);
    let service = running.handler();
    let writes = Arc::new(AtomicUsize::new(0));
    let sent = writes.clone();
    let link = Duplex::to(Arc::new(move |req| {
        if matches!(req, Request::ApplyProfile { .. }) {
            sent.fetch_add(1, Ordering::SeqCst);
        }
        service(req)
    }));
    let mut gui = GuiCore::new(link.clone(), no_profiles(), no_platform());
    gui.poll().await;
    gui.new_draft("quiet").unwrap();
    gui.set_power(Some(90.0)).unwrap();

    link.take_down(Unreachable::Stopped);
    tokio::task::yield_now().await;
    link.bring_up();
    assert!(gui.apply().await.unwrap_err().contains("unknown"));
    assert_eq!(writes.load(Ordering::SeqCst), 0);
    // The failed call refreshed status on the new connection before returning.
    assert!(gui.tuning().can_apply);
    gui.apply().await.unwrap();
    assert_eq!(writes.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn dashboard_shows_the_service_policy_even_without_gpus() {
    use sol_service::config::{ConfigOrigin, PolicyInputs};
    let dir = tempfile::tempdir().unwrap();
    let mut opts = options(dir.path());
    opts.policy_inputs = PolicyInputs { origin: ConfigOrigin::Console, allow_unverified_override: true };
    opts.policy.max_power_percent = Some(95.5);
    opts.policy.max_core_offset_mhz = Some(0);
    let service = Service::with_devices(vec![], opts, CompatMatrix::default());
    let (mut client, _) = gui(&Running::with(service, vec![]));
    let view = client.poll().await;
    assert!(view.devices.is_empty());
    assert_eq!(
        view.policy_summary,
        "write policy: console, overrides: allow_unverified, unverified: allowed by default\npolicy caps: power 95.5%, core offset ±0 MHz, memory offset uncapped"
    );
}

#[tokio::test]
async fn rejection_outlasts_guard_clear_and_disconnect_until_a_healthy_status() {
    use sol_service::config::ConfigOrigin;
    let dir = tempfile::tempdir().unwrap();
    drop(after_a_crash(dir.path()));
    let mut opts = options(dir.path());
    opts.policy_inputs = ConfigOrigin::Rejected(RejectCause::Untrusted).into();
    let mut svc = Service::with_devices(vec![], opts, CompatMatrix::default());
    svc.startup().unwrap();
    let running = Running::with(svc, vec![]);
    let (mut client, link) = gui_with_profiles(&running, &dir.path().join("profiles"));
    client.check_apps().await;
    let both = client.poll().await;
    assert!(both.guard.is_some());
    assert!(both.tooltip.contains("crash guard tripped"));
    assert!(both.tooltip.contains("Service config rejected"));
    let menu = both.tray_warning.unwrap();
    assert!(menu.contains("Service config rejected") && menu.contains("crash guard tripped"));
    assert!(both.status_line.contains("could not be trusted"));
    assert!(both.status_line.contains("crash guard"));
    assert!(!both.status_line.contains("until it is cleared"));
    let pause = client.tuning().manager.apps.line.unwrap();
    assert!(pause.contains("could not be trusted"), "{pause}");
    assert!(!pause.contains("Clear it to switch again"));
    assert!(both.policy_summary.contains("unverified: blocked\npolicy caps: unavailable"));
    client.clear_guard().await.unwrap();
    client.check_apps().await;
    let blocked = client.poll().await;
    assert_eq!(blocked.status_line.matches("could not be trusted").count(), 1);
    assert!(blocked.guard.is_none());
    assert!(!client.tuning().can_apply);
    let warning = blocked.policy_warning.unwrap();
    for words in [
        "could not be trusted",
        "Return fans to firmware",
        "Return to stock",
        "administrator",
        "sol-service install --config <file>",
        "automatic switching",
    ] {
        assert!(warning.contains(words), "{warning}");
    }
    assert!(blocked.tooltip.contains("Service config rejected"));
    assert_eq!(blocked.tray_warning.as_deref(), Some("Service config rejected"));
    link.take_down(Unreachable::Stopped);
    let offline = client.poll().await;
    assert!(!offline.controls_enabled);
    assert!(!offline.status_line.contains("invalid write policy"));
    assert!(offline.tooltip.contains("Service config rejected"));
    assert!(offline.policy_warning.unwrap().contains("Last known"));
    *running.service.lock().unwrap() =
        Service::with_devices(vec![], options(dir.path()), CompatMatrix::default());
    link.bring_up();
    let restored = client.poll().await;
    assert!(restored.policy_warning.is_none());
    assert!(restored.tray_warning.is_none());
    assert!(!restored.tooltip.contains("rejected"));
    assert_eq!(
        restored.policy_summary,
        "write policy: installed, overrides: none, unverified: allowed by default\npolicy caps: none"
    );
}

#[tokio::test]
async fn invalid_status_is_distinct_from_a_rejection_and_cannot_clear_one() {
    let dir = tempfile::tempdir().unwrap();
    let mut opts = options(dir.path());
    opts.policy_inputs = sol_service::config::ConfigOrigin::Rejected(RejectCause::Invalid).into();
    let rejected = Running::with(Service::with_devices(vec![], opts, CompatMatrix::default()), vec![]);
    let service = service_reporting(vec![]);
    let phase = AtomicUsize::new(0);
    let link = Duplex::to(Arc::new(move |req| {
        if matches!(req, Request::Status) {
            match phase.fetch_add(1, Ordering::SeqCst) {
                0 | 2 => {
                    let mut invalid = service(req);
                    if let Response::Status { policy, .. } = &mut invalid {
                        *policy = None;
                    }
                    return invalid;
                }
                1 => return rejected.handler()(req),
                _ => {}
            }
        }
        service(req)
    }));
    let mut client = GuiCore::new(link, no_profiles(), no_platform());
    let invalid = client.poll().await;
    assert!(invalid.policy_warning.unwrap().contains("invalid write policy"));
    assert!(invalid.tooltip.contains("invalid write policy"));
    assert!(!invalid.tooltip.contains("rejected"));
    assert!(client.poll().await.policy_warning.unwrap().contains("settings are invalid"));
    let stale = client.poll().await;
    assert!(stale.status_line.contains("invalid write policy"));
    assert!(stale.tooltip.contains("Service config rejected"));
    assert!(stale.policy_warning.unwrap().contains("Last known"));
    let healthy = client.poll().await;
    assert!(healthy.policy_warning.is_none());
    assert_eq!(
        healthy.policy_summary,
        "write policy: defaults, overrides: none, unverified: requires opt-in\npolicy caps: none"
    );
}

#[tokio::test]
async fn bad_policy_keeps_readings_and_blocks_tuning_even_after_a_healthy_poll() {
    let dir = tempfile::tempdir().unwrap();
    let running = Running::new(dir.path(), 1);
    running.run(1);
    let service = running.handler();
    let writes = Arc::new(AtomicUsize::new(0));
    let sent = writes.clone();
    let polls = AtomicUsize::new(0);
    let link = Duplex::to(Arc::new(move |req| {
        if matches!(req, Request::ApplyProfile { .. }) {
            sent.fetch_add(1, Ordering::SeqCst);
        }
        let mut reply = service(req);
        if let Response::Status { policy, .. } = &mut reply {
            match polls.fetch_add(1, Ordering::SeqCst) {
                0 => {}
                1 => *policy = None,
                _ => {
                    let p = policy.as_mut().unwrap();
                    p.policy_caps = None;
                    p.write_policy.origin = sol_ipc::PolicyOrigin::Rejected;
                    p.write_policy.unverified = sol_ipc::UnverifiedRule::Blocked;
                    p.write_policy.rejection = Some(sol_ipc::ConfigRejection {
                        cause: RejectCause::Unreadable,
                        reason: "the file could not be read".into(),
                    });
                }
            }
        }
        reply
    }));
    let mut gui = GuiCore::new(link, dir.path().join("profiles"), no_platform());
    gui.poll().await;
    assert!(gui.tuning().can_apply);
    gui.new_draft("quiet").unwrap();
    gui.set_power(Some(90.0)).unwrap();
    gui.save().unwrap();
    for expected in ["invalid write policy", "could not be read"] {
        let view = gui.poll().await;
        assert!(matches!(view.service, ServiceView::Connected { .. }));
        assert!(view.status_line.contains(expected), "{}", view.status_line);
        assert!(!view.devices[0].readings.is_empty());
        assert!(gui.tuning().enabled, "the picker and reset stay available");
        assert!(!gui.tuning().can_apply);
        assert!(gui.history().is_some());
        assert!(gui.tuning().draft.unwrap().power.available, "local edits use driver bounds");
        gui.set_power(Some(80.0)).unwrap();
        gui.set_offset(sol_core::device::ClockDomain::Core, Some(30)).unwrap();
        gui.set_fan_mode(sol_gui::FanModeChoice::Fixed).unwrap();
        gui.set_fan_duty(60.0).unwrap();
        gui.save().unwrap();
        assert!(gui.unsaved().is_empty());
        assert!(gui.apply().await.is_err());
        assert!(gui.apply_from_tray("quiet.toml").await);
        assert_eq!(writes.load(Ordering::SeqCst), 0);
    }
    gui.use_at_startup("quiet.toml").unwrap();
    assert!(gui.tuning().question.unwrap().text.contains("cannot apply"));
    assert!(gui.take_elevation().is_none());
    gui.answer(sol_gui::Answer::Confirm).await.unwrap();
    assert!(gui.take_elevation().is_some());
}

#[tokio::test]
async fn a_failed_read_hides_the_last_telemetry_rather_than_show_it_stale() {
    // The service keeps the last good telemetry when a read fails for any reason but a lost GPU.
    let last = Telemetry { gpu_temp: Some(Celsius(64.0)), ..Telemetry::default() };
    let status = device_status(Some(last), Some("the driver timed out"));
    let mut gui = GuiCore::new(Duplex::to(service_reporting(vec![status])), no_profiles(), no_platform());

    let d = gui.poll().await.devices.remove(0);

    assert!(d.readings.is_empty(), "{:?}", d.readings);
    assert_eq!(d.telemetry_note.as_deref(), Some("Can't read its telemetry: the driver timed out"));
    assert_eq!(d.limited_by, "n/a");
}

#[tokio::test]
async fn a_gpu_nothing_limits_says_so() {
    let free = Telemetry { gpu_temp: Some(Celsius(50.0)), limiters: Vec::new(), ..Telemetry::default() };
    let mut gui = GuiCore::new(
        Duplex::to(service_reporting(vec![device_status(Some(free), None)])),
        no_profiles(),
        no_platform(),
    );

    assert_eq!(gui.poll().await.devices[0].limited_by, "nothing");
}

#[tokio::test]
async fn a_startup_profile_not_every_item_of_which_took_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = sim("sim:0");
    let mut opts = options(dir.path());
    // A policy cap below the profile's power limit: that item is refused at the start.
    opts.policy.max_power_percent = Some(90.0);
    opts.startup_profile = Some(StartupProfile::Trusted(
        Profile::from_toml("schema = 1\nname = \"loud\"\n[power]\npercent = 95\n").unwrap(),
    ));
    let running = Running::with(
        Service::with_devices(vec![Box::new(gpu.clone())], opts, CompatMatrix::default()),
        vec![gpu],
    );
    let (mut gui, _) = gui(&running);

    let view = gui.poll().await;

    assert_eq!(startup(&view).state, StartupState::Applied);
    assert_eq!(
        startup(&view).summary,
        "Applied in part at this start: not every item took. The service log has each item's outcome."
    );
}

#[tokio::test]
async fn the_connected_service_reports_its_version() {
    let dir = tempfile::tempdir().unwrap();
    let running = Running::new(dir.path(), 1);
    let (mut gui, _) = gui(&running);

    let view = gui.poll().await;

    assert_eq!(view.service, ServiceView::Connected { service_version: sol_service::VERSION.into() });
    assert_eq!(view.status_line, "Connected to the service.");
}

#[tokio::test]
async fn a_gpu_whose_telemetry_fails_says_why_and_shows_no_reading() {
    let dir = tempfile::tempdir().unwrap();
    let running = Running::new(dir.path(), 2);
    running.run(1);
    running.gpus[1].with_faults(|f| f.device_lost = true);
    running.run(1);
    let (mut gui, _) = gui(&running);

    let view = gui.poll().await;

    let lost = &view.devices[1];
    assert!(lost.readings.is_empty(), "{:?}", lost.readings);
    assert_eq!(lost.limited_by, "n/a");
    let note = lost.telemetry_note.as_deref().unwrap_or_default();
    assert!(note.starts_with("Can't read its telemetry: "), "{note}");
    assert_eq!(view.devices[0].telemetry_note, None);
}

#[tokio::test]
async fn a_gpu_with_no_telemetry_yet_says_so() {
    let dir = tempfile::tempdir().unwrap();
    // No tick yet: the service has read no telemetry.
    let running = Running::new(dir.path(), 1);
    let (mut gui, _) = gui(&running);

    let d = gui.poll().await.devices.remove(0);

    assert!(d.readings.is_empty());
    assert_eq!((d.telemetry_note.as_deref(), d.limited_by.as_str()), (Some("No telemetry yet."), "n/a"));
}

#[tokio::test]
async fn each_backends_state_is_shown() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = sim("sim:0");
    let source = {
        let gpu = gpu.clone();
        move || Opened {
            devices: vec![Box::new(gpu.clone()) as Box<dyn GpuDevice>],
            statuses: vec![
                BackendStatus {
                    backend: "nvidia-nvml".into(),
                    status: BackendState::Ok,
                    detail: "driver 591.44".into(),
                    devices: 1,
                },
                BackendStatus {
                    backend: "amd-adlx".into(),
                    status: BackendState::NotPresent,
                    detail: "no AMD driver".into(),
                    devices: 0,
                },
            ],
        }
    };
    let running =
        Running::with(Service::new(source, options(dir.path()), CompatMatrix::default()), vec![gpu]);
    let (mut gui, _) = gui(&running);

    let backends = gui.poll().await.backends;

    let shown: Vec<_> = backends
        .iter()
        .map(|b| (b.backend.as_str(), b.state.as_str(), b.detail.as_str(), b.devices))
        .collect();
    assert_eq!(
        shown,
        [("nvidia-nvml", "OK", "driver 591.44", 1), ("amd-adlx", "not present", "no AMD driver", 0)]
    );
}

#[tokio::test]
async fn performance_limiters_are_shown_as_reasons() {
    let dir = tempfile::tempdir().unwrap();
    let running = Running::new(dir.path(), 2);
    // Full load wants more than the default 320 W limit, so the second GPU is held at it.
    running.gpus[1].set_load(1.0);
    running.run(1);
    let (mut gui, _) = gui(&running);

    let view = gui.poll().await;

    assert_eq!(view.devices[0].limited_by, "idle");
    assert_eq!(view.devices[1].limited_by, "power limit");
}

#[tokio::test]
async fn the_tray_tooltip_has_each_gpus_temperature_and_fan_mode() {
    let dir = tempfile::tempdir().unwrap();
    let running = Running::new(dir.path(), 2);
    running.run(1);
    let (mut gui, _) = gui(&running);

    let view = gui.poll().await;

    let lines: Vec<_> = view.tooltip.lines().collect();
    assert_eq!(lines.len(), 3, "{}", view.tooltip);
    assert_eq!(lines[0], "Speed of Light");
    assert!(
        lines[1].starts_with("Simulated GPU: ") && lines[1].ends_with("°C, firmware control"),
        "{}",
        lines[1]
    );
    assert!(lines[2].contains("°C, firmware control"), "{}", lines[2]);
}

#[tokio::test]
async fn a_tooltip_too_long_for_windows_is_cut_with_an_ellipsis() {
    let dir = tempfile::tempdir().unwrap();
    // Windows shows at most 127 characters of a tray tooltip; six GPUs need more.
    let running = Running::new(dir.path(), 6);
    running.run(1);
    let (mut gui, _) = gui(&running);

    let tooltip = gui.poll().await.tooltip;

    assert_eq!(tooltip.chars().count(), 127, "{tooltip}");
    assert!(tooltip.ends_with('…'), "{tooltip}");
}

/// The tooltip for one GPU named `name`, before any telemetry: "Speed of Light", then
/// "<name>: n/a, firmware control", which is 38 characters plus the name.
async fn tooltip_for_a_gpu_named(name: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::with_id(SimConfig { name: name.into(), ..SimConfig::default() }, "sim:0");
    let service =
        Service::with_devices(vec![Box::new(gpu.clone())], options(dir.path()), CompatMatrix::default());
    let running = Running::with(service, vec![gpu]);
    let (mut gui, _) = gui(&running);
    gui.poll().await.tooltip
}

#[tokio::test]
async fn a_tooltip_of_exactly_127_characters_is_not_cut() {
    let fits = tooltip_for_a_gpu_named(&"G".repeat(89)).await;
    assert_eq!(fits.chars().count(), 127, "{fits}");
    assert!(fits.ends_with("firmware control"), "{fits}");

    let one_over = tooltip_for_a_gpu_named(&"G".repeat(90)).await;
    assert_eq!(one_over.chars().count(), 127, "{one_over}");
    assert!(one_over.ends_with('…'), "{one_over}");
}

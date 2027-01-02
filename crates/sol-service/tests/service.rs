//! End-to-end control-loop tests against simulated GPUs. No hardware, no pipes.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use sol_core::backend::{Backend, DeviceError, GpuDevice, LossStage};
use sol_core::compat::CompatMatrix;
use sol_core::profile::{FanSetting, Profile};
use sol_core::recording::replay::{Operation, Replay, Script};
use sol_core::sim::{SimConfig, SimulatedGpu};
use sol_core::tuner::{Outcome, SafetyPolicy};
use sol_core::units::{MhzOffset, Percent};
use sol_ipc::{
    BackendState, BackendStatus, FanModeView, NextStartupProfile, PROTOCOL_VERSION, PolicyCaps, RejectCause,
    Request, Response, SkipCause, StartupProfileStatus,
};
use sol_service::backends::Opened;
use sol_service::config::{self, ConfigOrigin, ServiceConfig, UnverifiedRule};
use sol_service::registration::STARTUP_PROFILE_FILE;
use sol_service::startup_profile::{self, Change};
use sol_service::{DeviceSource, Service, ServiceOptions, StartupProfile, host};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const SEC: Duration = Duration::from_secs(1);

fn options(dir: &Path) -> ServiceOptions {
    ServiceOptions {
        state_dir: dir.to_path_buf(),
        policy: SafetyPolicy { allow_unverified: true, ..SafetyPolicy::default() },
        startup_profile: None,
        stability_window: Duration::from_secs(3600),
        policy_inputs: ConfigOrigin::Installed.into(),
    }
}

fn service(dir: &Path, gpu: &SimulatedGpu) -> Service {
    Service::with_devices(vec![Box::new(gpu.clone())], options(dir), CompatMatrix::default())
}

fn profile(body: &str) -> Profile {
    profile_named("test", body)
}

fn profile_named(name: &str, body: &str) -> Profile {
    Profile::from_toml(&format!("schema = 1\nname = \"{name}\"\n{body}")).unwrap()
}

fn backend(status: BackendState) -> BackendStatus {
    BackendStatus { backend: "test".into(), status, detail: format!("{status:?}"), devices: 0 }
}

/// A device source that is `NotReady` for the first `not_ready` polls, then finds `gpu`.
/// Returns how many times it was polled.
fn slow_driver(not_ready: usize, gpu: &SimulatedGpu) -> (impl DeviceSource + 'static, Arc<AtomicUsize>) {
    let polls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&polls);
    let gpu = gpu.clone();
    let source = move || {
        let n = counter.fetch_add(1, Ordering::SeqCst);
        if n < not_ready {
            Opened { devices: Vec::new(), statuses: vec![backend(BackendState::NotReady)] }
        } else {
            let mut ok = backend(BackendState::Ok);
            ok.devices = 1;
            Opened { devices: vec![Box::new(gpu.clone())], statuses: vec![ok] }
        }
    };
    (source, polls)
}

fn status(svc: &mut Service) -> (Vec<sol_ipc::DeviceStatus>, Vec<BackendStatus>) {
    match svc.handle(Request::Status) {
        Response::Status { devices, backends, .. } => (devices, backends),
        other => panic!("expected Status, got {other:?}"),
    }
}

fn polls(p: &Arc<AtomicUsize>) -> usize {
    p.load(Ordering::SeqCst)
}

fn apply(svc: &mut Service, p: Profile) -> Vec<sol_core::tuner::ApplyReport> {
    match svc.handle(Request::ApplyProfile { profile: p, allow_unverified: false }) {
        Response::Applied { reports } => reports,
        other => panic!("expected Applied, got {other:?}"),
    }
}

fn fan_mode(svc: &mut Service) -> FanModeView {
    match svc.handle(Request::Status) {
        Response::Status { devices, .. } => devices[0].fan_mode.clone(),
        other => panic!("expected Status, got {other:?}"),
    }
}

fn notices(svc: &mut Service) -> Vec<String> {
    match svc.handle(Request::Status) {
        Response::Status { devices, .. } => devices[0].notices.clone(),
        other => panic!("expected Status, got {other:?}"),
    }
}

/// Advance the simulation and the service together.
fn run(svc: &mut Service, gpu: &SimulatedGpu, secs: u32) -> f32 {
    let mut max_temp: f32 = 0.0;
    for _ in 0..secs {
        gpu.step(SEC);
        svc.tick(SEC);
        max_temp = max_temp.max(gpu.temp());
    }
    max_temp
}

const CURVE: &str = "[fan]\nmode = \"curve\"\npoints = [[40, 30], [60, 50], [75, 100]]\n";

// Replay enforces the exact simulator calls, including no retry or fallback after loss.
fn scripted(dir: &Path, gpu: &SimulatedGpu, calls: impl IntoIterator<Item = Operation>) -> (Service, Replay) {
    let mut script = Script::default();
    let id = script.add_device(gpu.info().clone()).unwrap();
    script.discover(Duration::ZERO, Duration::ZERO, Ok(vec![id])).unwrap();
    script.observe(id, Duration::ZERO, Duration::ZERO, Operation::Capabilities(gpu.capabilities())).unwrap();
    for op in calls {
        script.observe(id, Duration::ZERO, Duration::ZERO, op).unwrap();
    }
    let replay = Replay::new(script);
    let svc =
        Service::with_devices(replay.backend().devices().unwrap(), options(dir), CompatMatrix::default());
    (svc, replay)
}

#[test]
fn lost_fan_readback_is_uncertain_and_never_retried() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let duty = Percent::clamped(60.0);
    for readback in [
        vec![Operation::FanTargets(Err(DeviceError::Lost))],
        vec![
            Operation::FanTargets(Err(DeviceError::NotSupported)),
            Operation::Telemetry(Err(DeviceError::Lost)),
        ],
    ] {
        let calls = [Operation::SetFansAuto(Ok(())), Operation::SetFanDuty(duty, Ok(()))];
        let (mut svc, replay) = scripted(dir.path(), &gpu, calls.into_iter().chain(readback));
        let reports = apply(&mut svc, profile("[fan]\nmode = \"fixed\"\nduty = 60\n"));
        assert_eq!(svc.gpu_loss(&gpu.info().id), Some(LossStage::Verification));
        assert!(
            matches!(&reports[0].items[0].outcome, Outcome::Failed { error } if error.contains("unknown"))
        );
        replay.finish().unwrap();
    }
}

#[test]
fn unverified_fan_write_requires_handback_on_shutdown() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let (mut svc, replay) = scripted(
        dir.path(),
        &gpu,
        [
            Operation::SetFansAuto(Ok(())),
            Operation::SetFanDuty(Percent::clamped(30.0), Ok(())),
            Operation::FanTargets(Err(DeviceError::Lost)),
            Operation::SetFansAuto(Ok(())),
        ],
    );
    let reports = apply(&mut svc, profile("[fan]\nmode = \"fixed\"\nduty = 30\n"));
    assert!(!reports[0].all_applied());
    svc.shutdown();
    replay.finish().unwrap();
}

#[test]
fn loss_on_a_fanless_gpu_does_not_schedule_a_fan_write() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig { fan_count: 0, ..SimConfig::default() });
    let (mut svc, replay) = scripted(
        dir.path(),
        &gpu,
        [Operation::Telemetry(Err(DeviceError::Lost)), Operation::Telemetry(gpu.telemetry())],
    );
    svc.tick(SEC);
    svc.tick(SEC);
    assert_eq!(svc.gpu_loss(&gpu.info().id), Some(LossStage::Read));
    svc.shutdown();
    replay.finish().unwrap();
}

#[test]
fn interrupted_reset_retires_the_curve_and_retries_only_handback() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let (mut svc, replay) = scripted(
        dir.path(),
        &gpu,
        [
            Operation::SetFansAuto(Ok(())),
            Operation::SetPowerLimit(sol_core::Milliwatts(320_000), Err(DeviceError::Lost)),
            // Only the interrupted reset can have scheduled the handback.
            Operation::Telemetry(Err(DeviceError::NoPermission)),
            Operation::Telemetry(gpu.telemetry()),
            Operation::SetFansAuto(Err(DeviceError::NoPermission)),
            Operation::Telemetry(gpu.telemetry()),
            Operation::SetFansAuto(Ok(())),
            Operation::Telemetry(gpu.telemetry()),
        ],
    );
    assert!(apply(&mut svc, profile(CURVE))[0].all_applied());
    svc.handle(Request::Reset { device: None });
    for _ in 0..4 {
        svc.tick(SEC);
    }
    assert_eq!(svc.gpu_loss(&gpu.info().id), Some(LossStage::Write));
    assert_eq!(fan_mode(&mut svc), FanModeView::Firmware);
    svc.shutdown();
    replay.finish().unwrap();
}

#[test]
fn lost_power_verification_does_not_report_a_curve_as_applied() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let (mut svc, replay) = scripted(
        dir.path(),
        &gpu,
        [
            Operation::SetFansAuto(Ok(())),
            Operation::SetPowerLimit(sol_core::Milliwatts(288_000), Ok(())),
            Operation::TuningState(Err(DeviceError::Lost)),
        ],
    );
    let reports = apply(&mut svc, profile(&format!("[power]\npercent = 90\n{CURVE}")));
    assert_eq!(svc.gpu_loss(&gpu.info().id), Some(LossStage::Verification));
    assert_eq!(reports[0].items.len(), 1);
    assert!(matches!(reports[0].items[0].outcome, Outcome::Failed { .. }));
    assert_eq!(fan_mode(&mut svc), FanModeView::Firmware);
    replay.finish().unwrap();
}

#[test]
fn reset_preserves_confirmed_items_and_the_stage_of_loss() {
    use sol_core::{ClockDomain, Milliwatts};
    let gpu = SimulatedGpu::new(SimConfig::default());
    for stage in [LossStage::Write, LossStage::Verification] {
        let dir = tempfile::tempdir().unwrap();
        let mut calls = vec![
            Operation::SetFansAuto(Ok(())),
            Operation::SetPowerLimit(Milliwatts(320_000), Ok(())),
            Operation::TuningState(gpu.tuning_state()),
        ];
        let result = if stage == LossStage::Write { Err(DeviceError::Lost) } else { Ok(()) };
        calls.push(Operation::SetClockOffset(ClockDomain::Core, MhzOffset(0), result));
        if stage == LossStage::Verification {
            calls.push(Operation::TuningState(Err(DeviceError::Lost)));
        }
        let (mut svc, replay) = scripted(dir.path(), &gpu, calls);
        let Response::Applied { reports } = svc.handle(Request::Reset { device: None }) else {
            panic!("expected reset reports");
        };
        assert_eq!(svc.gpu_loss(&gpu.info().id), Some(stage));
        let items = &reports[0].items;
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].outcome, Outcome::Applied);
        assert!(matches!(items[1].outcome, Outcome::Failed { .. }));
        replay.finish().unwrap();
    }
}

#[test]
fn automatic_fan_operations_surface_loss_immediately() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let id = &gpu.info().id;
    let lost = Operation::SetFansAuto(Err(DeviceError::Lost));
    let (svc, replay) = scripted(dir.path(), &gpu, [lost.clone()]);
    assert_eq!(svc.gpu_loss(id), Some(LossStage::Write));
    replay.finish().unwrap();

    let (mut svc, replay) = scripted(
        dir.path(),
        &gpu,
        [
            Operation::SetFansAuto(Ok(())),
            Operation::Telemetry(gpu.telemetry()),
            Operation::SetFanDuty(Percent::clamped(50.0), Err(DeviceError::Lost)),
        ],
    );
    let curve = profile("[fan]\nmode = \"curve\"\npoints = [[20, 50], [90, 50]]");
    assert!(apply(&mut svc, curve)[0].all_applied());
    svc.tick(SEC);
    assert_eq!(svc.gpu_loss(id), Some(LossStage::Write));
    replay.finish().unwrap();

    let (mut svc, replay) = scripted(dir.path(), &gpu, [Operation::SetFansAuto(Ok(())), lost]);
    assert!(apply(&mut svc, profile(CURVE))[0].all_applied());
    svc.shutdown();
    assert_eq!(svc.gpu_loss(id), Some(LossStage::Write));
    replay.finish().unwrap();
}

#[test]
fn service_distinguishes_gpu_loss_on_reads_from_a_missing_sensor() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let id = &gpu.info().id;
    let (mut ordinary, replay) = scripted(
        dir.path(),
        &gpu,
        [
            Operation::SetFansAuto(Ok(())),
            Operation::Telemetry(Err(DeviceError::Other(DeviceError::Lost.to_string()))),
        ],
    );
    ordinary.tick(SEC);
    assert_eq!(ordinary.gpu_loss(id), None);
    replay.finish().unwrap();
    let mut svc = service(dir.path(), &gpu);
    gpu.with_faults(|f| f.temp_sensor_fails = true);
    svc.tick(SEC);
    assert_eq!(svc.gpu_loss(id), None);
    gpu.with_faults(|f| f.device_lost = true);
    svc.tick(SEC);
    assert_eq!(svc.gpu_loss(id), Some(LossStage::Read));
    // A new service encounters loss on the capability read before the first tick.
    assert_eq!(service(dir.path(), &gpu).gpu_loss(id), Some(LossStage::Read));
}

#[test]
fn fan_curve_keeps_a_loaded_gpu_out_of_thermal_slowdown() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    gpu.set_load(1.0);
    let mut svc = service(dir.path(), &gpu);
    assert!(apply(&mut svc, profile(CURVE))[0].all_applied());

    let max = run(&mut svc, &gpu, 600);
    assert!(max < 80.0, "curve should hold the GPU well under slowdown, peaked at {max:.1}");
    assert!(matches!(fan_mode(&mut svc), FanModeView::Curve { last_duty: Some(_) }));
    assert!(!gpu.fans_on_firmware());
}

#[test]
fn a_too_quiet_fixed_fan_is_handed_back_to_firmware_before_slowdown() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    gpu.set_load(1.0);
    let mut svc = service(dir.path(), &gpu);
    assert!(apply(&mut svc, profile("[fan]\nmode = \"fixed\"\nduty = 30\n"))[0].all_applied());
    assert!(matches!(fan_mode(&mut svc), FanModeView::Fixed { .. }));

    let max = run(&mut svc, &gpu, 600);
    assert!(max < SimConfig::default().slowdown_temp, "watchdog let it reach slowdown: {max:.1}");
    assert_eq!(fan_mode(&mut svc), FanModeView::Firmware);
    assert!(gpu.fans_on_firmware());
    assert!(notices(&mut svc).iter().any(|n| n.contains("watchdog")));
}

#[test]
fn curve_hands_back_to_firmware_when_the_sensor_dies() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let mut svc = service(dir.path(), &gpu);
    apply(&mut svc, profile(CURVE));
    run(&mut svc, &gpu, 5);
    assert!(!gpu.fans_on_firmware());

    gpu.with_faults(|f| f.temp_sensor_fails = true);
    run(&mut svc, &gpu, 3);
    assert!(gpu.fans_on_firmware());
    assert_eq!(fan_mode(&mut svc), FanModeView::Firmware);
}

#[test]
fn curve_hands_back_to_firmware_after_repeated_write_failures() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    gpu.set_load(1.0);
    let mut svc = service(dir.path(), &gpu);
    apply(&mut svc, profile(CURVE));
    run(&mut svc, &gpu, 2);
    gpu.with_faults(|f| f.fan_writes_fail = true);
    // The duty has to change for the loop to write; heating guarantees that.
    run(&mut svc, &gpu, 60);
    assert_eq!(fan_mode(&mut svc), FanModeView::Firmware);
    assert!(gpu.fans_on_firmware());
}

#[test]
fn startup_takes_fans_back_from_a_dead_previous_instance() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    gpu.clone().set_fan_duty(Percent::new(40.0).unwrap()).unwrap();
    assert!(!gpu.fans_on_firmware());
    let _svc = service(dir.path(), &gpu);
    assert!(gpu.fans_on_firmware());
}

#[test]
fn graceful_shutdown_returns_fans_and_disarms_the_guard() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let mut svc = service(dir.path(), &gpu);
    apply(&mut svc, profile(&format!("[power]\npercent = 90\n{CURVE}")));
    run(&mut svc, &gpu, 3);
    svc.shutdown();
    assert!(gpu.fans_on_firmware());
    assert!(!dir.path().join("crash-guard.json").exists());
}

#[test]
fn crash_guard_blocks_the_startup_profile_after_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let oc = profile_named("oc", "[clocks]\ncore_offset_mhz = 150\n");
    let gpu = SimulatedGpu::new(SimConfig::default());

    // First boot: the startup profile applies by itself, then the PC "crashes" (the service
    // is dropped without a graceful stop, inside the stability window).
    {
        let mut cfg = options(dir.path());
        cfg.startup_profile = Some(StartupProfile::Trusted(oc.clone()));
        let _svc = Service::with_devices(vec![Box::new(gpu.clone())], cfg, CompatMatrix::default());
        assert_eq!(gpu.tuning_state().unwrap().core_offset, Some(MhzOffset(150)));
    }

    // The reboot resets the card; the driver doesn't keep offsets.
    let gpu = SimulatedGpu::new(SimConfig::default());
    let mut cfg = options(dir.path());
    cfg.startup_profile = Some(StartupProfile::Trusted(oc));
    let mut svc = Service::with_devices(vec![Box::new(gpu.clone())], cfg, CompatMatrix::default());
    assert_eq!(svc.tripped().map(|s| s.profile.as_str()), Some("oc"));
    assert_eq!(gpu.tuning_state().unwrap().core_offset, Some(MhzOffset(0)));
    assert!(notices(&mut svc).iter().any(|n| n.contains("crash guard")), "{:?}", notices(&mut svc));
    let err = svc.startup().unwrap_err();
    assert!(err.contains("crash guard"), "{err}");

    // The user fixes things and clears the guard.
    assert!(matches!(svc.handle(Request::GuardClear), Response::Ok { .. }));
    assert!(svc.startup().unwrap()[0].all_applied());
}

#[test]
fn guard_disarms_once_the_stability_window_passes() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let mut cfg = options(dir.path());
    cfg.stability_window = Duration::ZERO;
    let mut svc = Service::with_devices(vec![Box::new(gpu.clone())], cfg, CompatMatrix::default());
    apply(&mut svc, profile("[power]\npercent = 95\n"));
    assert!(dir.path().join("crash-guard.json").exists());
    svc.tick(SEC);
    assert!(!dir.path().join("crash-guard.json").exists());
}

#[test]
fn unverified_writes_are_blocked_unless_the_request_opts_in() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let mut cfg = options(dir.path());
    cfg.policy.allow_unverified = false;
    let mut svc = Service::with_devices(vec![Box::new(gpu.clone())], cfg, CompatMatrix::default());

    let p = profile("[clocks]\ncore_offset_mhz = 60\n");
    let reports = apply(&mut svc, p.clone());
    assert!(matches!(reports[0].items[0].outcome, Outcome::Blocked { .. }));

    let Response::Applied { reports } =
        svc.handle(Request::ApplyProfile { profile: p, allow_unverified: true })
    else {
        panic!()
    };
    assert!(reports[0].all_applied());
    assert_eq!(gpu.tuning_state().unwrap().core_offset, Some(MhzOffset(60)));
}

#[test]
fn reset_returns_to_stock() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let mut svc = service(dir.path(), &gpu);
    apply(&mut svc, profile(&format!("[power]\npercent = 80\n[clocks]\nmemory_offset_mhz = 400\n{CURVE}")));
    let Response::Applied { reports } = svc.handle(Request::Reset { device: None }) else { panic!() };
    assert!(reports[0].all_applied(), "{reports:#?}");
    assert_eq!(gpu.tuning_state().unwrap().memory_offset, Some(MhzOffset(0)));
    assert_eq!(fan_mode(&mut svc), FanModeView::Firmware);
}

#[test]
fn set_fan_request_and_profile_targeting() {
    let dir = tempfile::tempdir().unwrap();
    let a = SimulatedGpu::with_id(SimConfig { name: "Alpha".into(), ..SimConfig::default() }, "sim:a");
    let b = SimulatedGpu::with_id(SimConfig { name: "Beta".into(), ..SimConfig::default() }, "sim:b");
    let mut svc = Service::with_devices(
        vec![Box::new(a.clone()), Box::new(b.clone())],
        options(dir.path()),
        CompatMatrix::default(),
    );

    let r = svc.handle(Request::SetFan {
        device: Some(sol_core::DeviceId("sim:b".into())),
        setting: FanSetting::Fixed { duty: Percent::new(70.0).unwrap() },
        allow_unverified: false,
    });
    let Response::Applied { reports } = r else { panic!("{r:?}") };
    assert_eq!(reports.len(), 1);
    assert!(a.fans_on_firmware());
    assert!(!b.fans_on_firmware());
}

#[test]
fn hello_checks_the_protocol_version() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let mut svc = service(dir.path(), &gpu);
    assert!(matches!(svc.handle(Request::Hello { protocol: PROTOCOL_VERSION }), Response::Hello { .. }));
    assert!(matches!(svc.handle(Request::Hello { protocol: 999 }), Response::Error { .. }));
}

#[test]
fn the_startup_profile_waits_for_a_gpu_that_is_not_ready_yet() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    // A previous instance died holding the fans.
    gpu.clone().set_fan_duty(Percent::new(40.0).unwrap()).unwrap();
    let (source, polled) = slow_driver(2, &gpu);
    let mut cfg = options(dir.path());
    cfg.startup_profile = Some(StartupProfile::Trusted(profile("[clocks]\ncore_offset_mhz = 100\n")));
    let mut svc = Service::new(source, cfg, CompatMatrix::default());

    // Polled once at start: nothing yet, and clients can see why.
    assert_eq!(polls(&polled), 1);
    let (devices, backends) = status(&mut svc);
    assert!(devices.is_empty());
    assert_eq!(backends[0].status, BackendState::NotReady);

    // The first retry comes 2 s later, the next one 4 s after that.
    svc.tick(SEC);
    assert_eq!(polls(&polled), 1);
    svc.tick(SEC);
    assert_eq!(polls(&polled), 2);
    for _ in 0..3 {
        svc.tick(SEC);
    }
    assert_eq!(polls(&polled), 2);
    assert!(!gpu.fans_on_firmware(), "nothing touches a GPU the service hasn't found");
    svc.tick(SEC);
    assert_eq!(polls(&polled), 3);

    // Found: the startup takeover runs, then the startup profile applies.
    assert!(gpu.fans_on_firmware());
    assert_eq!(gpu.tuning_state().unwrap().core_offset, Some(MhzOffset(100)));
    let (devices, backends) = status(&mut svc);
    assert_eq!(devices.len(), 1);
    assert_eq!(backends[0].status, BackendState::Ok);

    // Once a GPU is found the source isn't polled again.
    for _ in 0..120 {
        svc.tick(SEC);
    }
    assert_eq!(polls(&polled), 3);
}

#[test]
fn the_retry_wait_doubles_up_to_thirty_seconds() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let (source, polled) = slow_driver(usize::MAX, &gpu);
    let mut svc = Service::new(source, options(dir.path()), CompatMatrix::default());
    // Waits of 2, 4, 8, 16, 30, 30 s: polls land at 2, 6, 14, 30, 60 and 90 s after start.
    let mut seen = Vec::new();
    for second in 1..=90 {
        svc.tick(SEC);
        if polls(&polled) > seen.len() + 1 {
            seen.push(second);
        }
    }
    assert_eq!(seen, vec![2, 6, 14, 30, 60, 90]);
}

#[test]
fn a_rejected_startup_profile_is_not_applied_and_a_notice_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let mut cfg = options(dir.path());
    cfg.startup_profile = Some(StartupProfile::Rejected {
        cause: RejectCause::Untrusted,
        reason: "non-administrators can change it (BUILTIN\\Users)".into(),
    });
    let mut svc = Service::with_devices(vec![Box::new(gpu.clone())], cfg, CompatMatrix::default());
    assert!(
        notices(&mut svc)
            .iter()
            .any(|n| n.starts_with("startup profile not applied") && n.contains("non-administrators")),
        "{:?}",
        notices(&mut svc)
    );
    assert_eq!(gpu.tuning_state().unwrap().core_offset, Some(MhzOffset(0)));
    assert!(!dir.path().join("crash-guard.json").exists());
}

#[test]
fn a_tuning_tool_started_after_the_service_gets_a_notice_and_fan_writes_continue() {
    use sol_service::conflicts::{Conflict, Role};
    use std::sync::Mutex;

    let dir = tempfile::tempdir().unwrap();
    let a = SimulatedGpu::with_id(SimConfig::default(), "sim:a");
    let b = SimulatedGpu::with_id(SimConfig::default(), "sim:b");
    a.set_load(1.0);
    let running: Arc<Mutex<Vec<Conflict>>> = Arc::default();
    let seen = Arc::clone(&running);
    let mut svc = Service::with_devices(
        vec![Box::new(a.clone()), Box::new(b.clone())],
        options(dir.path()),
        CompatMatrix::default(),
    )
    .with_conflict_detector(move || seen.lock().unwrap().clone());
    apply(&mut svc, profile(CURVE));
    run(&mut svc, &a, 5);

    // Afterburner starts at login, after the service.
    running.lock().unwrap().push(Conflict {
        tool: "MSI Afterburner",
        process: "MSIAfterburner.exe".into(),
        role: Role::Tuning,
    });
    // An overlay doesn't conflict and gets no notice.
    running.lock().unwrap().push(Conflict {
        tool: "RivaTuner Statistics Server",
        process: "RTSS.exe".into(),
        role: Role::Overlay,
    });
    // Still running through two more checks: it is reported once, not at every check.
    run(&mut svc, &a, 30 + 2 * 30);

    let (devices, _) = status(&mut svc);
    assert_eq!(devices.len(), 2);
    for d in &devices {
        let about_afterburner: Vec<_> = d.notices.iter().filter(|n| n.contains("MSI Afterburner")).collect();
        assert_eq!(about_afterburner.len(), 1, "{:?}", d.notices);
        assert!(!d.notices.iter().any(|n| n.contains("RivaTuner")), "{:?}", d.notices);
    }
    assert!(!a.fans_on_firmware(), "the service keeps driving its fans");
    assert!(matches!(fan_mode(&mut svc), FanModeView::Curve { last_duty: Some(_) }));

    // It goes away again.
    running.lock().unwrap().clear();
    run(&mut svc, &a, 30);
    assert!(
        notices(&mut svc).iter().any(|n| n == "MSI Afterburner is no longer running"),
        "{:?}",
        notices(&mut svc)
    );
}

#[test]
fn uninstall_returns_every_gpu_to_stock() {
    let a = SimulatedGpu::with_id(SimConfig::default(), "sim:a");
    let b = SimulatedGpu::with_id(SimConfig::default(), "sim:b");
    let stock_limit = a.tuning_state().unwrap().power_limit;
    for gpu in [&a, &b] {
        let mut g = gpu.clone();
        g.set_power_limit(sol_core::units::Milliwatts(250_000)).unwrap();
        g.set_clock_offset(sol_core::device::ClockDomain::Memory, MhzOffset(500)).unwrap();
        g.set_fan_duty(Percent::new(35.0).unwrap()).unwrap();
    }

    let result = sol_service::reset_to_stock(vec![Box::new(a.clone()), Box::new(b.clone())]);
    assert!(result.ok(), "{result:?}");
    assert_eq!(result.reports.len(), 2);
    for gpu in [&a, &b] {
        let t = gpu.tuning_state().unwrap();
        assert_eq!(t.memory_offset, Some(MhzOffset(0)));
        assert_eq!(t.power_limit, stock_limit);
        assert!(gpu.fans_on_firmware());
    }
}

#[test]
fn uninstall_reports_a_gpu_it_could_not_reset() {
    let good = SimulatedGpu::with_id(SimConfig::default(), "sim:good");
    let bad = SimulatedGpu::with_id(SimConfig::default(), "sim:bad");
    bad.with_faults(|f| f.permission_denied = true);
    let result = sol_service::reset_to_stock(vec![Box::new(good), Box::new(bad)]);
    assert!(!result.ok());
    assert_eq!(result.failures.len(), 1, "{result:?}");
    assert!(result.failures[0].contains("sim:bad"), "{result:?}");

    let nothing = sol_service::reset_to_stock(Vec::new());
    assert!(!nothing.ok(), "with no GPU to reset, uninstall must not claim it returned to stock");
}

#[test]
fn a_tuning_tool_seen_before_the_gpu_is_ready_is_reported_on_the_gpu_found_later() {
    use sol_service::conflicts::{Conflict, Role};

    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let (source, _) = slow_driver(5, &gpu);
    let mut svc =
        Service::new(source, options(dir.path()), CompatMatrix::default()).with_conflict_detector(|| {
            vec![Conflict { tool: "Fan Control", process: "FanControl.exe".into(), role: Role::FanControl }]
        });
    // At boot: the tool is already running, the driver isn't ready yet.
    svc.tick(SEC);
    assert!(status(&mut svc).0.is_empty());
    for _ in 0..60 {
        svc.tick(SEC);
    }
    let (devices, _) = status(&mut svc);
    assert_eq!(devices.len(), 1);
    assert!(
        devices[0].notices.iter().any(|n| n.contains("Fan Control is running")),
        "{:?}",
        devices[0].notices
    );
}

#[test]
fn an_unexpected_backend_error_is_retried_too() {
    let dir = tempfile::tempdir().unwrap();
    let polled = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&polled);
    let source = move || {
        counter.fetch_add(1, Ordering::SeqCst);
        Opened { devices: Vec::new(), statuses: vec![backend(BackendState::Error)] }
    };
    let mut svc = Service::new(source, options(dir.path()), CompatMatrix::default());
    for _ in 0..10 {
        svc.tick(SEC);
    }
    assert!(polls(&polled) > 1, "only a missing or unusable runtime is given up on");
}

#[test]
fn a_missing_runtime_is_not_retried() {
    let dir = tempfile::tempdir().unwrap();
    let polled = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&polled);
    let source = move || {
        counter.fetch_add(1, Ordering::SeqCst);
        Opened { devices: Vec::new(), statuses: vec![backend(BackendState::NotPresent)] }
    };
    let mut svc = Service::new(source, options(dir.path()), CompatMatrix::default());
    for _ in 0..120 {
        svc.tick(SEC);
    }
    assert_eq!(polls(&polled), 1);
    let (devices, backends) = status(&mut svc);
    assert!(devices.is_empty());
    assert_eq!(backends[0].status, BackendState::NotPresent);
}

fn outcomes(reports: &[sol_core::tuner::ApplyReport]) -> Vec<String> {
    reports[0]
        .items
        .iter()
        .map(|i| {
            let kind = match &i.outcome {
                Outcome::Applied => "applied",
                Outcome::Rejected { .. } => "rejected",
                Outcome::Blocked { .. } => "blocked",
                _ => "other",
            };
            format!("{:?}: {kind}", i.feature)
        })
        .collect()
}

#[test]
fn console_policy_records_explicit_flags_even_when_redundant() {
    use clap::Parser;
    use sol_service::cli::{Cli, Command};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("console.toml");
    let boot = |args: &[&str]| {
        let Command::Run { config, overrides, .. } =
            Cli::try_parse_from(["sol-service", "run"].into_iter().chain(args.iter().copied()))
                .unwrap()
                .command
        else {
            panic!()
        };
        let settings = overrides.load(config.as_deref())?;
        let opts = ServiceOptions::from_config(dir.path().into(), settings, None);
        let mut svc = Service::with_devices(vec![], opts, CompatMatrix::default());
        let wire = status_policy(&mut svc);
        assert_eq!(
            wire.write_policy.origin,
            if config.is_some() { sol_ipc::PolicyOrigin::Console } else { sol_ipc::PolicyOrigin::Defaults }
        );
        let expected = if args.contains(&"--allow-unverified") {
            vec![sol_ipc::PolicyOverride::AllowUnverified]
        } else {
            vec![]
        };
        assert_eq!(wire.write_policy.overrides, expected);
        assert_eq!(wire.write_policy.unverified, svc.write_policy().unverified);
        Ok::<_, String>(svc.write_policy())
    };
    let flag = boot(&["--allow-unverified"]).unwrap();
    assert_eq!(flag.inputs.origin, ConfigOrigin::Defaults);
    assert!(flag.inputs.allow_unverified_override);
    assert_eq!(flag.unverified, UnverifiedRule::AllowedByDefault);
    let file = path.to_str().unwrap();
    std::fs::write(&path, "schema = 1\n").unwrap();
    let plain = boot(&["--config", file, "--tick-ms", "500"]).unwrap();
    assert_eq!(plain.inputs.origin, ConfigOrigin::Console);
    assert!(!plain.inputs.allow_unverified_override);
    assert_eq!(plain.unverified, UnverifiedRule::RequiresOptIn);
    let explicit = boot(&["--config", file, "--allow-unverified"]).unwrap();
    assert_eq!(explicit.inputs.origin, ConfigOrigin::Console);
    assert!(explicit.inputs.allow_unverified_override);
    assert_eq!(explicit.unverified, UnverifiedRule::AllowedByDefault);
    std::fs::write(&path, "schema = 1\nallow_unverified = true\n").unwrap();
    assert_eq!(boot(&["--config", file, "--allow-unverified"]).unwrap(), explicit);
    let from_file = boot(&["--config", file]).unwrap();
    assert!(!from_file.inputs.allow_unverified_override);
    assert_eq!(from_file.unverified, UnverifiedRule::AllowedByDefault);
    std::fs::write(&path, "schema = 99\n").unwrap();
    assert!(boot(&["--config", file, "--allow-unverified"]).is_err());
}

#[test]
fn installed_policy_keeps_its_origin_and_caps_even_without_devices() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let boot = || {
        let (config, detail) = config::load_installed(&path, |_| Ok(None)).into_startup();
        assert_eq!(detail, None);
        let opts = ServiceOptions::from_config(dir.path().into(), config, None);
        Service::with_devices(vec![], opts, CompatMatrix::default())
    };
    assert_eq!(status_policy(&mut boot()).write_policy.origin, sol_ipc::PolicyOrigin::Defaults);
    let defaults = boot().write_policy();
    assert_eq!(defaults.inputs.origin, ConfigOrigin::Defaults);
    assert_eq!(defaults.unverified, UnverifiedRule::RequiresOptIn);
    assert_eq!(defaults.caps, Some(PolicyCaps::default()));
    std::fs::write(&path, "schema = 1\n").unwrap();
    assert_eq!(status_policy(&mut boot()).write_policy.origin, sol_ipc::PolicyOrigin::Installed);
    let installed = boot().write_policy();
    assert_eq!(installed.inputs.origin, ConfigOrigin::Installed);
    assert!(!installed.inputs.allow_unverified_override);
    assert_eq!(installed.caps, defaults.caps);
    std::fs::write(&path, "schema = 1\nmax_core_offset_mhz = 0\nallow_unverified = true\n").unwrap();
    let svc = boot();
    std::fs::write(&path, "schema = 1\n").unwrap();
    let active = svc.write_policy();
    assert_eq!(active.inputs.origin, ConfigOrigin::Installed);
    assert_eq!(active.unverified, UnverifiedRule::AllowedByDefault);
    assert!(!active.inputs.allow_unverified_override);
    assert_eq!(active.caps.unwrap().max_core_offset_mhz, Some(0));
}

#[test]
fn policy_caps_bind_the_startup_profile_and_every_request() {
    // The caps come from a service config file, the way the host builds the service.
    let from_file = |toml: &str, dir: &Path, startup: Option<StartupProfile>| {
        let config = ServiceConfig::from_toml(toml).unwrap();
        ServiceOptions::from_config(
            dir.to_path_buf(),
            config::Loaded::Trusted(config).into_startup().0,
            startup,
        )
    };
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let startup =
        profile("[power]\npercent = 105\n[clocks]\ncore_offset_mhz = 150\nmemory_offset_mhz = 300\n");
    let opts = from_file(
        "schema = 1\nallow_unverified = true\nmax_power_percent = 100\nmax_core_offset_mhz = 100\n",
        dir.path(),
        Some(StartupProfile::Trusted(startup)),
    );
    let mut svc = Service::with_devices(vec![Box::new(gpu.clone())], opts, CompatMatrix::default());

    // The startup profile's items over a cap are refused, not lowered to it; the rest applies.
    let stock_power = sol_core::units::Milliwatts::from_watts(SimConfig::default().default_power_w);
    let state = gpu.tuning_state().unwrap();
    assert_eq!(state.power_limit, Some(stock_power));
    assert_eq!(state.core_offset, Some(MhzOffset(0)));
    assert_eq!(state.memory_offset, Some(MhzOffset(300)));
    let reports = svc.startup().unwrap();
    assert_eq!(
        outcomes(&reports),
        ["PowerLimit: rejected", "ClockOffset: rejected", "ClockOffset: applied"],
        "{reports:#?}"
    );

    // With unverified writes off service-wide, a client's own opt-in still works, but it
    // can't loosen a cap.
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let opts = from_file("schema = 1\nmax_core_offset_mhz = 100\n", dir.path(), None);
    let mut svc = Service::with_devices(vec![Box::new(gpu.clone())], opts, CompatMatrix::default());
    let before = svc.write_policy();
    assert_eq!(before.unverified, UnverifiedRule::RequiresOptIn);
    assert_eq!(before.caps.unwrap().max_core_offset_mhz, Some(100));
    let mut ask = |mhz: i32, allow_unverified: bool| {
        let body = format!("[clocks]\ncore_offset_mhz = {mhz}\n");
        match svc.handle(Request::ApplyProfile { profile: profile(&body), allow_unverified }) {
            Response::Applied { reports } => outcomes(&reports),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(ask(-150, true), ["ClockOffset: rejected"]);
    assert_eq!(gpu.tuning_state().unwrap().core_offset, Some(MhzOffset(0)));
    assert_eq!(ask(100, true), ["ClockOffset: applied"]);
    assert_eq!(gpu.tuning_state().unwrap().core_offset, Some(MhzOffset(100)));
    // And without the opt-in, the unverified driver blocks even a write inside the caps.
    assert_eq!(ask(50, false), ["ClockOffset: blocked"]);
    assert_eq!(svc.write_policy(), before);

    let matrix = CompatMatrix::from_toml(
        "[[entry]]\nvendor = \"simulated\"\nfeature = \"clock_offset\"\nstatus = \"broken\"\nnote = \"sim\"\nevidence = \"test\"\n",
    ).unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let mut svc = Service::with_devices(vec![Box::new(gpu.clone())], options(dir.path()), matrix);
    let Response::Applied { reports } = svc.handle(Request::ApplyProfile {
        profile: profile("[clocks]\ncore_offset_mhz = 50\n"),
        allow_unverified: true,
    }) else {
        panic!()
    };
    assert!(matches!(
        reports[0].items[0].outcome,
        Outcome::Blocked { cause: sol_core::tuner::BlockCause::Broken, .. }
    ));
    assert_eq!(gpu.tuning_state().unwrap().core_offset, Some(MhzOffset(0)));
}

#[test]
fn rejected_config_details_stay_in_the_log_for_every_cause() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("private-config.toml");
    std::fs::write(&path, "schema = 1\nprivate_key = 42\n").unwrap();
    for (loaded, cause, private, safe) in [
        (
            config::load_installed(&path, |_| Ok(Some("private ACL".into()))),
            RejectCause::Untrusted,
            "private ACL",
            "could not be trusted",
        ),
        (
            config::load_installed(&path, |_| Err("private error".into())),
            RejectCause::Untrusted,
            "private error",
            "could not be trusted",
        ),
        (
            config::load_installed(dir.path(), |_| Ok(None)),
            RejectCause::Unreadable,
            "can't read",
            "could not be read",
        ),
        (config::load_installed(&path, |_| Ok(None)), RejectCause::Invalid, "private_key", "invalid"),
    ] {
        let (config, detail) = loaded.into_startup();
        assert!(detail.unwrap().contains(private));
        let startup = StartupProfile::Trusted(profile("[clocks]\ncore_offset_mhz = 80\n"));
        let opts = ServiceOptions::from_config(dir.path().into(), config, Some(startup));
        let gpu = SimulatedGpu::new(SimConfig::default());
        let mut svc = Service::with_devices(vec![Box::new(gpu.clone())], opts, CompatMatrix::default());
        let policy = svc.write_policy();
        assert_eq!(policy.inputs.origin, ConfigOrigin::Rejected(cause));
        assert_eq!(policy.unverified, UnverifiedRule::Blocked);
        assert_eq!(policy.caps, None);
        let wire = status_policy(&mut svc);
        assert_eq!(wire.policy_caps, None);
        assert_eq!(wire.write_policy.origin, sol_ipc::PolicyOrigin::Rejected);
        assert_eq!(wire.write_policy.unverified, UnverifiedRule::Blocked);
        assert!(wire.write_policy.overrides.is_empty());
        let rejection = wire.write_policy.rejection.unwrap();
        assert_eq!(rejection.cause, cause);
        assert!(rejection.reason.contains(safe));
        let (_, skip, reason) = skipped(&mut svc);
        assert_eq!(skip, SkipCause::WritesBlocked);
        assert!(reason.contains(safe) && reason.contains("sol-service install --config"), "{reason}");
        let response = svc.handle(Request::Status);
        let Response::Status { ref devices, .. } = response else { panic!() };
        assert_eq!(devices[0].notices[0], reason);
        let status = format!("{response:?}");
        for secret in [private, "private-config", dir.path().file_name().unwrap().to_str().unwrap()] {
            assert!(!status.contains(secret), "{status}");
        }
        let refusal = svc.handle(Request::ApplyProfile {
            profile: profile("[clocks]\ncore_offset_mhz = 90\n"),
            allow_unverified: true,
        });
        assert_eq!(refusal, Response::Error { message: reason });
        assert_eq!(gpu.tuning_state().unwrap().core_offset, Some(MhzOffset(0)));
    }
}

#[test]
fn a_rejected_service_config_blocks_every_write_except_a_return_to_stock() {
    let dir = tempfile::tempdir().unwrap();
    let a = SimulatedGpu::with_id(SimConfig::default(), "sim:a");
    let b = SimulatedGpu::with_id(SimConfig::default(), "sim:b");
    let mut cfg = options(dir.path());
    cfg.policy_inputs = ConfigOrigin::Rejected(RejectCause::Invalid).into();
    cfg.startup_profile = Some(StartupProfile::Trusted(profile("[clocks]\ncore_offset_mhz = 100\n")));
    // A tuning tool that keeps starting and stopping, so later notices pile up.
    let checks = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&checks);
    let flapping = move || {
        let n = counted.fetch_add(1, Ordering::SeqCst);
        let afterburner = sol_service::conflicts::Conflict {
            tool: "MSI Afterburner",
            process: "MSIAfterburner.exe".into(),
            role: sol_service::conflicts::Role::Tuning,
        };
        if n % 2 == 0 { vec![afterburner] } else { Vec::new() }
    };
    let mut svc =
        Service::with_devices(vec![Box::new(a.clone()), Box::new(b.clone())], cfg, CompatMatrix::default())
            .with_conflict_detector(flapping);

    // The startup profile is skipped, and every GPU says why first, however many notices come later.
    assert_eq!(a.tuning_state().unwrap().core_offset, Some(MhzOffset(0)));
    for _ in 0..30 {
        svc.tick(sol_service::CONFLICT_RECHECK);
    }
    assert!(checks.load(Ordering::SeqCst) >= 30);
    let (devices, _) = status(&mut svc);
    for d in &devices {
        let notice = &d.notices[0];
        assert!(notice.contains("invalid") && !notice.contains("tick_ms"), "{notice}");
    }
    let reason = svc.startup().unwrap_err();
    assert_eq!(reason, devices[0].notices[0]);

    // Every write that would tune is refused with the reason, opt-in or not.
    let curve = profile(CURVE).fan.unwrap();
    for request in [
        Request::ApplyProfile {
            profile: profile("[clocks]\ncore_offset_mhz = 50\n"),
            allow_unverified: true,
        },
        Request::ApplyProfile { profile: profile("[power]\npercent = 90\n"), allow_unverified: false },
        Request::SetFan {
            device: None,
            setting: FanSetting::Fixed { duty: Percent::clamped(60.0) },
            allow_unverified: true,
        },
        Request::SetFan { device: None, setting: curve, allow_unverified: false },
    ] {
        match svc.handle(request.clone()) {
            Response::Error { message } => assert_eq!(message, reason),
            other => panic!("{request:?} -> {other:?}"),
        }
    }
    assert!(a.fans_on_firmware() && b.fans_on_firmware());
    assert_eq!(a.tuning_state().unwrap().core_offset, Some(MhzOffset(0)));

    // A return to stock still works: settings an earlier run left behind can be undone.
    a.clone().set_clock_offset(sol_core::device::ClockDomain::Core, MhzOffset(120)).unwrap();
    a.clone().set_fan_duty(Percent::clamped(70.0)).unwrap();
    let Response::Applied { reports } =
        svc.handle(Request::SetFan { device: None, setting: FanSetting::Auto, allow_unverified: false })
    else {
        panic!()
    };
    assert!(reports.iter().all(|r| r.all_applied()), "{reports:#?}");
    assert!(a.fans_on_firmware());
    assert_eq!(a.tuning_state().unwrap().core_offset, Some(MhzOffset(120)));
    let Response::Applied { reports } = svc.handle(Request::Reset { device: None }) else { panic!() };
    assert!(reports.iter().all(|r| r.all_applied()), "{reports:#?}");
    assert_eq!(a.tuning_state().unwrap().core_offset, Some(MhzOffset(0)));
}

#[test]
fn sol_fan_auto_returns_fans_to_firmware_on_an_unverified_gpu_while_the_config_is_rejected() {
    // What the installed service runs with once its config is rejected: the default policy,
    // which doesn't allow unverified writes, and nothing in the matrix verified.
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let mut cfg = options(dir.path());
    cfg.policy = SafetyPolicy::default();
    cfg.policy_inputs = ConfigOrigin::Rejected(RejectCause::Invalid).into();
    let mut svc = Service::with_devices(vec![Box::new(gpu.clone())], cfg, CompatMatrix::default());
    gpu.clone().set_fan_duty(Percent::clamped(70.0)).unwrap();
    assert!(!gpu.fans_on_firmware());

    let Response::Applied { reports } =
        svc.handle(Request::SetFan { device: None, setting: FanSetting::Auto, allow_unverified: false })
    else {
        panic!()
    };
    assert!(reports.iter().all(|r| r.all_applied()), "{reports:#?}");
    assert!(gpu.fans_on_firmware());
}

/// What `status` says about the startup profile.
fn startup_state(svc: &mut Service) -> StartupProfileStatus {
    match svc.handle(Request::Status) {
        Response::Status { startup_profile, .. } => startup_profile,
        other => panic!("expected Status, got {other:?}"),
    }
}

/// The policy caps `status` reports.
fn status_policy(svc: &mut Service) -> sol_ipc::StatusPolicy {
    match svc.handle(Request::Status) {
        Response::Status { policy: Some(policy), .. } => policy,
        other => panic!("expected Status, got {other:?}"),
    }
}

/// The name, cause and reason of a skipped startup profile.
fn skipped(svc: &mut Service) -> (String, SkipCause, String) {
    match startup_state(svc) {
        StartupProfileStatus::Skipped { name, cause, reason } => (name, cause, reason),
        other => panic!("expected Skipped, got {other:?}"),
    }
}

fn applied(name: &str, all_applied: bool) -> StartupProfileStatus {
    StartupProfileStatus::Applied { name: name.into(), all_applied }
}

#[test]
fn status_says_no_startup_profile_is_set_and_nothing_is_capped() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let mut svc = service(dir.path(), &gpu);
    assert_eq!(startup_state(&mut svc), StartupProfileStatus::None);
    assert_eq!(
        status_policy(&mut svc).policy_caps.unwrap(),
        PolicyCaps { max_power_percent: None, max_core_offset_mhz: None, max_memory_offset_mhz: None }
    );
}

#[test]
fn status_names_the_applied_startup_profile_and_the_caps_from_the_service_config() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let config = ServiceConfig::from_toml(
        "schema = 1\nallow_unverified = true\nmax_power_percent = 95\nmax_memory_offset_mhz = 400\n",
    )
    .unwrap();
    let quiet = profile_named("quiet", "[clocks]\ncore_offset_mhz = 50\n");
    let opts = ServiceOptions::from_config(
        dir.path().to_path_buf(),
        config::Loaded::Trusted(config).into_startup().0,
        Some(StartupProfile::Trusted(quiet)),
    );
    let mut svc = Service::with_devices(vec![Box::new(gpu.clone())], opts, CompatMatrix::default());
    assert_eq!(gpu.tuning_state().unwrap().core_offset, Some(MhzOffset(50)));
    assert_eq!(startup_state(&mut svc), applied("quiet", true));
    assert_eq!(
        status_policy(&mut svc).policy_caps.unwrap(),
        PolicyCaps {
            max_power_percent: Some(95.0),
            max_core_offset_mhz: None,
            max_memory_offset_mhz: Some(400)
        }
    );
}

#[test]
fn status_says_when_a_policy_cap_refused_part_of_the_startup_profile() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let config =
        ServiceConfig::from_toml("schema = 1\nallow_unverified = true\nmax_core_offset_mhz = 100\n").unwrap();
    let oc = profile_named("oc", "[clocks]\ncore_offset_mhz = 150\nmemory_offset_mhz = 300\n");
    let opts = ServiceOptions::from_config(
        dir.path().to_path_buf(),
        config::Loaded::Trusted(config).into_startup().0,
        Some(StartupProfile::Trusted(oc)),
    );
    let mut svc = Service::with_devices(vec![Box::new(gpu.clone())], opts, CompatMatrix::default());
    assert_eq!(gpu.tuning_state().unwrap().memory_offset, Some(MhzOffset(300)));
    assert_eq!(startup_state(&mut svc), applied("oc", false));
}

#[test]
fn status_says_the_startup_profile_is_pending_until_a_gpu_is_found() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let (source, polled) = slow_driver(1, &gpu);
    let mut cfg = options(dir.path());
    cfg.startup_profile =
        Some(StartupProfile::Trusted(profile_named("oc", "[clocks]\ncore_offset_mhz = 100\n")));
    let mut svc = Service::new(source, cfg, CompatMatrix::default());
    assert_eq!(startup_state(&mut svc), StartupProfileStatus::Pending { name: "oc".into() });

    svc.tick(sol_service::RETRY_FIRST);
    assert_eq!(polls(&polled), 2);
    assert_eq!(startup_state(&mut svc), applied("oc", true));
}

#[test]
fn status_says_the_startup_profile_was_skipped_when_no_gpu_is_found() {
    let dir = tempfile::tempdir().unwrap();
    let source = || Opened { devices: Vec::new(), statuses: vec![backend(BackendState::NotPresent)] };
    let mut cfg = options(dir.path());
    cfg.startup_profile =
        Some(StartupProfile::Trusted(profile_named("oc", "[clocks]\ncore_offset_mhz = 100\n")));
    let mut svc = Service::new(source, cfg, CompatMatrix::default());
    let (name, cause, _) = skipped(&mut svc);
    assert_eq!((name.as_str(), cause), ("oc", SkipCause::NoGpu));
}

#[test]
fn status_says_a_tripped_crash_guard_skipped_the_startup_profile() {
    let dir = tempfile::tempdir().unwrap();
    let oc = profile_named("oc", "[clocks]\ncore_offset_mhz = 150\n");
    let boot = |dir: &Path| {
        let mut cfg = options(dir);
        cfg.startup_profile = Some(StartupProfile::Trusted(oc.clone()));
        let gpu = SimulatedGpu::new(SimConfig::default());
        (Service::with_devices(vec![Box::new(gpu.clone())], cfg, CompatMatrix::default()), gpu)
    };
    // The first boot applies it, then the PC "crashes" inside the stability window.
    drop(boot(dir.path()));

    let (mut svc, gpu) = boot(dir.path());
    assert_eq!(gpu.tuning_state().unwrap().core_offset, Some(MhzOffset(0)));
    let (name, cause, reason) = skipped(&mut svc);
    assert_eq!((name.as_str(), cause), ("oc", SkipCause::CrashGuard));
    assert!(reason.contains("sol guard clear"), "{reason}");

    // Once the guard is cleared and the profile applied again, status says so.
    assert!(matches!(svc.handle(Request::GuardClear), Response::Ok { .. }));
    svc.startup().unwrap();
    assert_eq!(startup_state(&mut svc), applied("oc", true));
}

#[test]
fn status_says_why_the_startup_profile_was_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let mut cfg = options(dir.path());
    let why = "startup-profile.toml: non-administrators can change it (BUILTIN\\Users)";
    cfg.startup_profile =
        Some(StartupProfile::Rejected { cause: RejectCause::Untrusted, reason: why.into() });
    let mut svc = Service::with_devices(vec![Box::new(gpu.clone())], cfg, CompatMatrix::default());
    assert_eq!(
        startup_state(&mut svc),
        StartupProfileStatus::Rejected { cause: RejectCause::Untrusted, reason: why.into() }
    );
}

/// What `status` says the next start applies.
fn next_start(svc: &mut Service) -> Option<NextStartupProfile> {
    match svc.handle(Request::Status) {
        Response::Status { next_startup_profile, .. } => next_startup_profile,
        other => panic!("expected Status, got {other:?}"),
    }
}

/// An installed service's state folder, with the profile files an administrator stages from.
struct Installed {
    dir: tempfile::TempDir,
    state: std::path::PathBuf,
}

impl Installed {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("SpeedOfLight");
        std::fs::create_dir(&state).unwrap();
        Installed { dir, state }
    }

    /// What `set-startup-profile <file>` stores, for a profile named `name`. Staging locks the
    /// state folder, which an unelevated test can't write to again: stage once per test.
    fn set(&self, name: &str) {
        let file = self.dir.path().join(format!("{name}.toml"));
        std::fs::write(&file, profile_text(name)).unwrap();
        startup_profile::stage(&self.state, Change::Set(&file), false).unwrap();
    }

    /// A startup profile named `name` stored before the test, as `install` leaves it.
    fn installed_with(name: &str) -> Self {
        let installed = Installed::new();
        std::fs::write(installed.state.join(STARTUP_PROFILE_FILE), profile_text(name)).unwrap();
        installed
    }

    /// What `set-startup-profile --clear` does.
    fn clear(&self) {
        startup_profile::stage(&self.state, Change::Clear, false).unwrap();
    }

    /// A running installed service, started with what is stored now, as `winsvc` starts it.
    fn start(&self, gpu: &SimulatedGpu) -> Service {
        let stored = self.state.join(STARTUP_PROFILE_FILE);
        let mut opts = options(&self.state);
        opts.startup_profile = load_stored(&stored);
        Service::with_devices(vec![Box::new(gpu.clone())], opts, CompatMatrix::default())
            .with_stored_startup_profile(move || load_stored(&stored))
    }
}

fn profile_text(name: &str) -> String {
    format!("schema = 1\nname = \"{name}\"\n")
}

/// [`host::stored_startup_profile`] without its administrator-owned check, which a test's own
/// files can't pass.
fn load_stored(path: &Path) -> Option<StartupProfile> {
    path.exists().then(|| host::load_startup_profile(path, false))
}

#[test]
fn status_shows_a_startup_profile_set_while_the_service_runs_before_its_next_start() {
    let installed = Installed::new();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let mut svc = installed.start(&gpu);
    assert_eq!(next_start(&mut svc), Some(NextStartupProfile::None));

    installed.set("every");
    assert_eq!(next_start(&mut svc), Some(NextStartupProfile::Set { name: "every".into() }));
    // This start is what it was: nothing was applied.
    assert_eq!(startup_state(&mut svc), StartupProfileStatus::None);
}

#[test]
fn status_shows_a_startup_profile_cleared_while_the_service_runs_before_its_next_start() {
    let installed = Installed::installed_with("every");
    let gpu = SimulatedGpu::new(SimConfig::default());
    let mut svc = installed.start(&gpu);
    assert_eq!(startup_state(&mut svc), applied("every", true));
    assert_eq!(next_start(&mut svc), Some(NextStartupProfile::Set { name: "every".into() }));

    installed.clear();
    assert_eq!(next_start(&mut svc), Some(NextStartupProfile::None));
    assert_eq!(startup_state(&mut svc), applied("every", true));
}

#[test]
fn status_says_a_stored_startup_profile_that_wont_be_used_at_the_next_start() {
    let installed = Installed::new();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let mut svc = installed.start(&gpu);
    std::fs::write(installed.state.join(STARTUP_PROFILE_FILE), "schema = 1\n").unwrap();
    assert!(
        matches!(
            next_start(&mut svc),
            Some(NextStartupProfile::Rejected { cause: RejectCause::Invalid, .. })
        ),
        "{:?}",
        next_start(&mut svc)
    );
}

#[test]
fn the_installed_service_reads_its_stored_startup_profile_only_when_administrators_own_it() {
    let installed = Installed::new();
    let stored = installed.state.join(STARTUP_PROFILE_FILE);
    assert!(host::stored_startup_profile(&stored).is_none(), "nothing stored, nothing to load");

    // A valid profile in a file this (unelevated) test created, which its owner, not only
    // administrators, can change: the installed service must not trust it, at start or for the
    // next start's report.
    std::fs::write(&stored, profile_text("every")).unwrap();
    assert!(
        matches!(
            host::stored_startup_profile(&stored),
            Some(StartupProfile::Rejected { cause: RejectCause::Untrusted, .. })
        ),
        "{:?}",
        host::stored_startup_profile(&stored)
    );
}

#[test]
fn a_console_session_says_nothing_about_its_next_start() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let mut cfg = options(dir.path());
    cfg.startup_profile = Some(StartupProfile::Trusted(profile_named("every", "")));
    let mut svc = Service::with_devices(vec![Box::new(gpu.clone())], cfg, CompatMatrix::default());
    assert_eq!(next_start(&mut svc), None);
}

#[test]
fn status_says_the_startup_profile_was_skipped_while_writes_are_blocked() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let mut cfg = options(dir.path());
    cfg.policy_inputs = ConfigOrigin::Rejected(RejectCause::Invalid).into();
    cfg.startup_profile =
        Some(StartupProfile::Trusted(profile_named("oc", "[clocks]\ncore_offset_mhz = 100\n")));
    let mut svc = Service::with_devices(vec![Box::new(gpu.clone())], cfg, CompatMatrix::default());
    let (name, cause, reason) = skipped(&mut svc);
    assert_eq!((name.as_str(), cause), ("oc", SkipCause::WritesBlocked));
    assert!(reason.contains("invalid") && !reason.contains("tick_ms"), "{reason}");
}

#[test]
fn blocked_writes_are_the_skip_cause_even_when_the_crash_guard_also_tripped() {
    // Clearing the guard alone wouldn't let the profile apply, so the config is what to fix first.
    let dir = tempfile::tempdir().unwrap();
    let oc = profile_named("oc", "[clocks]\ncore_offset_mhz = 150\n");
    let boot = |dir: &Path, origin: ConfigOrigin| {
        let mut cfg = options(dir);
        cfg.startup_profile = Some(StartupProfile::Trusted(oc.clone()));
        cfg.policy_inputs = origin.into();
        let gpu = SimulatedGpu::new(SimConfig::default());
        Service::with_devices(vec![Box::new(gpu)], cfg, CompatMatrix::default())
    };
    // The first boot applies it, then the PC "crashes" inside the stability window.
    drop(boot(dir.path(), ConfigOrigin::Defaults));

    let mut svc = boot(dir.path(), ConfigOrigin::Rejected(RejectCause::Invalid));
    assert!(svc.tripped().is_some());
    let (_, cause, reason) = skipped(&mut svc);
    assert_eq!(cause, SkipCause::WritesBlocked);
    assert!(reason.contains("invalid") && !reason.contains("tick_ms"), "{reason}");
    assert!(matches!(svc.handle(Request::GuardClear), Response::Ok { .. }));
    assert!(svc.tripped().is_none());
    assert_eq!(svc.startup().unwrap_err(), reason);
    assert_eq!(svc.write_policy().unverified, UnverifiedRule::Blocked);
}

#[test]
fn status_says_a_startup_profile_that_matched_no_gpu_was_not_all_applied() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = SimulatedGpu::new(SimConfig::default());
    let mut cfg = options(dir.path());
    let elsewhere = "[target]\nname_contains = \"4090\"\n[clocks]\ncore_offset_mhz = 100\n";
    cfg.startup_profile = Some(StartupProfile::Trusted(profile_named("4090 oc", elsewhere)));
    let mut svc = Service::with_devices(vec![Box::new(gpu.clone())], cfg, CompatMatrix::default());
    assert_eq!(gpu.tuning_state().unwrap().core_offset, Some(MhzOffset(0)));
    assert_eq!(startup_state(&mut svc), applied("4090 oc", false));
}

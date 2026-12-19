//! Regressions that replay recorded GPU evidence through the service: discovery through its own
//! device source, then elapsed ticks (#148). `tests/fixtures/recordings/README.md` records each
//! fixture's provenance. Replay answers in virtual time and never sleeps.
#![allow(clippy::unwrap_used, clippy::panic)]

use sol_core::compat::CompatMatrix;
use sol_core::profile::FanSetting;
use sol_core::recording::replay::{Call, Gpu, Operation, Replay, Script};
use sol_core::recording::{Origin, Recording};
use sol_core::sim::{SimConfig, SimulatedGpu};
use sol_core::tuner::SafetyPolicy;
use sol_core::{BackendError, DeviceId, DeviceInfo, GpuDevice, Percent, Vendor};
use sol_ipc::{BackendState, DeviceStatus, FanModeView, Request, Response};
use sol_service::backends::Opened;
use sol_service::{RETRY_FIRST, Service, ServiceOptions};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/recordings")
}

/// A one-GPU fixture's script, checked as `sol recording validate` would check it.
fn fixture(name: &str) -> (Script, Gpu) {
    let recording = Recording::from_json(&std::fs::read(fixtures().join(name)).unwrap()).unwrap();
    let mut scripts = recording.scripts().unwrap();
    assert_eq!(scripts.len(), 1, "{name} has one backend");
    let script = scripts.remove(0).script;
    let gpus = script.gpus();
    assert_eq!(gpus.len(), 1, "{name} has one GPU");
    (script, gpus[0])
}

/// Where each recorded `call` sits among the GPU's operations, in order.
fn positions(script: &Script, gpu: Gpu, call: Call) -> Vec<usize> {
    let observed = script.observed(gpu).unwrap();
    observed.iter().enumerate().filter(|(_, o)| o.value.call() == call).map(|(i, _)| i).collect()
}

fn options(dir: &Path) -> ServiceOptions {
    ServiceOptions {
        state_dir: dir.to_path_buf(),
        policy: SafetyPolicy { allow_unverified: true, ..SafetyPolicy::default() },
        startup_profile: None,
        stability_window: Duration::from_secs(3600),
        config_rejected: None,
    }
}

/// The service's device source over a replayed backend: each poll is one recorded discovery,
/// read the way the service reads every backend.
fn service(dir: &Path, replay: &Replay) -> Service {
    let replay = replay.clone();
    let source = move || {
        let mut opened = Opened::default();
        opened.add("replay", Ok(Box::new(replay.backend())));
        opened
    };
    Service::new(source, options(dir), CompatMatrix::default())
}

fn status(svc: &mut Service) -> (Vec<DeviceStatus>, Vec<sol_ipc::BackendStatus>) {
    match svc.handle(Request::Status) {
        Response::Status { devices, backends, .. } => (devices, backends),
        other => panic!("expected Status, got {other:?}"),
    }
}

fn fan_mode(svc: &mut Service) -> FanModeView {
    status(svc).0[0].fan_mode.clone()
}

/// `temperature-sensor-lost.json`: four readings with a temperature, then three without. The
/// writes are synthetic: the startup takeover's `set_fans_auto`, the curve's one duty, and the
/// handback. Each sits where the service makes it, so a write early, late or missing diverges.
#[test]
fn a_fan_curve_hands_the_fans_back_to_firmware_once_the_sensor_stays_silent() {
    let (mut script, gpu) = fixture("temperature-sensor-lost.json");
    script.leave_out(Call::TuningState).unwrap();
    script.leave_out(Call::FanTargets).unwrap();
    let telemetry = positions(&script, gpu, Call::Telemetry);
    assert_eq!(telemetry.len(), 7);
    let last = script.observed(gpu).unwrap().len();
    let starts: Vec<Duration> = telemetry.iter().map(|&i| script.observed(gpu).unwrap()[i].start).collect();
    let ms = Duration::from_millis;
    script.synthesize(gpu, telemetry[0], ms(1), Operation::SetFansAuto(Ok(()))).unwrap();
    script
        .synthesize(gpu, telemetry[1], ms(1), Operation::SetFanDuty(Percent::clamped(50.0), Ok(())))
        .unwrap();
    script.synthesize(gpu, last, ms(1), Operation::SetFansAuto(Ok(()))).unwrap();
    let replay = Replay::new(script);
    let dir = tempfile::tempdir().unwrap();
    let mut svc = service(dir.path(), &replay);

    let curve = FanSetting::Curve { points: vec![(20.0, 50.0), (90.0, 50.0)], tuning: Default::default() };
    let applied = svc.handle(Request::SetFan { device: None, setting: curve, allow_unverified: false });
    assert!(matches!(&applied, Response::Applied { reports } if reports[0].all_applied()), "{applied:?}");
    // Tick when the recorder sampled, so the service sees the recording's elapsed time.
    let mut previous = starts[0];
    for (n, &start) in starts.iter().enumerate() {
        svc.tick(start - previous);
        previous = start;
        let mode = fan_mode(&mut svc);
        if n < 6 {
            // A sensor silent for one or two readings keeps the last duty.
            let duty = Some(Percent::clamped(50.0));
            assert_eq!(mode, FanModeView::Curve { last_duty: duty }, "after reading {n}");
        } else {
            assert_eq!(mode, FanModeView::Firmware, "after reading {n}");
        }
    }
    let notices = status(&mut svc).0[0].notices.clone();
    let handback = "fan curve: temperature sensor unavailable; fans returned to firmware control";
    assert!(notices.iter().any(|n| n == handback), "{notices:?}");
    replay.finish().unwrap();
}

/// Scripted, not recorded (the recorder discovers once): the driver takes 3 s to say it's
/// still loading, then finds the GPU. The service waits its backoff in virtual time, polls
/// again, adopts the GPU and reads it. The capabilities and telemetry are a simulated GPU's,
/// and the startup takeover's `set_fans_auto` is synthetic.
#[test]
fn the_service_retries_a_slow_driver_after_its_backoff_and_adopts_the_gpu() {
    let sim = SimulatedGpu::new(SimConfig::default());
    let info = DeviceInfo {
        id: DeviceId("gpu:a".into()),
        vendor: Vendor::Nvidia,
        name: "NVIDIA GeForce RTX 3080".into(),
        architecture: Some("Ampere".into()),
        driver_version: Some("566.36".into()),
        vbios_version: None,
        pci_bus_id: None,
    };
    let (s, ms) = (Duration::from_secs, Duration::from_millis);
    let mut script = Script::default();
    let gpu = script.add_device(info).unwrap();
    let loading = BackendError::NotReady("the driver is still loading".into());
    script.discover(s(0), s(3), Err(loading)).unwrap();
    script.discover(s(5), ms(20), Ok(vec![gpu])).unwrap();
    script.observe(gpu, s(5) + ms(30), ms(5), Operation::Capabilities(sim.capabilities())).unwrap();
    script.observe(gpu, s(5) + ms(50), ms(5), Operation::Telemetry(sim.telemetry())).unwrap();
    script.synthesize(gpu, 1, ms(1), Operation::SetFansAuto(Ok(()))).unwrap();
    let replay = Replay::new(script);
    let dir = tempfile::tempdir().unwrap();
    let wall = Instant::now();

    let mut svc = service(dir.path(), &replay);
    assert_eq!(replay.now(), s(3), "the slow answer took its recorded time");
    let (devices, backends) = status(&mut svc);
    assert!(devices.is_empty());
    assert_eq!(backends[0].status, BackendState::NotReady);

    // Within the backoff, the driver isn't asked again.
    svc.tick(RETRY_FIRST - ms(1));
    assert_eq!(replay.events().len(), 1);
    svc.tick(ms(1));
    let (devices, backends) = status(&mut svc);
    assert_eq!(backends[0].status, BackendState::Ok);
    assert_eq!(devices.len(), 1);
    assert!(devices[0].capabilities.is_some() && devices[0].telemetry.is_some());
    replay.finish().unwrap();
    assert!(wall.elapsed() < s(1), "replay never sleeps for recorded latency");
}

/// Every committed fixture is a valid recording, listed in the README with its provenance,
/// marked there as simulated exactly when it is, and replayed by the test the README names.
#[test]
fn every_fixture_is_valid_and_listed_with_its_provenance() {
    let readme = std::fs::read_to_string(fixtures().join("README.md")).unwrap();
    let tests = include_str!("regressions.rs");
    let mut listed = 0;
    for entry in std::fs::read_dir(fixtures()).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let name = path.file_name().unwrap().to_str().unwrap();
        let recording = Recording::from_json(&std::fs::read(&path).unwrap()).unwrap();
        let row = readme.lines().find(|l| l.starts_with(&format!("| `{name}` |"))).unwrap_or_else(|| {
            panic!("{name} has no row in the fixtures README");
        });
        let simulated = recording.summary().origin == Origin::Simulated;
        assert_eq!(row.contains("| simulated |"), simulated, "{name}: the README's hardware column");
        let test = row.rsplit('`').nth(1).unwrap();
        assert!(tests.contains(&format!("fn {test}()")), "{name}: no test {test} in regressions.rs");
        listed += 1;
    }
    let rows = readme.lines().filter(|l| l.starts_with("| `") && l.contains(".json` |")).count();
    assert_eq!(rows, listed, "every README row names a fixture that exists");
    assert!(listed > 0);
}

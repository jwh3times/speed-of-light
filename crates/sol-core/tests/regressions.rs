//! Regressions replayed from committed recording fixtures through the tuner (#148). Each test
//! names its fixture, and `tests/fixtures/recordings/README.md` records where the fixture came
//! from, what was added to it and what it protects. A fixture made on simulated GPUs is
//! evidence about Speed of Light's response, never about a driver: it can't support a
//! compatibility-matrix entry.
#![allow(clippy::unwrap_used, clippy::panic)]

use sol_core::recording::replay::{Call, Gpu, Operation, Replay, Script};
use sol_core::recording::{Origin, Recording};
use sol_core::tuner::{self, Action, Outcome};
use sol_core::{Backend, Milliwatts, Percent, Telemetry};
use std::path::{Path, PathBuf};
use std::time::Duration;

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

/// Where the `n`th (from 0) recorded `call` sits among the GPU's operations.
fn nth(script: &Script, gpu: Gpu, call: Call, n: usize) -> usize {
    let observed = script.observed(gpu).unwrap();
    let mut found = observed.iter().enumerate().filter(|(_, o)| o.value.call() == call);
    found.nth(n).map(|(i, _)| i).unwrap()
}

/// `ignored-power-limit.json`: the driver accepted a 250 W limit between two samples and kept
/// 320 W. The write itself is synthetic, since the recorder only reads.
#[test]
fn an_accepted_but_ignored_power_limit_is_reported_not_enforced() {
    let (mut script, gpu) = fixture("ignored-power-limit.json");
    script.leave_out(Call::Telemetry).unwrap();
    script.leave_out(Call::FanTargets).unwrap();
    let second = nth(&script, gpu, Call::TuningState, 1);
    let write = Operation::SetPowerLimit(Milliwatts(250_000), Ok(()));
    script.synthesize(gpu, second, Duration::from_millis(1), write).unwrap();
    let replay = Replay::new(script);
    let mut device = replay.backend().devices().unwrap().remove(0);

    device.capabilities().unwrap();
    assert_eq!(device.tuning_state().unwrap().power_limit, Some(Milliwatts(320_000)));
    let action = Action::SetPowerLimit { limit: Milliwatts(250_000) };
    let outcome = tuner::write_and_verify(device.as_mut(), &action);

    assert_eq!(outcome, Outcome::NotEnforced { expected: "250.0 W".into(), actual: "320.0 W".into() });
    replay.finish().unwrap();
}

/// `fan-spin-up.json`: fans told to run at 70 % report that target at once and are still at
/// 40 % a second later. The 70 % write is synthetic, placed before the second sample.
#[test]
fn a_fan_target_the_driver_reports_is_applied_while_the_fans_still_spin_up() {
    let (mut script, gpu) = fixture("fan-spin-up.json");
    // The evidence: a second after the write, the fans run well below the duty asked for.
    let later = nth(&script, gpu, Call::Telemetry, 1);
    let Operation::Telemetry(Ok(Telemetry { fans, .. })) = &script.observed(gpu).unwrap()[later].value else {
        panic!("the second sample's telemetry is a reading");
    };
    assert!(!fans.is_empty() && fans.iter().all(|f| f.duty.is_some_and(|d| d.get() <= 40.0)), "{fans:?}");

    script.leave_out(Call::Telemetry).unwrap();
    script.leave_out(Call::TuningState).unwrap();
    let write = Operation::SetFanDuty(Percent::clamped(70.0), Ok(()));
    script.synthesize(gpu, later, Duration::from_millis(1), write).unwrap();
    let replay = Replay::new(script);
    let mut device = replay.backend().devices().unwrap().remove(0);

    device.capabilities().unwrap();
    assert_eq!(device.fan_targets().unwrap(), vec![Some(Percent::clamped(30.0)); 2]);
    let outcome =
        tuner::write_and_verify(device.as_mut(), &Action::SetFanDuty { duty: Percent::clamped(70.0) });

    assert_eq!(outcome, Outcome::Applied);
    replay.finish().unwrap();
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

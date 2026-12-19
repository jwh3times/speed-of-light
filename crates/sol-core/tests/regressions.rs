//! Regressions replayed from committed recording fixtures through the tuner (#148). Each test
//! names its fixture, and `tests/fixtures/recordings/README.md` records where the fixture came
//! from, the synthetic responses its test adds and what it protects. A fixture made on simulated
//! GPUs is evidence about Speed of Light's response, never about a driver: it can't support a
//! compatibility-matrix entry.
#![allow(clippy::unwrap_used, clippy::panic)]

#[path = "common/fixtures.rs"]
mod fixtures;

use sol_core::recording::replay::{Call, Gpu, Operation, Replay, Script};
use sol_core::tuner::{self, Action, Outcome};
use sol_core::{Backend, Milliwatts, Percent, Telemetry};
use std::path::Path;
use std::time::Duration;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/recordings");

fn fixture(name: &str) -> (Script, Gpu) {
    fixtures::fixture(Path::new(FIXTURES), name)
}

/// `ignored-power-limit.json`: the driver accepted a 250 W limit between two samples and kept
/// 320 W. The write itself is a synthetic response, since the recorder only reads.
#[test]
fn an_accepted_but_ignored_power_limit_is_reported_not_enforced() {
    let (mut script, gpu) = fixture("ignored-power-limit.json");
    script.leave_out(Call::Telemetry).unwrap();
    script.leave_out(Call::FanTargets).unwrap();
    let second = fixtures::positions(&script, gpu, Call::TuningState)[1];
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

/// `fan-spin-up.json`: fans told to run at 70 % report that target at once and are still near
/// 30 % at the next sample, a quarter of a second later. The 70 % write is a synthetic response,
/// placed before that sample.
#[test]
fn a_fan_target_the_driver_reports_is_applied_while_the_fans_still_spin_up() {
    let (mut script, gpu) = fixture("fan-spin-up.json");
    // The evidence: after the write, the fans run far below the duty asked for.
    let later = fixtures::positions(&script, gpu, Call::Telemetry)[1];
    let Operation::Telemetry(Ok(Telemetry { fans, .. })) = &script.observed(gpu).unwrap()[later].value else {
        panic!("the second sample's telemetry is a reading");
    };
    assert!(!fans.is_empty() && fans.iter().all(|f| f.duty.is_some_and(|d| d.get() < 35.0)), "{fans:?}");

    // Left out, the speed can't be read at all: a tuner that verified by it would diverge.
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

#[test]
fn every_fixture_is_valid_and_listed_with_its_provenance() {
    fixtures::check_index(Path::new(FIXTURES), include_str!("regressions.rs"));
}

//! Ordered replay of recorded GPU operations under virtual time (ADR 0008).
#![allow(clippy::unwrap_used)]

use sol_core::recording::replay::{
    Call, Expected, Gpu, Operation, Position, Replay, ReplayError, Script, ScriptError, Track,
};
use sol_core::tuner::{self, Action, Outcome};
use sol_core::{
    Backend, BackendError, Celsius, DeviceError, DeviceId, DeviceInfo, FanReading, GpuDevice, Milliwatts,
    Percent, Telemetry, TuningState, Vendor,
};
use std::time::{Duration, Instant};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn info(id: &str) -> DeviceInfo {
    DeviceInfo {
        id: DeviceId(id.into()),
        vendor: Vendor::Nvidia,
        name: "NVIDIA GeForce RTX 3080".into(),
        architecture: Some("Ampere".into()),
        driver_version: Some("566.36".into()),
        vbios_version: Some("94.02.42.00.a9".into()),
        pci_bus_id: None,
    }
}

fn limit(watts: u32) -> Milliwatts {
    Milliwatts(watts * 1000)
}

fn reads_back(watts: u32) -> Operation {
    Operation::TuningState(Ok(TuningState { power_limit: Some(limit(watts)), ..Default::default() }))
}

/// Run `f`, which must diverge, and return what the panic said.
fn divergence(f: impl FnOnce()) -> String {
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_err();
    panic.downcast_ref::<String>().cloned().unwrap()
}

fn one_gpu(operations: Vec<Operation>) -> (Replay, Box<dyn GpuDevice>) {
    let mut script = Script::default();
    let gpu = script.add_device(info("gpu:a")).unwrap();
    script.discover(ms(0), ms(1), Ok(vec![gpu])).unwrap();
    for (i, operation) in (1..).zip(operations) {
        script.observe(gpu, ms(10 * i), ms(1), operation).unwrap();
    }
    let replay = Replay::new(script);
    let device = replay.backend().devices().unwrap().remove(0);
    (replay, device)
}

#[test]
fn a_write_with_other_arguments_fails_with_the_device_index_and_both_calls() {
    let (replay, mut gpu) =
        one_gpu(vec![reads_back(320), Operation::SetPowerLimit(limit(250), Ok(())), reads_back(320)]);
    gpu.tuning_state().unwrap();

    let message = divergence(|| drop(gpu.set_power_limit(Milliwatts(250_001))));

    let expected = ReplayError::Unexpected {
        track: Track::Device(DeviceId("gpu:a".into())),
        position: Position::Observed(1),
        expected: Expected::Call(Call::SetPowerLimit(limit(250))),
        actual: Call::SetPowerLimit(Milliwatts(250_001)),
    };
    assert_eq!(
        message,
        "replay diverged on gpu:a at operation 1: expected set_power_limit(250000 mW), \
         got set_power_limit(250001 mW)"
    );
    assert_eq!(replay.finish(), Err(expected.clone()));
    // Nothing after a divergence is answered, so the code under test can't carry on past it.
    divergence(|| drop(gpu.set_power_limit(limit(250))));
    assert_eq!(replay.finish(), Err(expected));
}

#[test]
fn a_call_the_recording_does_not_answer_is_never_invented() {
    let (replay, gpu) = one_gpu(vec![Operation::Telemetry(Err(DeviceError::Lost))]);

    let message = divergence(|| drop(gpu.fan_targets()));
    assert_eq!(message, "replay diverged on gpu:a at operation 0: expected telemetry(), got fan_targets()");

    let (replay_after, gpu) = one_gpu(vec![Operation::Telemetry(Err(DeviceError::Lost))]);
    assert_eq!(gpu.telemetry(), Err(DeviceError::Lost));
    let message = divergence(|| drop(gpu.telemetry()));
    assert_eq!(message, "replay diverged on gpu:a at operation 1: expected no further call, got telemetry()");
    let expected = |index, actual| {
        Err(ReplayError::Unexpected {
            track: Track::Device(DeviceId("gpu:a".into())),
            position: Position::Observed(index),
            expected: if index == 0 { Expected::Call(Call::Telemetry) } else { Expected::Nothing },
            actual,
        })
    };
    assert_eq!(replay.finish(), expected(0, Call::FanTargets));
    assert_eq!(replay_after.finish(), expected(1, Call::Telemetry));
}

#[test]
fn dropping_a_replay_with_calls_left_fails_even_without_finish() {
    let message = divergence(|| {
        let (_replay, _gpu) = one_gpu(vec![Operation::SetFansAuto(Ok(()))]);
    });
    assert_eq!(message, "gpu:a left 1 call(s) unused from operation 0, starting with set_fans_auto()");
    // Every call made, or the leftovers already read through `finish`: nothing more to say.
    let (_replay, mut gpu) = one_gpu(vec![Operation::SetFansAuto(Ok(()))]);
    gpu.set_fans_auto().unwrap();
    let (replay, _gpu) = one_gpu(vec![Operation::SetFansAuto(Ok(()))]);
    assert!(replay.finish().is_err());
}

#[test]
fn a_test_failing_before_finish_reports_its_own_failure() {
    // A second panic while unwinding would abort the test binary instead.
    let message = divergence(|| {
        let (_replay, _gpu) = one_gpu(vec![Operation::SetFansAuto(Ok(()))]);
        panic!("{}", "the assertion that failed first");
    });
    assert_eq!(message, "the assertion that failed first");
}

#[test]
fn a_script_rejects_a_gpu_identity_it_already_holds() {
    let mut script = Script::default();
    let gpu = script.add_device(info("gpu:a")).unwrap();
    assert_eq!(script.add_device(info("gpu:a")), Err(ScriptError::DuplicateDevice(DeviceId("gpu:a".into()))));
    assert_eq!(script.discover(ms(0), ms(1), Ok(vec![gpu, gpu])), Err(ScriptError::DiscoveredTwice(gpu)));
}

#[test]
fn a_skipped_restore_fails_the_replay() {
    let (replay, mut gpu) = one_gpu(vec![
        Operation::SetFanDuty(Percent::new(80.0).unwrap(), Ok(())),
        Operation::FanTargets(Ok(vec![Some(Percent::new(80.0).unwrap())])),
        Operation::SetFansAuto(Ok(())),
    ]);
    let duty = Action::SetFanDuty { duty: Percent::new(80.0).unwrap() };
    assert_eq!(tuner::write_and_verify(gpu.as_mut(), &duty), Outcome::Applied);

    let unused = replay.finish().unwrap_err();
    assert_eq!(
        unused,
        ReplayError::Unused {
            track: Track::Device(DeviceId("gpu:a".into())),
            position: Position::Observed(2),
            expected: Call::SetFansAuto,
            remaining: 1,
        }
    );
    assert_eq!(
        unused.to_string(),
        "gpu:a left 1 call(s) unused from operation 2, starting with set_fans_auto()"
    );
    gpu.set_fans_auto().unwrap();
    replay.finish().unwrap();
}

#[test]
fn independent_gpus_may_be_polled_in_another_order_but_each_keeps_its_own() {
    let mut script = Script::default();
    let a = script.add_device(info("gpu:a")).unwrap();
    let b = script.add_device(info("gpu:b")).unwrap();
    script.discover(ms(0), ms(1), Ok(vec![a, b])).unwrap();
    let hot =
        |temp| Operation::Telemetry(Ok(Telemetry { gpu_temp: Some(Celsius(temp)), ..Default::default() }));
    // Recorded a, b, a, b.
    script.observe(a, ms(10), ms(1), hot(60.0)).unwrap();
    script.observe(b, ms(11), ms(1), hot(40.0)).unwrap();
    script.observe(a, ms(20), ms(1), hot(61.0)).unwrap();
    script.observe(b, ms(21), ms(1), Operation::TuningState(Err(DeviceError::NotSupported))).unwrap();
    let replay = Replay::new(script);
    let devices = replay.backend().devices().unwrap();
    let (gpu_a, gpu_b) = (&devices[0], &devices[1]);

    // Polled b, b, a, a.
    let temp = |t: Telemetry| t.gpu_temp.unwrap().0;
    assert_eq!(temp(gpu_b.telemetry().unwrap()), 40.0);
    assert_eq!(gpu_b.tuning_state(), Err(DeviceError::NotSupported));
    assert_eq!(temp(gpu_a.telemetry().unwrap()), 60.0);
    assert_eq!(temp(gpu_a.telemetry().unwrap()), 61.0);
    replay.finish().unwrap();
}

#[test]
fn discovery_replays_its_typed_errors_and_a_returning_gpu_continues_its_sequence() {
    let mut script = Script::default();
    let gpu = script.add_device(info("gpu:a")).unwrap();
    script.discover(ms(0), ms(1), Err(BackendError::NotReady("redacted".into()))).unwrap();
    script.discover(ms(2_000), ms(1), Ok(vec![gpu])).unwrap();
    script.observe(gpu, ms(3_000), ms(1), Operation::Telemetry(Err(DeviceError::Lost))).unwrap();
    script.discover(ms(5_000), ms(1), Ok(vec![])).unwrap();
    script.discover(ms(9_000), ms(1), Ok(vec![gpu])).unwrap();
    script.observe(gpu, ms(10_000), ms(1), Operation::Telemetry(Ok(Telemetry::default()))).unwrap();
    let replay = Replay::new(script);
    let mut backend = replay.backend();

    assert!(matches!(backend.devices(), Err(BackendError::NotReady(_))));
    let first = backend.devices().unwrap();
    assert_eq!(first[0].telemetry(), Err(DeviceError::Lost));
    assert!(backend.devices().unwrap().is_empty());
    let again = backend.devices().unwrap();
    assert_eq!(again[0].info().id, first[0].info().id);
    assert_eq!(again[0].telemetry(), Ok(Telemetry::default()));
    let message = divergence(|| drop(backend.devices()));
    assert_eq!(
        message,
        "replay diverged on discovery at operation 4: expected no further call, got devices()"
    );
}

#[test]
fn virtual_time_tells_a_slow_call_from_a_polling_gap_without_sleeping() {
    let mut script = Script::default();
    let gpu = script.add_device(info("gpu:a")).unwrap();
    script.discover(ms(0), ms(2), Ok(vec![gpu])).unwrap();
    let ok = || Operation::Telemetry(Ok(Telemetry::default()));
    script.observe(gpu, ms(1_000), ms(5), ok()).unwrap();
    // The driver stalled for three seconds on this poll.
    script.observe(gpu, ms(2_000), ms(3_000), ok()).unwrap();
    script.observe(gpu, ms(6_000), ms(4), ok()).unwrap();
    let replay = Replay::new(script);
    let wall = Instant::now();

    assert_eq!(replay.now(), Duration::ZERO);
    let devices = replay.backend().devices().unwrap();
    assert_eq!(replay.now(), ms(2));
    for _ in 0..3 {
        devices[0].telemetry().unwrap();
    }

    assert_eq!(replay.now(), ms(6_004));
    let timings: Vec<_> = replay.events().iter().map(|e| (e.call, e.waited, e.took)).collect();
    assert_eq!(
        timings,
        [
            (Call::Discovery, ms(0), ms(2)),
            (Call::Telemetry, ms(998), ms(5)),
            (Call::Telemetry, ms(995), ms(3_000)),
            (Call::Telemetry, ms(1_000), ms(4)),
        ]
    );
    assert!(wall.elapsed() < Duration::from_secs(1), "replay slept for {:?}", wall.elapsed());
    replay.finish().unwrap();
}

#[test]
fn a_gpu_polled_after_its_recorded_start_keeps_the_recorded_latency() {
    let mut script = Script::default();
    let a = script.add_device(info("gpu:a")).unwrap();
    let b = script.add_device(info("gpu:b")).unwrap();
    script.discover(ms(0), ms(1), Ok(vec![a, b])).unwrap();
    script.observe(a, ms(10), ms(100), Operation::Telemetry(Ok(Telemetry::default()))).unwrap();
    script.observe(b, ms(500), ms(20), Operation::Telemetry(Ok(Telemetry::default()))).unwrap();
    let replay = Replay::new(script);
    let devices = replay.backend().devices().unwrap();

    // b first: time reaches 520 ms. a's recorded start has passed, so it starts now.
    devices[1].telemetry().unwrap();
    devices[0].telemetry().unwrap();

    assert_eq!(replay.now(), ms(620));
    let last = replay.events().pop().unwrap();
    assert_eq!(
        (last.track, last.waited, last.took),
        (Track::Device(DeviceId("gpu:a".into())), ms(0), ms(100))
    );
}

#[test]
fn a_script_rejects_overlapping_calls_on_one_track_and_unknown_gpus() {
    let mut script = Script::default();
    let a = script.add_device(info("gpu:a")).unwrap();
    let b = script.add_device(info("gpu:b")).unwrap();
    let read = || Operation::Telemetry(Ok(Telemetry::default()));
    script.observe(a, ms(10), ms(5), read()).unwrap();
    // Another GPU may overlap; the same one can't start before its last call ended.
    script.observe(b, ms(12), ms(1), read()).unwrap();
    assert_eq!(
        script.observe(a, ms(14), ms(1), read()),
        Err(ScriptError::Overlap { track: Track::Device(DeviceId("gpu:a".into())), index: 1 })
    );
    script.observe(a, ms(15), ms(1), read()).unwrap();
    assert_eq!(
        script.observe(a, Duration::MAX, ms(1), read()),
        Err(ScriptError::Overlap { track: Track::Device(DeviceId("gpu:a".into())), index: 2 })
    );
    script.discover(ms(0), ms(3), Ok(vec![a])).unwrap();
    assert_eq!(
        script.discover(ms(2), ms(1), Ok(vec![])),
        Err(ScriptError::Overlap { track: Track::Discovery, index: 1 })
    );

    let mut other = Script::default();
    other.add_device(info("gpu:x")).unwrap();
    let stranger = other.add_device(info("gpu:y")).unwrap();
    let mut one = Script::default();
    one.add_device(info("gpu:a")).unwrap();
    assert_eq!(one.observe(stranger, ms(0), ms(1), read()), Err(ScriptError::UnknownGpu(stranger)));
    assert_eq!(one.discover(ms(0), ms(1), Ok(vec![stranger])), Err(ScriptError::UnknownGpu(stranger)));
}

/// One GPU's fan test: a read, a fan write with its read-back, another read, then the restore.
fn fan_test(selection: Option<std::ops::Range<Duration>>) -> (Replay, Box<dyn GpuDevice>) {
    let duty = Percent::new(80.0).unwrap();
    let mut script = Script::default();
    let gpu = script.add_device(info("gpu:a")).unwrap();
    script.discover(ms(0), ms(1), Ok(vec![gpu])).unwrap();
    let read = || Operation::Telemetry(Ok(Telemetry::default()));
    script.observe(gpu, ms(100), ms(1), read()).unwrap();
    script.observe(gpu, ms(1_000), ms(2), Operation::SetFanDuty(duty, Ok(()))).unwrap();
    script.observe(gpu, ms(1_010), ms(1), Operation::FanTargets(Ok(vec![Some(duty)]))).unwrap();
    script.observe(gpu, ms(2_000), ms(1), read()).unwrap();
    script.observe(gpu, ms(3_000), ms(2), Operation::SetFansAuto(Ok(()))).unwrap();
    if let Some(range) = selection {
        script.select(range).unwrap();
    }
    let replay = Replay::new(script);
    let device = replay.backend().devices().unwrap().remove(0);
    (replay, device)
}

#[test]
fn a_selection_must_be_used_in_full_and_nothing_outside_it_is_answered() {
    let duty = Percent::new(80.0).unwrap();
    let selected = || fan_test(Some(ms(1_000)..ms(2_500)));

    // Everything the selection holds, and nothing else: the restore lies outside it.
    let (replay, mut gpu) = selected();
    assert_eq!(tuner::write_and_verify(gpu.as_mut(), &Action::SetFanDuty { duty }), Outcome::Applied);
    gpu.telemetry().unwrap();
    replay.finish().unwrap();
    assert_eq!(replay.events()[1].waited, ms(0), "the selection starts its clock at its start");
    let message = divergence(|| drop(gpu.set_fans_auto()));
    assert_eq!(
        message,
        "replay diverged on gpu:a at operation 4: expected the end of the selection, got set_fans_auto()"
    );

    // The read before the selection is not served.
    let (_, gpu) = selected();
    let message = divergence(|| drop(gpu.telemetry()));
    assert_eq!(
        message,
        "replay diverged on gpu:a at operation 1: expected set_fan_duty(80 %), got telemetry()"
    );

    // Stopping short of the selection's end fails.
    let (replay, mut gpu) = selected();
    gpu.set_fan_duty(duty).unwrap();
    gpu.fan_targets().unwrap();
    assert_eq!(
        replay.finish().unwrap_err().to_string(),
        "gpu:a left 1 call(s) unused from operation 3, starting with telemetry()"
    );

    // Without a selection the same calls leave the restore unused.
    let (replay, mut gpu) = fan_test(None);
    gpu.telemetry().unwrap();
    assert_eq!(tuner::write_and_verify(gpu.as_mut(), &Action::SetFanDuty { duty }), Outcome::Applied);
    gpu.telemetry().unwrap();
    assert!(matches!(replay.finish(), Err(ReplayError::Unused { expected: Call::SetFansAuto, .. })));
}

#[test]
fn a_selection_holds_the_calls_that_start_inside_it() {
    // From the fan write's start up to, not including, the restore's start.
    let (replay, mut gpu) = fan_test(Some(ms(1_000)..ms(3_000)));
    gpu.set_fan_duty(Percent::new(80.0).unwrap()).unwrap();
    gpu.fan_targets().unwrap();
    gpu.telemetry().unwrap();
    replay.finish().unwrap();
    // A call that starts inside it is held even when it ends past its end.
    let (replay, mut gpu) = fan_test(Some(ms(1_001)..ms(3_001)));
    gpu.fan_targets().unwrap();
    gpu.telemetry().unwrap();
    assert!(matches!(replay.finish(), Err(ReplayError::Unused { expected: Call::SetFansAuto, .. })));
    gpu.set_fans_auto().unwrap();
    replay.finish().unwrap();

    let mut script = Script::default();
    assert_eq!(script.select(ms(5)..ms(5)), Err(ScriptError::EmptySelection));
}

/// Recorded before the tuner read fan targets (#95): a fan write, then the fans still spinning up.
fn before_fan_targets() -> (Script, Gpu) {
    let mut script = Script::default();
    let gpu = script.add_device(info("gpu:a")).unwrap();
    script.discover(ms(0), ms(1), Ok(vec![gpu])).unwrap();
    let duty = Percent::new(80.0).unwrap();
    script.observe(gpu, ms(10), ms(2), Operation::SetFanDuty(duty, Ok(()))).unwrap();
    let spinning = FanReading { index: 0, duty: Percent::new(35.0).ok(), rpm: None };
    let sample = Telemetry { fans: vec![spinning], ..Default::default() };
    script.observe(gpu, ms(20), ms(1), Operation::Telemetry(Ok(sample))).unwrap();
    (script, gpu)
}

fn verify_fan_write(script: Script) -> (Replay, Outcome) {
    let replay = Replay::new(script);
    let mut gpu = replay.backend().devices().unwrap().remove(0);
    let duty = Action::SetFanDuty { duty: Percent::new(80.0).unwrap() };
    let outcome = tuner::write_and_verify(gpu.as_mut(), &duty);
    (replay, outcome)
}

#[test]
fn a_call_the_recording_never_saw_needs_an_explicit_synthetic_response() {
    let (script, gpu) = before_fan_targets();
    let message = divergence(|| drop(verify_fan_write(script.clone())));
    assert_eq!(message, "replay diverged on gpu:a at operation 1: expected telemetry(), got fan_targets()");

    let evidence = script.observed(gpu).unwrap().to_vec();
    let mut script = script;
    let unsupported = Operation::FanTargets(Err(DeviceError::NotSupported));
    script.synthesize(gpu, 1, ms(3), unsupported.clone()).unwrap();
    assert_eq!(script.observed(gpu).unwrap(), evidence, "the recorded evidence is unchanged");
    assert_eq!(
        script.synthesize(gpu, 3, ms(3), unsupported),
        Err(ScriptError::NoSuchOperation { track: Track::Device(DeviceId("gpu:a".into())), index: 3 })
    );

    let (replay, outcome) = verify_fan_write(script.clone());
    assert_eq!(
        outcome,
        Outcome::NotEnforced { expected: "80 %".into(), actual: "35 % (fan speed now)".into() }
    );
    replay.finish().unwrap();
    let positions: Vec<_> = replay.events().iter().map(|e| (e.call, e.position, e.waited, e.took)).collect();
    assert_eq!(
        positions[1..],
        [
            (Call::SetFanDuty(Percent::new(80.0).unwrap()), Position::Observed(0), ms(9), ms(2)),
            // A synthetic call starts at once and takes the time the test gave it.
            (Call::FanTargets, Position::Synthetic { before: 1, nth: 0 }, ms(0), ms(3)),
            (Call::Telemetry, Position::Observed(1), ms(5), ms(1)),
        ]
    );

    // Skipping a synthetic response is a divergence like any other.
    let replay = Replay::new(script);
    let mut gpu = replay.backend().devices().unwrap().remove(0);
    gpu.set_fan_duty(Percent::new(80.0).unwrap()).unwrap();
    let message = divergence(|| drop(gpu.telemetry()));
    assert_eq!(
        message,
        "replay diverged on gpu:a at synthetic operation 0 before operation 1: \
         expected fan_targets(), got telemetry()"
    );
}

#[test]
fn a_selection_serves_the_synthetic_responses_placed_inside_it() {
    let (mut script, gpu) = before_fan_targets();
    let targets = |duty| Operation::FanTargets(Ok(vec![Percent::new(duty).ok()]));
    // Before the fan write, which the selection leaves out; before the read; after the read.
    script.synthesize(gpu, 0, ms(1), targets(10.0)).unwrap();
    script.synthesize(gpu, 1, ms(1), targets(20.0)).unwrap();
    script.synthesize(gpu, 2, ms(1), targets(30.0)).unwrap();
    script.select(ms(15)..ms(100)).unwrap();
    let replay = Replay::new(script);
    let gpu = replay.backend().devices().unwrap().remove(0);

    assert_eq!(gpu.fan_targets().unwrap(), [Percent::new(20.0).ok()]);
    gpu.telemetry().unwrap();
    assert_eq!(gpu.fan_targets().unwrap(), [Percent::new(30.0).ok()]);
    replay.finish().unwrap();
    let message = divergence(|| drop(gpu.fan_targets()));
    assert_eq!(
        message,
        "replay diverged on gpu:a at operation 2: expected the end of the selection, got fan_targets()"
    );
}

#[test]
fn synthetic_responses_are_served_by_place_then_in_the_order_added() {
    let (mut script, gpu) = before_fan_targets();
    let targets = |duty| Operation::FanTargets(Ok(vec![Percent::new(duty).ok()]));
    script.synthesize(gpu, 2, ms(1), targets(30.0)).unwrap();
    script.synthesize(gpu, 1, ms(1), targets(10.0)).unwrap();
    script.synthesize(gpu, 1, ms(1), targets(20.0)).unwrap();
    let replay = Replay::new(script);
    let mut gpu = replay.backend().devices().unwrap().remove(0);

    gpu.set_fan_duty(Percent::new(80.0).unwrap()).unwrap();
    for duty in [10.0, 20.0] {
        assert_eq!(gpu.fan_targets().unwrap(), [Percent::new(duty).ok()]);
    }
    gpu.telemetry().unwrap();
    assert_eq!(gpu.fan_targets().unwrap(), [Percent::new(30.0).ok()]);
    replay.finish().unwrap();
    let positions: Vec<_> = replay.events().iter().map(|e| e.position).collect();
    assert_eq!(
        positions[1..],
        [
            Position::Observed(0),
            Position::Synthetic { before: 1, nth: 0 },
            Position::Synthetic { before: 1, nth: 1 },
            Position::Observed(1),
            Position::Synthetic { before: 2, nth: 0 },
        ]
    );
}

/// Two GPUs found after the driver was first not ready, a GPU that left early, and a late
/// rediscovery followed by a restore.
fn two_gpus_and_a_straggler() -> Script {
    let mut script = Script::default();
    let a = script.add_device(info("gpu:a")).unwrap();
    let b = script.add_device(info("gpu:b")).unwrap();
    let c = script.add_device(info("gpu:c")).unwrap();
    let read = || Operation::Telemetry(Ok(Telemetry::default()));
    script.discover(ms(0), ms(500), Err(BackendError::NotReady("redacted".into()))).unwrap();
    script.discover(ms(1_000), ms(200), Ok(vec![a, b, c])).unwrap();
    script.observe(c, ms(1_300), ms(1), read()).unwrap();
    script.synthesize(c, 1, ms(1), Operation::FanTargets(Err(DeviceError::NotSupported))).unwrap();
    script.observe(a, ms(2_000), ms(1), read()).unwrap();
    script.observe(b, ms(2_000), ms(2), read()).unwrap();
    script.observe(a, ms(3_000), ms(1), read()).unwrap();
    script.observe(b, ms(3_000), ms(1), Operation::TuningState(Ok(TuningState::default()))).unwrap();
    script.discover(ms(9_000), ms(1), Ok(vec![a, b])).unwrap();
    script.observe(a, ms(9_500), ms(1), Operation::SetFansAuto(Ok(()))).unwrap();
    script
}

#[test]
fn discovery_before_a_selection_is_context_and_takes_no_time_in_it() {
    let mut script = two_gpus_and_a_straggler();
    script.select(ms(1_500)..ms(4_000)).unwrap();
    let replay = Replay::new(script);
    let mut backend = replay.backend();

    assert!(matches!(backend.devices(), Err(BackendError::NotReady(_))));
    let devices = backend.devices().unwrap();
    assert_eq!(replay.now(), ms(1_500), "discovery before the selection moves no time");
    let (a, b) = (&devices[0], &devices[1]);
    // Interleaved the other way round from the recording.
    b.telemetry().unwrap();
    a.telemetry().unwrap();
    b.tuning_state().unwrap();
    a.telemetry().unwrap();
    let timings: Vec<_> = replay.events()[2..].iter().map(|e| (e.waited, e.took)).collect();
    assert_eq!(timings, [(ms(500), ms(2)), (ms(0), ms(1)), (ms(997), ms(1)), (ms(0), ms(1))]);
    // gpu:c has nothing in the selection, so its synthetic response isn't wanted either, and
    // the rediscovery and restore after the selection are not part of it.
    replay.finish().unwrap();
    let message = divergence(|| drop(backend.devices()));
    assert_eq!(
        message,
        "replay diverged on discovery at operation 2: expected the end of the selection, got devices()"
    );
}

#[test]
fn context_discovery_is_optional_but_discovery_inside_a_selection_is_not() {
    // Only the restore: the test stops discovering once it has the GPU, and the rediscovery
    // at 9 s stays unused.
    let mut script = two_gpus_and_a_straggler();
    script.select(ms(9_400)..ms(10_000)).unwrap();
    let replay = Replay::new(script);
    let mut backend = replay.backend();
    assert!(backend.devices().is_err());
    let mut devices = backend.devices().unwrap();
    devices[0].set_fans_auto().unwrap();
    replay.finish().unwrap();
    assert_eq!(replay.now(), ms(9_501));

    let mut script = two_gpus_and_a_straggler();
    script.select(ms(900)..ms(4_000)).unwrap();
    let replay = Replay::new(script);
    assert!(replay.backend().devices().is_err());
    assert_eq!(
        replay.finish().unwrap_err().to_string(),
        "discovery left 1 call(s) unused from operation 1, starting with devices()"
    );
}

#[test]
fn a_discovery_nothing_made_fails_the_replay() {
    let mut script = Script::default();
    script.discover(ms(0), ms(1), Ok(vec![])).unwrap();
    let replay = Replay::new(script);
    assert_eq!(
        replay.finish().unwrap_err().to_string(),
        "discovery left 1 call(s) unused from operation 0, starting with devices()"
    );
}

/// A GPU whose capabilities were read twice before a selection that holds one telemetry read.
fn adopted_test() -> (Replay, Box<dyn GpuDevice>) {
    let mut script = Script::default();
    let gpu = script.add_device(info("gpu:a")).unwrap();
    script.discover(ms(0), ms(1), Ok(vec![gpu])).unwrap();
    let caps = |slowdown: f32| {
        Operation::Capabilities(Ok(sol_core::Capabilities {
            slowdown_temp: Some(Celsius(slowdown)),
            ..Default::default()
        }))
    };
    script.observe(gpu, ms(2), ms(1), caps(80.0)).unwrap();
    script.observe(gpu, ms(5), ms(1), caps(83.0)).unwrap();
    script.observe(gpu, ms(10), ms(1), Operation::Telemetry(Ok(Telemetry::default()))).unwrap();
    script.observe(gpu, ms(20), ms(3), Operation::Telemetry(Ok(Telemetry::default()))).unwrap();
    script.select(ms(15)..ms(30)).unwrap();
    let replay = Replay::new(script);
    let device = replay.backend().devices().unwrap().remove(0);
    (replay, device)
}

#[test]
fn capabilities_read_before_a_selection_answer_as_optional_context() {
    // Adopting the GPU reads its capabilities as last read, off the clock.
    let (replay, gpu) = adopted_test();
    assert_eq!(gpu.capabilities().unwrap().slowdown_temp, Some(Celsius(83.0)));
    assert_eq!(replay.now(), ms(15));
    gpu.telemetry().unwrap();
    replay.finish().unwrap();
    assert_eq!(replay.now(), ms(23));

    // Not adopting it is fine too: the selection's own read is answered, not the one before.
    let (replay, gpu) = adopted_test();
    gpu.telemetry().unwrap();
    replay.finish().unwrap();
    assert_eq!(replay.events()[1].waited, ms(5));

    // Once passed by, the context is gone: capabilities aren't answered twice, or late.
    let (_, gpu) = adopted_test();
    gpu.capabilities().unwrap();
    let message = divergence(|| drop(gpu.capabilities()));
    assert!(message.contains("expected telemetry(), got capabilities()"), "{message}");
    let (_, gpu) = adopted_test();
    gpu.telemetry().unwrap();
    let message = divergence(|| drop(gpu.capabilities()));
    assert!(message.contains("expected the end of the selection, got capabilities()"), "{message}");
}

/// Two samples as `sol record` takes them: telemetry, tuning state and fan targets each time.
fn sampled_twice() -> (Script, Gpu) {
    let mut script = Script::default();
    let gpu = script.add_device(info("gpu:a")).unwrap();
    script.discover(ms(0), ms(1), Ok(vec![gpu])).unwrap();
    for start in [10, 1010] {
        script.observe(gpu, ms(start), ms(1), Operation::Telemetry(Ok(Telemetry::default()))).unwrap();
        script.observe(gpu, ms(start + 2), ms(1), reads_back(320)).unwrap();
        script.observe(gpu, ms(start + 4), ms(1), Operation::FanTargets(Ok(vec![None]))).unwrap();
    }
    (script, gpu)
}

#[test]
fn reads_the_code_under_test_never_makes_can_be_left_out_but_writes_cannot() {
    let (mut script, gpu) = sampled_twice();
    script.leave_out(Call::TuningState).unwrap();
    script.leave_out(Call::FanTargets).unwrap();
    assert_eq!(script.gpus(), vec![gpu]);
    // The evidence keeps every read: leaving one out changes only what the replay requires.
    assert_eq!(script.observed(gpu).unwrap().len(), 6);
    let replay = Replay::new(script);
    let device = replay.backend().devices().unwrap().remove(0);
    device.telemetry().unwrap();
    device.telemetry().unwrap();
    replay.finish().unwrap();
    assert_eq!(replay.now(), ms(1011));

    // Capabilities, read once at discovery, can be left out by code that never asks for them.
    let (mut script, gpu) = sampled_twice();
    script
        .observe(gpu, ms(2000), ms(1), Operation::Capabilities(Ok(sol_core::Capabilities::default())))
        .unwrap();
    for read in [Call::Capabilities, Call::TuningState, Call::FanTargets] {
        script.leave_out(read).unwrap();
    }
    let replay = Replay::new(script);
    let device = replay.backend().devices().unwrap().remove(0);
    device.telemetry().unwrap();
    device.telemetry().unwrap();
    replay.finish().unwrap();

    // A left-out read is not answered: the call diverges, numbered as the recording numbers it.
    let (mut script, _) = sampled_twice();
    script.leave_out(Call::TuningState).unwrap();
    let replay = Replay::new(script);
    let device = replay.backend().devices().unwrap().remove(0);
    device.telemetry().unwrap();
    divergence(|| drop(device.tuning_state()));
    let expected = ReplayError::Unexpected {
        track: Track::Device(DeviceId("gpu:a".into())),
        position: Position::Observed(2),
        expected: Expected::Call(Call::FanTargets),
        actual: Call::TuningState,
    };
    assert_eq!(replay.finish(), Err(expected));

    // A write can't be left out, or a skipped restore would go unnoticed; nor can discovery.
    let (mut script, _) = sampled_twice();
    for call in [Call::SetFansAuto, Call::SetPowerLimit(limit(250)), Call::Discovery] {
        assert_eq!(script.leave_out(call), Err(ScriptError::NotADeviceRead(call)));
    }
}

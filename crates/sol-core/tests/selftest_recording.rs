//! Recording an authorised selftest: every device call it makes, sealed into one redacted file
//! that validates and replays (#154).
#![allow(clippy::unwrap_used)]

use sol_core::recording::replay::{Operation, Replay};
use sol_core::recording::{
    Origin, SELFTEST_CALLS, SelftestEnd, SelftestRecorder, SelftestRecording, SelftestStop,
};
use sol_core::{
    Capabilities, ClockDomain, DeviceError, DeviceId, DeviceInfo, MhzOffset, Milliwatts, PowerLimitCaps,
    TuningState, Vendor,
};
use std::time::{Duration, Instant};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn info(vendor: Vendor) -> DeviceInfo {
    DeviceInfo {
        id: DeviceId("nvml:GPU-8d1c6f0e-2b7a-4c55-9e3d-0f1a2b3c4d5e".into()),
        vendor,
        name: "NVIDIA GeForce RTX 3080".into(),
        architecture: Some("Ampere".into()),
        driver_version: Some("566.36".into()),
        vbios_version: Some("94.02.42.00.a9".into()),
        pci_bus_id: Some("00000000:01:00.0".into()),
    }
}

fn caps() -> Capabilities {
    Capabilities {
        power_limit: Some(PowerLimitCaps {
            min: Milliwatts(100_000),
            max: Milliwatts(370_000),
            default: Milliwatts(320_000),
        }),
        ..Default::default()
    }
}

fn state(watts: u32) -> TuningState {
    TuningState { power_limit: Some(Milliwatts(watts * 1000)), ..Default::default() }
}

/// What a selftest of the power limit does: read, change, read back, restore, read back. The
/// change is accepted and not enforced, the restore refused with a message naming a path.
fn power_step() -> Vec<(Operation, Duration, Duration)> {
    vec![
        (Operation::Capabilities(Ok(caps())), ms(1), ms(2)),
        (Operation::TuningState(Ok(state(320))), ms(4), ms(1)),
        (Operation::SetPowerLimit(Milliwatts(288_000), Ok(())), ms(6), ms(3)),
        (Operation::TuningState(Ok(state(320))), ms(10), ms(1)),
        (
            Operation::SetPowerLimit(
                Milliwatts(320_000),
                Err(DeviceError::Other(r"NVML said no, see C:\Users\someone\log.txt".into())),
            ),
            ms(12),
            ms(5),
        ),
        (Operation::TuningState(Ok(state(320))), ms(18), ms(1)),
    ]
}

fn recorded(vendor: Vendor, calls: &[(Operation, Duration, Duration)], end: SelftestEnd) -> Vec<u8> {
    let origin = Instant::now();
    let mut recorder = SelftestRecorder::new(&info(vendor), origin);
    for (operation, start, took) in calls {
        recorder.record(operation, origin + *start, *took).unwrap();
    }
    recorder.finish(end).unwrap()
}

#[test]
fn every_call_is_recorded_once_in_order_and_replays_as_it_happened() {
    let bytes = recorded(Vendor::Nvidia, &power_step(), SelftestEnd::Finished);
    let recording = SelftestRecording::from_json(&bytes).unwrap();
    let summary = recording.summary();
    assert_eq!(summary.stop, SelftestStop::Complete);
    assert_eq!(summary.origin, Origin::Hardware);
    assert_eq!(summary.calls, 6);

    let replay = Replay::new(recording.script().unwrap());
    let mut backend = replay.backend();
    let mut devices = sol_core::Backend::devices(&mut backend).unwrap();
    let gpu = devices[0].as_mut();
    assert_eq!(gpu.capabilities().unwrap(), caps());
    assert_eq!(gpu.tuning_state().unwrap(), state(320));
    assert_eq!(gpu.set_power_limit(Milliwatts(288_000)), Ok(()));
    assert_eq!(gpu.tuning_state().unwrap(), state(320));
    assert!(matches!(gpu.set_power_limit(Milliwatts(320_000)), Err(DeviceError::Other(_))));
    assert_eq!(gpu.tuning_state().unwrap(), state(320));
    replay.finish().unwrap();
    // Each call starts at its recorded time, in virtual time.
    assert_eq!(replay.now(), ms(19));
}

#[test]
fn nothing_identifying_reaches_the_file() {
    let bytes = recorded(Vendor::Nvidia, &power_step(), SelftestEnd::Finished);
    let text = String::from_utf8(bytes).unwrap();
    assert!(!text.contains("8d1c6f0e"), "{text}");
    assert!(!text.contains("00000000:01:00.0"), "{text}");
    assert!(!text.contains("someone"), "{text}");
    assert!(!text.contains("NVML said"), "{text}");
    assert!(text.contains("\"nvidia-nvml\""), "{text}");
}

#[test]
fn a_changed_write_argument_or_a_skipped_restore_fails_the_replay() {
    let bytes = recorded(Vendor::Nvidia, &power_step(), SelftestEnd::Finished);
    let recording = SelftestRecording::from_json(&bytes).unwrap();

    let replay = Replay::new(recording.script().unwrap());
    let mut backend = replay.backend();
    let mut devices = sol_core::Backend::devices(&mut backend).unwrap();
    let gpu = devices[0].as_mut();
    gpu.capabilities().unwrap();
    gpu.tuning_state().unwrap();
    let changed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = gpu.set_power_limit(Milliwatts(290_000));
    }));
    assert!(changed.is_err(), "a different write argument must diverge");

    let replay = Replay::new(recording.script().unwrap());
    let mut backend = replay.backend();
    let mut devices = sol_core::Backend::devices(&mut backend).unwrap();
    let gpu = devices[0].as_mut();
    gpu.capabilities().unwrap();
    gpu.tuning_state().unwrap();
    gpu.set_power_limit(Milliwatts(288_000)).unwrap();
    gpu.tuning_state().unwrap();
    // The restore and its read-back are never made.
    assert!(replay.finish().is_err(), "a skipped restore must fail the replay");
}

#[test]
fn a_cancelled_selftest_is_recorded_as_interrupted() {
    let bytes = recorded(Vendor::Simulated, &power_step()[..4], SelftestEnd::Cancelled);
    let summary = SelftestRecording::from_json(&bytes).unwrap().summary();
    assert_eq!(summary.stop, SelftestStop::Interrupted);
    assert_eq!(summary.origin, Origin::Simulated);
    assert_eq!(summary.calls, 4);
}

#[test]
fn past_the_cap_a_call_is_refused_and_the_recording_says_it_stopped_short() {
    let origin = Instant::now();
    let mut recorder = SelftestRecorder::new(&info(Vendor::Simulated), origin);
    let read = Operation::TuningState(Ok(state(320)));
    for n in 0..SELFTEST_CALLS {
        recorder.record(&read, origin + ms(n as u64), ms(0)).unwrap();
    }
    assert!(recorder.record(&read, origin + ms(SELFTEST_CALLS as u64), ms(0)).is_err());
    let bytes = recorder.finish(SelftestEnd::Finished).unwrap();
    let summary = SelftestRecording::from_json(&bytes).unwrap().summary();
    assert_eq!(summary.calls, SELFTEST_CALLS);
    assert_eq!(summary.stop, SelftestStop::SizeLimit);
}

#[test]
fn a_changed_byte_is_refused_and_the_timed_reader_turns_a_selftest_recording_away() {
    let bytes = recorded(Vendor::Nvidia, &power_step(), SelftestEnd::Finished);
    let text = String::from_utf8(bytes).unwrap();
    let edited = text.replacen("288000", "289000", 1);
    let invalid = SelftestRecording::from_json(edited.as_bytes()).unwrap_err();
    assert!(invalid.problems.iter().any(|p| p.contains("checksum")), "{invalid}");

    // A recording of a selftest isn't a timed recording, and says so.
    let invalid = sol_core::recording::Recording::from_json(text.as_bytes()).unwrap_err();
    assert!(invalid.problems.iter().any(|p| p.contains("selftest")), "{invalid}");
}

#[test]
fn a_write_is_recorded_with_its_exact_arguments() {
    let calls = vec![
        (Operation::SetClockOffset(ClockDomain::Memory, MhzOffset(50), Ok(())), ms(1), ms(1)),
        (
            Operation::SetClockOffset(ClockDomain::Memory, MhzOffset(0), Err(DeviceError::NoPermission)),
            ms(3),
            ms(1),
        ),
    ];
    let recording =
        SelftestRecording::from_json(&recorded(Vendor::Simulated, &calls, SelftestEnd::Finished)).unwrap();
    let replay = Replay::new(recording.script().unwrap());
    let mut backend = replay.backend();
    let mut devices = sol_core::Backend::devices(&mut backend).unwrap();
    let gpu = devices[0].as_mut();
    assert_eq!(gpu.set_clock_offset(ClockDomain::Memory, MhzOffset(50)), Ok(()));
    assert_eq!(gpu.set_clock_offset(ClockDomain::Memory, MhzOffset(0)), Err(DeviceError::NoPermission));
    replay.finish().unwrap();
}

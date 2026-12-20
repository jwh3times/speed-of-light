#![allow(clippy::unwrap_used, clippy::expect_used)]
use super::*;
use sol_core::backend::{DeviceError, GpuDevice};
use sol_core::recording::replay::{Call, Operation};
use sol_core::sim::{SimConfig, SimulatedGpu};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// What the observer saw, and how it behaves: it fails or panics on the calls it's told to, and
/// can ask the selftest to stop, or make the GPU refuse writes, the moment it sees a call.
#[derive(Default)]
struct Watcher {
    seen: Arc<Mutex<Vec<Operation>>>,
    fail: bool,
    panic_on: Option<Call>,
    cancel_on: Option<(Call, Arc<AtomicBool>)>,
    refuse_writes_on: Option<(Call, SimulatedGpu)>,
}

impl Observer for Watcher {
    fn observe(&mut self, operation: &Operation) -> Result<(), String> {
        let call = operation.call();
        self.seen.lock().unwrap().push(operation.clone());
        if let Some((on, cancel)) = &self.cancel_on
            && *on == call
        {
            cancel.store(true, Ordering::Relaxed);
        }
        if let Some((on, gpu)) = &self.refuse_writes_on
            && *on == call
        {
            gpu.with_faults(|f| f.permission_denied = true);
        }
        if self.panic_on == Some(call) {
            panic!("the observer broke on {call}");
        }
        if self.fail { Err(format!("storage is full ({call})")) } else { Ok(()) }
    }
}

fn gpu() -> SimulatedGpu {
    SimulatedGpu::new(SimConfig::default())
}

/// A whole selftest on `gpu`: planned and run through `observer`, stopping when `cancel` is set.
fn selftest_on(gpu: &SimulatedGpu, observer: &mut dyn Observer, cancel: &AtomicBool) -> (Run, TuningState) {
    let mut dev = gpu.clone();
    let mut observed = Observed::new(&mut dev, observer);
    let before = observed.tuning_state().unwrap();
    let caps = observed.capabilities().unwrap();
    let steps = plan(&observed, &caps, &before);
    let run = run(&mut observed, steps, Duration::ZERO, &|| cancel.load(Ordering::Relaxed));
    (run, before)
}

fn writes(seen: &[Operation]) -> Vec<Call> {
    seen.iter()
        .map(Operation::call)
        .filter(|c| {
            matches!(
                c,
                Call::SetPowerLimit(_) | Call::SetClockOffset(..) | Call::SetFanDuty(_) | Call::SetFansAuto
            )
        })
        .collect()
}

/// The first change the selftest makes: the power limit test.
fn first_test(gpu: &SimulatedGpu) -> Call {
    let mut dev = gpu.clone();
    let before = dev.tuning_state().unwrap();
    let caps = dev.capabilities().unwrap();
    let steps = plan(&Observed::new(&mut dev, &mut Unobserved), &caps, &before);
    let Action::SetPowerLimit { limit } = steps[0].test else { panic!("{:?}", steps[0].test) };
    Call::SetPowerLimit(limit)
}

#[test]
fn a_selftest_tests_each_control_and_puts_it_back() {
    let gpu = gpu();
    let seen = Arc::default();
    let mut watcher = Watcher { seen: Arc::clone(&seen), ..Watcher::default() };
    let (run, before) = selftest_on(&gpu, &mut watcher, &AtomicBool::new(false));
    let features: Vec<_> = run.results.iter().map(|r| r.feature).collect();
    assert_eq!(
        features,
        [Feature::PowerLimit, Feature::ClockOffset, Feature::ClockOffset, Feature::FanControl]
    );
    assert!(run.results.iter().all(StepResult::passed), "{:#?}", run.results);
    assert_eq!((run.not_run, run.cancelled()), (0, false));
    assert_eq!(run.after.as_ref().unwrap(), &before);
    assert!(run.observer_failures.is_empty());
    // Each test, then its restore, through the same calls as before: the fan test sets its duty,
    // lets the fans spin up, then sets and verifies it.
    let writes = writes(&seen.lock().unwrap());
    assert_eq!(writes.len(), 9, "{writes:?}");
    assert_eq!(writes[1], Call::SetPowerLimit(before.power_limit.unwrap()));
    assert!(matches!(writes[6], Call::SetFanDuty(_)) && writes[7] == writes[6]);
    assert_eq!(writes[8], Call::SetFansAuto);
}

#[test]
fn cancelling_during_a_step_finishes_its_restore_and_makes_no_other_change() {
    let gpu = gpu();
    let (seen, cancel) = (Arc::default(), Arc::new(AtomicBool::new(false)));
    let mut watcher = Watcher {
        seen: Arc::clone(&seen),
        cancel_on: Some((first_test(&gpu), Arc::clone(&cancel))),
        ..Watcher::default()
    };
    let (run, before) = selftest_on(&gpu, &mut watcher, &cancel);
    assert_eq!(run.results.len(), 1);
    assert!(run.results[0].passed(), "{:?}", run.results[0]);
    assert_eq!((run.not_run, run.cancelled()), (3, true));
    assert_eq!(
        writes(&seen.lock().unwrap()),
        [first_test(&gpu), Call::SetPowerLimit(before.power_limit.unwrap())]
    );
    assert_eq!(run.after.as_ref().unwrap(), &before);
}

#[test]
fn cancelled_before_the_first_step_it_changes_nothing() {
    let seen = Arc::default();
    let mut watcher = Watcher { seen: Arc::clone(&seen), ..Watcher::default() };
    let (run, before) = selftest_on(&gpu(), &mut watcher, &AtomicBool::new(true));
    assert!(run.results.is_empty());
    assert_eq!((run.not_run, run.cancelled()), (4, true));
    assert!(writes(&seen.lock().unwrap()).is_empty());
    assert_eq!(run.after.unwrap(), before);
}

#[test]
fn an_observer_that_fails_every_call_changes_no_result() {
    let (alone, _) = selftest_on(&gpu(), &mut Unobserved, &AtomicBool::new(false));
    let seen = Arc::default();
    let mut failing = Watcher { seen: Arc::clone(&seen), fail: true, ..Watcher::default() };
    let (observed, _) = selftest_on(&gpu(), &mut failing, &AtomicBool::new(false));
    assert_eq!(format!("{:?}", observed.results), format!("{:?}", alone.results));
    assert_eq!(observed.after, alone.after);
    // Every call it was told about failed, and each failure is kept, apart from the results.
    let calls = seen.lock().unwrap().len();
    assert!(calls > 8);
    assert_eq!(observed.observer_failures.len(), calls);
    assert!(observed.observer_failures[0].contains("storage is full"));
}

#[test]
fn a_restore_that_fails_while_cancelling_and_observing_fail_is_attempted_and_reported() {
    let gpu = gpu();
    let (seen, cancel) = (Arc::default(), Arc::new(AtomicBool::new(false)));
    let test = first_test(&gpu);
    // At the first change: the observer fails, a cancel arrives, and the driver starts refusing
    // writes, so the restore that follows fails.
    let mut watcher = Watcher {
        seen: Arc::clone(&seen),
        fail: true,
        cancel_on: Some((test, Arc::clone(&cancel))),
        refuse_writes_on: Some((test, gpu.clone())),
        ..Watcher::default()
    };
    let (run, before) = selftest_on(&gpu, &mut watcher, &cancel);
    let restore = Call::SetPowerLimit(before.power_limit.unwrap());
    let seen = seen.lock().unwrap();
    assert_eq!(writes(&seen), [test, restore], "the restore was attempted, and nothing after it");
    assert!(seen.iter().any(
        |op| *op == Operation::SetPowerLimit(before.power_limit.unwrap(), Err(DeviceError::NoPermission))
    ));
    let [result] = run.results.as_slice() else { panic!("{:?}", run.results) };
    assert!(!result.passed());
    assert!(matches!(result.restore, Some(ref o) if !o.is_success()), "{:?}", result.restore);
    assert!(run.cancelled());
    assert!(!run.observer_failures.is_empty());
    assert_ne!(run.after.unwrap(), before, "the test setting is still applied, and that shows");
}

#[test]
fn an_observer_that_panics_is_reported_and_restoring_goes_on() {
    let gpu = gpu();
    let seen = Arc::default();
    let mut watcher =
        Watcher { seen: Arc::clone(&seen), panic_on: Some(first_test(&gpu)), ..Watcher::default() };
    let (run, before) = selftest_on(&gpu, &mut watcher, &AtomicBool::new(false));
    assert!(run.results.iter().all(StepResult::passed), "{:#?}", run.results);
    assert_eq!(run.after.unwrap(), before);
    assert_eq!(writes(&seen.lock().unwrap()).len(), 9);
    assert_eq!(run.observer_failures.len(), 1);
    assert!(run.observer_failures[0].contains("the observer broke on"), "{:?}", run.observer_failures);
}

/// The report `sol selftest` prints for `run`.
fn printed(gpu: &SimulatedGpu, run: &Run, restored: Option<bool>) -> String {
    let mut out = Vec::new();
    report(&mut out, gpu.info(), run, restored).unwrap();
    String::from_utf8(out).unwrap()
}

#[test]
fn a_finished_run_reports_its_matrix_entries_and_succeeds() {
    let gpu = gpu();
    let (run, before) = selftest_on(&gpu, &mut Unobserved, &AtomicBool::new(false));
    let restored = Some(run.after.as_ref().unwrap() == &before);
    let report = printed(&gpu, &run, restored);
    assert!(report.contains("settings restored to original: yes"), "{report}");
    assert_eq!(report.matches("[[entry]]").count(), 3, "{report}");
    assert!(!report.contains("cancelled"), "{report}");
    assert_eq!(exit_code(&run, restored), None);
}

#[test]
fn a_cancelled_run_reports_what_ran_and_no_matrix_entries() {
    let gpu = gpu();
    let cancel = Arc::new(AtomicBool::new(false));
    let mut watcher = Watcher {
        fail: true,
        cancel_on: Some((first_test(&gpu), Arc::clone(&cancel))),
        ..Watcher::default()
    };
    let (run, before) = selftest_on(&gpu, &mut watcher, &cancel);
    let restored = Some(run.after.as_ref().unwrap() == &before);
    let report = printed(&gpu, &run, restored);
    for line in [
        "PASS power_limit",
        "cancelled: 3 of 4 tests not run",
        "which changed no result: storage is full",
        "settings restored to original: yes",
        "No compatibility matrix entries: the selftest was cancelled",
    ] {
        assert!(report.contains(line), "missing {line:?} in:\n{report}");
    }
    assert!(!report.contains("[[entry]]") && !report.contains("clock_offset"), "{report}");
    assert_eq!(exit_code(&run, restored), Some(CANCELLED));
}

#[test]
fn a_failed_restore_outranks_the_cancel_in_the_report_and_the_exit_code() {
    let gpu = gpu();
    let cancel = Arc::new(AtomicBool::new(false));
    let test = first_test(&gpu);
    let mut watcher = Watcher {
        cancel_on: Some((test, Arc::clone(&cancel))),
        refuse_writes_on: Some((test, gpu.clone())),
        ..Watcher::default()
    };
    let (run, before) = selftest_on(&gpu, &mut watcher, &cancel);
    let restored = Some(run.after.as_ref().unwrap() == &before);
    let report = printed(&gpu, &run, restored);
    for line in
        ["FAIL power_limit", "restore failed:", "cancelled: 3 of 4", "settings restored to original: NO"]
    {
        assert!(report.contains(line), "missing {line:?} in:\n{report}");
    }
    assert_eq!(exit_code(&run, restored), Some(FAILED));
}

#[test]
fn settings_that_cant_be_read_afterwards_are_reported_unknown_and_fail() {
    let gpu = gpu();
    let (mut run, _) = selftest_on(&gpu, &mut Unobserved, &AtomicBool::new(false));
    run.after = Err(DeviceError::Lost);
    let report = printed(&gpu, &run, None);
    assert!(
        report.contains("settings restored to original: UNKNOWN (couldn't read them: device lost"),
        "{report}"
    );
    assert_eq!(exit_code(&run, None), Some(FAILED));
}

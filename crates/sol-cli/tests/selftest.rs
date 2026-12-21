//! `sol selftest --write` end to end, on simulated hardware only.
#![allow(clippy::unwrap_used)]

use std::process::Command;

fn selftest(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_sol")).args(args).output().unwrap()
}

#[test]
fn a_finished_selftest_reports_each_test_and_its_matrix_entries() {
    let out = selftest(&["selftest", "--simulate", "1", "--write"]);
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(out.status.code(), Some(0), "{stdout}");
    for line in [
        "PASS power_limit",
        "PASS clock_offset  core offset +15 MHz",
        "PASS clock_offset  memory offset +50 MHz",
        "PASS fan_control   fans fixed 60 %",
        "settings restored to original: yes",
        "Compatibility matrix entries for these results",
        "feature = \"fan_control\"\nstatus = \"verified\"",
    ] {
        assert!(stdout.contains(line), "missing {line:?} in:\n{stdout}");
    }
    assert!(!stdout.contains("cancelled") && !stdout.contains("observing"), "{stdout}");
}

#[test]
fn the_json_report_says_the_run_finished() {
    let out = selftest(&["--json", "selftest", "--simulate", "1", "--write"]);
    assert_eq!(out.status.code(), Some(0));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["results"].as_array().unwrap().len(), 4);
    assert_eq!(report["restored_to_original"], true);
    assert_eq!(report["cancelled"], false);
    assert_eq!(report["not_run"], 0);
    assert!(report.get("observer_failures").is_none(), "{report}");
}

#[test]
fn without_write_it_changes_nothing_and_says_how_to_confirm() {
    let out = selftest(&["selftest", "--simulate", "1"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8(out.stderr).unwrap().contains("Re-run with --write to confirm"));
}

fn arg(path: &std::path::Path) -> &str {
    path.to_str().unwrap()
}

#[test]
fn recording_alone_confirms_nothing_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("selftest.json");
    let out = selftest(&["selftest", "--simulate", "1", "--record", arg(&path)]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(
        stderr.contains("Re-run with --write to confirm. Recording it (--record) doesn't confirm it."),
        "{stderr}"
    );
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn an_existing_destination_is_refused_before_any_change() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("selftest.json");
    std::fs::write(&path, "an earlier recording").unwrap();
    let out = selftest(&["selftest", "--simulate", "1", "--write", "--record", arg(&path)]);
    assert_eq!(out.status.code(), Some(1));
    // No test ran: there's no report.
    assert!(out.stdout.is_empty(), "{}", String::from_utf8_lossy(&out.stdout));
    assert!(String::from_utf8(out.stderr).unwrap().contains("already exists"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "an earlier recording");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn a_recorded_selftest_prints_what_an_unrecorded_one_does_and_its_recording_checks_out() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("selftest.json");
    let plain = selftest(&["selftest", "--simulate", "1", "--write"]);
    let out = selftest(&["selftest", "--simulate", "1", "--write", "--record", arg(&path)]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8(out.stdout).unwrap(), String::from_utf8(plain.stdout).unwrap());
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stderr.contains("recorded the selftest's") && stderr.contains("selftest.json"), "{stderr}");
    // Only the recording is left: its temporary file is gone.
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);

    let validate = selftest(&["recording", "validate", arg(&path)]);
    let stdout = String::from_utf8(validate.stdout).unwrap();
    assert_eq!(validate.status.code(), Some(0), "{}", String::from_utf8_lossy(&validate.stderr));
    assert!(stdout.contains(": valid selftest recording rec:") && stdout.contains("complete"), "{stdout}");

    let inspect = selftest(&["recording", "inspect", arg(&path)]);
    let stdout = String::from_utf8(inspect.stdout).unwrap();
    assert_eq!(inspect.status.code(), Some(0));
    for line in [
        "Selftest recording rec:",
        "simulated GPUs",
        "Changes:",
        "set_power_limit(",
        "set_clock_offset(memory, +50 MHz): accepted",
        "set_fans_auto(): accepted",
        "Failed reads: none",
    ] {
        assert!(stdout.contains(line), "missing {line:?} in:\n{stdout}");
    }

    // A selftest recording stands alone: it isn't a segment of a timed recording.
    let both = selftest(&["recording", "validate", arg(&path), arg(&path)]);
    assert_eq!(both.status.code(), Some(1));
    assert!(String::from_utf8(both.stderr).unwrap().contains("selftest recording"));
}

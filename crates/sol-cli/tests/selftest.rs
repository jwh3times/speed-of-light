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

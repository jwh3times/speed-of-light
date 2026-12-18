//! `sol recording inspect` and `validate` on files `sol record` made from simulated GPUs.
#![allow(clippy::unwrap_used)]

use std::{fs, path::Path, process::Command};

fn sol(args: &[&str], file: &Path) -> (Option<i32>, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_sol")).args(args).arg(file).output().unwrap();
    let text = |b: Vec<u8>| String::from_utf8(b).unwrap();
    (out.status.code(), text(out.stdout), text(out.stderr))
}

fn recorded(dir: &Path) -> std::path::PathBuf {
    recorded_with(dir, 2)
}

fn recorded_with(dir: &Path, gpus: u32) -> std::path::PathBuf {
    let path = dir.join(format!("recording-{gpus}.json"));
    let n = gpus.to_string();
    let (code, _, err) =
        sol(&["record", "--simulate", &n, "--duration", "1", "--interval-ms", "250", "--out"], &path);
    assert_eq!(code, Some(0), "{err}");
    path
}

#[test]
fn inspect_counts_discovered_gpus_in_words() {
    let dir = tempfile::tempdir().unwrap();
    for (gpus, line) in
        [(1, "simulated: started, discovered 1 GPU\n"), (2, "simulated: started, discovered 2 GPUs\n")]
    {
        let (code, out, err) = sol(&["recording", "inspect"], &recorded_with(dir.path(), gpus));
        assert_eq!(code, Some(0), "{err}");
        assert!(out.contains(line), "{line}: {out}");
    }
}

#[test]
fn a_fresh_recording_validates_and_inspects() {
    let dir = tempfile::tempdir().unwrap();
    let path = recorded(dir.path());

    let (code, out, err) = sol(&["recording", "validate"], &path);
    assert_eq!(code, Some(0), "{err}");
    assert!(err.is_empty(), "{err}");
    assert!(out.contains("valid recording"), "{out}");
    assert!(out.contains("not who"), "{out}");

    let (code, out, err) = sol(&["recording", "inspect"], &path);
    assert_eq!(code, Some(0), "{err}");
    assert!(err.is_empty(), "{err}");
    for expected in
        ["schema 1", "simulated", "complete", "GPU 1", "GPU 2", "Simulated GPU", "telemetry", "not who"]
    {
        assert!(out.contains(expected), "{expected}: {out}");
    }
}

#[test]
fn a_tampered_recording_is_refused_with_each_problem() {
    let dir = tempfile::tempdir().unwrap();
    let path = recorded(dir.path());
    let text = fs::read_to_string(&path).unwrap();
    let tampered = text.replacen("\"name\": \"simulated\"", "\"name\": \"DESKTOP-JDOE\"", 1);
    assert_ne!(tampered, text);
    fs::write(&path, tampered).unwrap();

    for command in ["validate", "inspect"] {
        let (code, out, err) = sol(&["recording", command], &path);
        assert_eq!(code, Some(1), "{command}: {err}");
        assert!(out.is_empty(), "{command}: {out}");
        assert!(err.contains("isn't a valid recording"), "{command}: {err}");
        assert!(err.contains("SHA-256"), "{command}: {err}");
        assert!(err.contains("backend 1 isn't one `sol record` writes"), "{command}: {err}");
        assert!(!err.contains("JDOE"), "{command}: {err}");
    }
}

#[test]
fn an_oversized_or_missing_file_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let large = dir.path().join("large.json");
    fs::File::create(&large).unwrap().set_len(32 * 1024 * 1024 + 1).unwrap();
    let (code, out, err) = sol(&["recording", "validate"], &large);
    assert_eq!(code, Some(1));
    assert!(out.is_empty());
    // Refused by its size on disk, before anything is read.
    assert!(err.contains("large.json is 33554433 bytes, over the 32 MiB limit"), "{err}");

    let (code, _, err) = sol(&["recording", "validate"], &dir.path().join("missing.json"));
    assert_eq!(code, Some(1));
    assert!(err.contains("missing.json"), "{err}");
}

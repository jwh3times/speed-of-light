//! End-to-end recording on simulated hardware only.
#![allow(clippy::unwrap_used)]

use std::{fs, process::Command};

fn record() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_sol"));
    command.args(["record", "--simulate", "2"]);
    command
}

#[test]
fn publishes_read_only_samples_for_each_simulated_gpu() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("samples.json");
    let result =
        record().args(["--duration", "1", "--interval-ms", "250", "--out"]).arg(&out).output().unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    assert!(result.stdout.is_empty());
    let text = fs::read_to_string(out).unwrap();
    assert!(!text.contains("sim:"));
    let doc: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(doc["recording_schema"], 1);
    assert_eq!(doc["stop"], "complete");
    let backend = &doc["backends"][0];
    assert_eq!(backend["name"], "simulated");
    assert_eq!(backend["discovery"]["value"]["Ok"], 2);
    let devices = backend["devices"].as_array().unwrap();
    assert_eq!(devices.len(), 2);
    let samples = doc["samples"].as_array().unwrap();
    assert!(!samples.is_empty());
    for (i, dev) in devices.iter().enumerate() {
        let info = &dev["info"]["value"];
        assert_eq!(info["vendor"], "simulated");
        assert_eq!(dev["capabilities"]["value"]["Ok"]["fans"]["count"], 2);
        for sample in samples {
            let card = &sample["readings"][i];
            assert_eq!(card["id"], info["id"]);
            assert!(card["telemetry"]["value"]["Ok"]["gpu_temp"].is_number());
            assert_eq!(card["tuning_state"]["value"]["Ok"]["power_limit"], 320_000);
            assert_eq!(card["fan_targets"]["value"]["Ok"].as_array().unwrap().len(), 2);
        }
    }
    assert_ne!(samples[0]["readings"][0]["id"], samples[0]["readings"][1]["id"]);
}

#[test]
fn record_refuses_invalid_arguments_and_existing_files() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("existing.json");
    fs::write(&out, "keep").unwrap();
    for args in [
        &["--out", "new", "--write"][..],
        &["--out", "new", "--duration", "0"],
        &["--out", "new", "--duration", "1", "--interval-ms", "249"],
        &["--out", "new", "--duration", "1", "--interval-ms", "5001"],
        &[],
    ] {
        let result = record().current_dir(dir.path()).args(args).output().unwrap();
        assert_eq!(result.status.code(), Some(2), "{args:?}");
        assert!(result.stdout.is_empty());
    }
    assert!(!dir.path().join("new").exists());
    let result = record().args(["--duration", "1", "--out"]).arg(&out).output().unwrap();
    assert_eq!(result.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&result.stderr).contains("already exists"));
    assert_eq!(fs::read_to_string(out).unwrap(), "keep");
    let excessive = Command::new(env!("CARGO_BIN_EXE_sol"))
        .current_dir(dir.path())
        .args(["record", "--simulate", "32769", "--duration", "1", "--out", "large"])
        .output()
        .unwrap();
    assert!(!excessive.status.success());
    assert!(String::from_utf8_lossy(&excessive.stderr).contains("32 MiB"));
    assert!(!dir.path().join("large").exists());
}

#[test]
fn late_destination_wins_the_publication_race() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("recording.json");
    let mut child = record()
        .args(["--duration", "1", "--interval-ms", "5000", "--out"])
        .arg(&path)
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    while dir.path().read_dir().unwrap().next().is_none() {
        assert!(child.try_wait().unwrap().is_none());
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    fs::File::create_new(&path).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success());
    assert_eq!(fs::metadata(&path).unwrap().len(), 0);
    // The finished segment stays, whole, as its partial file, and the error says so.
    let partial = dir.path().join("recording.json.partial");
    assert_eq!(dir.path().read_dir().unwrap().count(), 2);
    let doc: serde_json::Value = serde_json::from_slice(&fs::read(&partial).unwrap()).unwrap();
    assert_eq!(doc["stop"], "complete");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("storage failed while publishing"), "{err}");
    assert!(
        err.contains("was finished, and is kept whole as") && err.contains("sol recording validate"),
        "{err}"
    );
}

/// The segments `sol record` wrote for `first`, a `.json` file, in order: it, then `.2`,
/// `.3` and on beside it.
fn written_segments(first: &std::path::Path) -> Vec<std::path::PathBuf> {
    let stem = first.file_stem().unwrap().to_string_lossy().into_owned();
    let mut found = vec![first.to_owned()];
    for n in 2.. {
        let next = first.with_file_name(format!("{stem}.{n}.json"));
        if !next.exists() {
            return found;
        }
        found.push(next);
    }
    unreachable!()
}

#[test]
fn a_long_capture_rotates_into_numbered_standalone_segments() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("capture.json");
    let result = record()
        .args(["--duration", "2", "--interval-ms", "250", "--segment-bytes", "10000", "--out"])
        .arg(&out)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(result.status.success(), "{stderr}");
    assert!(result.stdout.is_empty());
    let segments = written_segments(&out);
    assert!(segments.len() >= 2, "{segments:?}");
    assert_eq!(dir.path().read_dir().unwrap().count(), segments.len(), "no temporary file is left");
    assert!(stderr.contains(&format!("recorded {} segments", segments.len())), "{stderr}");
    let mut held = 0;
    for (i, path) in segments.iter().enumerate() {
        let bytes = fs::read(path).unwrap();
        assert!(bytes.len() <= 10000, "{} is {} bytes", path.display(), bytes.len());
        let doc: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(doc["segment"], i + 1);
        assert_eq!(doc["context"], if i == 0 { "observed" } else { "inherited" });
        assert_eq!(doc["stop"], if i + 1 == segments.len() { "complete" } else { "rotated" });
        let summary = sol_core::recording::Recording::from_json(&bytes).unwrap().summary();
        assert!(summary.samples >= 1);
        held += summary.samples;
    }
    assert!(held >= 2, "{held} samples");
}

#[test]
fn rotation_never_replaces_a_later_segment_that_already_exists() {
    let rotating = |out: &std::path::Path| {
        let result = record()
            .args(["--duration", "2", "--interval-ms", "250", "--segment-bytes", "10000", "--out"])
            .arg(out)
            .output()
            .unwrap();
        (result.status.code(), String::from_utf8_lossy(&result.stderr).into_owned())
    };

    // Segment 2's name, left from an earlier capture, is refused before anything is recorded.
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("capture.json");
    fs::write(dir.path().join("capture.2.json"), "keep").unwrap();
    let (code, stderr) = rotating(&out);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("capture.2.json already exists"), "{stderr}");
    assert!(!out.exists());
    assert_eq!(dir.path().read_dir().unwrap().count(), 1, "no temporary file is left");

    // So is any later one, as rolling retention leaves far past the second: else capture would
    // stop on reaching it, losing the segment it was writing.
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("capture.json");
    let later = dir.path().join("capture.38.json");
    fs::write(&later, "keep").unwrap();
    let (code, stderr) = rotating(&out);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("capture.38.json already exists"), "{stderr}");
    assert_eq!(fs::read_to_string(&later).unwrap(), "keep");
    assert_eq!(dir.path().read_dir().unwrap().count(), 1, "nothing is written");
}

#[test]
fn the_segment_size_is_bounded_both_ways() {
    let dir = tempfile::tempdir().unwrap();
    let run = |bytes: &str, out: &str| {
        let result = record()
            .current_dir(dir.path())
            .args(["--duration", "1", "--segment-bytes", bytes, "--out", out])
            .output()
            .unwrap();
        (result.status.code(), String::from_utf8_lossy(&result.stderr).into_owned())
    };
    for bytes in ["4095", "33554433"] {
        let (code, err) = run(bytes, "new");
        assert_eq!(code, Some(2), "{bytes}: {err}");
        assert!(err.contains(&format!("{bytes} is not in 4096..=33554432")), "{err}");
    }
    assert!(!dir.path().join("new").exists());

    // The largest is the 32 MiB default, and holds this whole capture in one segment.
    let (code, err) = run("33554432", "largest.json");
    assert_eq!(code, Some(0), "{err}");
    assert!(!dir.path().join("largest.2.json").exists());
    // The smallest is accepted, though one sample of two simulated GPUs doesn't fit in it:
    // capture stops, keeping the segment it began.
    let (code, err) = run("4096", "smallest.json");
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("doesn't fit in a 4096-byte segment"), "{err}");
    let kept = fs::read(dir.path().join("smallest.json")).unwrap();
    let summary = sol_core::recording::Recording::from_json(&kept).unwrap().summary();
    assert_eq!((summary.stop, summary.samples), (sol_core::recording::Stop::SizeLimit, 0));
}

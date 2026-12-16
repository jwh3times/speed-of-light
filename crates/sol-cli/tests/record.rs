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
    assert!((2..=4).contains(&samples.len()));
    for (i, dev) in devices.iter().enumerate() {
        let info = &dev["info"]["value"];
        assert_eq!(info["vendor"], "simulated");
        assert_eq!(dev["capabilities"]["value"]["Ok"]["fans"]["count"], 2);
        for sample in samples {
            let card = &sample[i];
            assert_eq!(card["id"], info["id"]);
            assert!(card["telemetry"]["value"]["Ok"]["gpu_temp"].is_number());
            assert_eq!(card["tuning_state"]["value"]["Ok"]["power_limit"], 320_000);
            assert_eq!(card["fan_targets"]["value"]["Ok"].as_array().unwrap().len(), 2);
        }
    }
    assert_ne!(samples[0][0]["id"], samples[0][1]["id"]);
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
    assert!(!child.wait().unwrap().success());
    assert_eq!(fs::metadata(&path).unwrap().len(), 0);
    assert_eq!(dir.path().read_dir().unwrap().count(), 1);
}

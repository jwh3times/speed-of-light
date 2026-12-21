//! The recording workflow on simulated GPUs, from capture to a regression through the tuner.
#![allow(clippy::unwrap_used)]
#[path = "../../sol-core/tests/common/machine.rs"]
mod machine;

use std::{fs, path::Path, process::Command};

fn timed_files(dir: &Path, limit: usize) -> Vec<std::path::PathBuf> {
    let machine = machine::Machine::with(&["private-device"]);
    machine::capture(&machine, 3, limit, |_, _| {})
        .into_iter()
        .enumerate()
        .map(|(i, text)| {
            let path = dir.join(format!("source-{i}.json"));
            fs::write(&path, text).unwrap();
            path
        })
        .collect()
}

fn extract(files: &[std::path::PathBuf], from: &str, to: &str, out: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_sol"))
        .args(["recording", "extract"])
        .args(files)
        .args(["--from", from, "--to", to, "--out"])
        .arg(out)
        .output()
        .unwrap()
}

#[test]
fn a_contributor_capture_exposes_an_ignored_power_limit_in_replay() {
    use sol_core::{
        Backend, Milliwatts,
        recording::{
            Recording,
            replay::{Call, Operation, Position, Replay},
        },
        tuner::{self, Action, Outcome},
    };
    use std::time::Duration;

    let dir = tempfile::tempdir().unwrap();
    let source = recorded_with(dir.path(), 1);
    let fixture = dir.path().join("ignored.json");
    let result = extract(std::slice::from_ref(&source), "0", "1", &fixture);
    assert!(result.status.success(), "{result:?}");
    for path in [&source, &fixture] {
        let text = fs::read_to_string(path).unwrap();
        assert!(!text.contains("sim:0"));
        for command in ["inspect", "validate"] {
            let (code, stdout, stderr) = sol(&["recording", command], path);
            assert_eq!(code, Some(0), "{stderr}");
            assert!(!stdout.contains("sim:0") && !stderr.contains("sim:0"));
        }
    }
    let doc = Recording::from_json(&fs::read(&fixture).unwrap()).unwrap();
    let mut script = doc.scripts().unwrap().remove(0).script;
    let gpu = script.gpus()[0];
    let read =
        script.observed(gpu).unwrap().iter().position(|o| o.value.call() == Call::TuningState).unwrap();
    // Only acceptance is synthetic. The recorded read-back still says 320 W.
    let limit = Milliwatts(250_000);
    let delay = Duration::from_secs(3600);
    script.synthesize(gpu, read, delay, Operation::SetPowerLimit(limit, Ok(()))).unwrap();
    let replay = Replay::new(script);
    let mut device = replay.backend().devices().unwrap().remove(0);
    device.telemetry().unwrap();
    let before = replay.now();
    let outcome = tuner::write_and_verify(device.as_mut(), &Action::SetPowerLimit { limit });
    assert_eq!(outcome, Outcome::NotEnforced { expected: "250.0 W".into(), actual: "320.0 W".into() });
    assert!(replay.now() >= before + delay);
    assert_eq!(
        replay.events().iter().filter(|e| matches!(e.position, Position::Synthetic { .. })).count(),
        1
    );
    device.fan_targets().unwrap();
    for _ in 1..doc.summary().samples {
        device.telemetry().unwrap();
        device.tuning_state().unwrap();
        device.fan_targets().unwrap();
    }
    replay.finish().unwrap();
}

#[test]
fn a_recovered_clip_keeps_rediscovery_private_and_the_missing_end_visible() {
    use sol_core::recording::{Recording, SEGMENT_LIMIT, Stop};
    let dir = tempfile::tempdir().unwrap();
    let machine = machine::Machine::with(&["sim:secret-a", "sim:secret-b"]);
    let parts = machine::capture(&machine, 9, SEGMENT_LIMIT, |second, m| match second {
        1 => m.lose("sim:secret-b"),
        3 => m.fail_discovery(true),
        4 => {
            m.fail_discovery(false);
            m.restore("sim:secret-b");
        }
        _ => {}
    });
    let partial = dir.path().join("lost.json.partial");
    let recovered = dir.path().join("recovered.json");
    let fixture = dir.path().join("rediscovery.json");
    // Tear the last poll halfway through its readings, after both retries at 3 and 7.
    let end = parts[0].rfind("\"telemetry\"").unwrap();
    fs::write(&partial, &parts[0][..end]).unwrap();
    assert_ne!(sol(&["recording", "validate"], &partial).0, Some(0));
    assert!(!extract(std::slice::from_ref(&partial), "1", "9", &fixture).status.success());
    assert!(!fixture.exists());
    let (code, stdout, stderr) = recover(&partial, &recovered);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(!stdout.contains("secret") && !stderr.contains("private driver text"));
    let result = extract(std::slice::from_ref(&recovered), "1", "9", &fixture);
    assert!(result.status.success(), "{result:?}");
    for path in [&partial, &recovered, &fixture] {
        let text = fs::read_to_string(path).unwrap();
        assert!(!text.contains("sim:secret") && !text.contains("private driver text"));
    }
    let doc = Recording::from_json(&fs::read(&fixture).unwrap()).unwrap();
    let summary = doc.summary();
    assert!(!summary.whole());
    assert_eq!(summary.stop, Stop::Recovered);
    assert_eq!(summary.samples, 8);
    assert_eq!(summary.gpus.len(), 2);
    assert!(matches!(summary.backends[0].rediscoveries.as_slice(), [Err(_), Ok(2)]));
    assert_eq!(summary.gpus[0].reads[0].ok, 8);
    assert_eq!(summary.gpus[1].reads[0].ok, 2);
    let (code, text, err) = sol(&["recording", "inspect"], &fixture);
    assert_eq!(code, Some(0), "{err}");
    assert!(text.contains("recovered") && !text.contains("private driver text"));
}

#[test]
fn extract_keeps_only_whole_polls_and_replays_at_original_times() {
    check_fixture(Inputs::Single);
}

#[test]
fn extract_spans_linked_segments_in_reverse_input_order() {
    check_fixture(Inputs::Reversed);
}

#[test]
fn extract_inherits_the_latest_capabilities_even_when_the_clock_ties() {
    use sol_core::{
        Backend, DeviceError,
        recording::{Recording, SEGMENT_LIMIT, replay::Replay},
    };
    let dir = tempfile::tempdir().unwrap();
    let machine = machine::Machine::with(&["sim:secret"]);
    let input = dir.path().join("lost.json");
    let parts = machine::capture(&machine, 5, SEGMENT_LIMIT, |second, machine| {
        if second == 1 {
            machine.fail("sim:secret");
        }
    });
    fs::write(&input, &parts[0]).unwrap();
    // At second 3 rediscovery still lists the GPU, but reading its capabilities fails.
    let clip = |from: &str, to: &str| {
        let out = dir.path().join(format!("clip-{from}.json"));
        let result = extract(std::slice::from_ref(&input), from, to, &out);
        assert!(result.status.success(), "{result:?}");
        let doc = Recording::from_json(&fs::read(out).unwrap()).unwrap();
        Replay::new(doc.scripts().unwrap().remove(0).script)
    };
    let lost = clip("4", "5");
    let devices = lost.backend().devices().unwrap();
    let gpu = &devices[0];
    assert!(matches!(gpu.capabilities(), Err(DeviceError::Lost)));
    assert!(gpu.telemetry().is_err());
    assert!(gpu.tuning_state().is_err());
    assert!(gpu.fan_targets().is_err());
    lost.finish().unwrap();

    // Discovery and the first poll both started at zero. Capabilities are still optional.
    let first = clip("0", "1");
    let devices = first.backend().devices().unwrap();
    devices[0].telemetry().unwrap();
    devices[0].tuning_state().unwrap();
    devices[0].fan_targets().unwrap();
    first.finish().unwrap();
}

#[test]
fn extract_refuses_invalid_or_missing_evidence_before_publication() {
    let dir = tempfile::tempdir().unwrap();
    let files = timed_files(dir.path(), 100_000);
    let out = dir.path().join("fixture.json");
    for (from, to, reason) in [
        ("2", "2", "--from"),
        ("3", "1", "--from"),
        ("6", "9", "no samples"),
        ("bad", "4", "--from"),
        ("0", "18446744073709551615", "--to"),
    ] {
        let result = extract(&files, from, to, &out);
        assert!(!result.status.success(), "{from} to {to}");
        assert!(String::from_utf8_lossy(&result.stderr).contains(reason), "{result:?}");
        assert!(!out.exists());
    }
    let duplicate = [files[0].clone(), files[0].clone()];
    assert!(!extract(&duplicate, "1", "3", &out).status.success());
    assert!(!out.exists());
    assert!(extract(&files, "1", "3", &out).status.success());
    let original = fs::read(&out).unwrap();
    assert!(!extract(&files, "2", "4", &out).status.success());
    assert_eq!(fs::read(&out).unwrap(), original);
    let other = dir.path().join("other.json");
    assert!(!extract(&[out], "1", "2", &other).status.success());
    let text = fs::read_to_string(&files[0]).unwrap().replace("simulated", "private-host");
    fs::write(&files[0], text).unwrap();
    let result = extract(&files, "1", "3", &other);
    assert!(!result.status.success());
    assert!(!String::from_utf8_lossy(&result.stderr).contains("private-host"));
    assert!(!other.exists());
}

enum Inputs {
    Single,
    Reversed,
}

fn check_fixture(inputs: Inputs) {
    use sol_core::{
        Backend,
        recording::{Recording, replay::Replay},
    };
    use std::time::Duration;
    let dir = tempfile::tempdir().unwrap();
    let files = timed_files(dir.path(), 100_000);
    let out = dir.path().join("fixture.json");
    let source: serde_json::Value = serde_json::from_slice(&fs::read(&files[0]).unwrap()).unwrap();
    let files = if matches!(inputs, Inputs::Reversed) {
        let mut two = source.clone();
        two["samples"].as_array_mut().unwrap().truncate(2);
        let mut paths = timed_files(dir.path(), serde_json::to_vec_pretty(&two).unwrap().len() + 200);
        assert_eq!(paths.len(), 2);
        paths.reverse();
        paths
    } else {
        files
    };
    let result = extract(&files, "1", "3", &out);
    assert!(result.status.success(), "{result:?}");
    let text = fs::read_to_string(&out).unwrap();
    assert!(!text.contains("private-device"));
    let mut source: serde_json::Value =
        serde_json::from_slice(&fs::read(files.last().unwrap()).unwrap()).unwrap();
    let last: serde_json::Value = serde_json::from_slice(&fs::read(&files[0]).unwrap()).unwrap();
    if matches!(inputs, Inputs::Reversed) {
        source["samples"].as_array_mut().unwrap().extend_from_slice(last["samples"].as_array().unwrap());
    }
    let fixture: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(fixture["recording_id"], source["recording_id"]);
    assert_eq!(fixture["selection"]["source_sha256"], last["sha256"]);
    assert_eq!(fixture["selection"]["last_segment"], last["segment"]);
    assert_eq!(fixture["samples"], serde_json::json!([source["samples"][1], source["samples"][2]]));
    let recording = Recording::from_json(text.as_bytes()).unwrap();
    assert!(!recording.summary().whole());
    for command in ["inspect", "validate"] {
        let (code, stdout, err) = sol(&["recording", command], &out);
        assert_eq!(code, Some(0), "{err}");
        assert!(stdout.contains("selection [1, 3)"), "{stdout}");
    }
    let replay = Replay::new(recording.scripts().unwrap().remove(0).script);
    let devices = replay.backend().devices().unwrap();
    for second in [1, 2] {
        devices[0].telemetry().unwrap();
        devices[0].tuning_state().unwrap();
        devices[0].fan_targets().unwrap();
        assert_eq!(replay.now(), Duration::from_secs(second));
    }
    replay.finish().unwrap();
}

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

/// A simulated recording forced to rotate, as its segments' paths in order.
fn rotated(dir: &Path, name: &str) -> Vec<std::path::PathBuf> {
    let first = dir.join(format!("{name}.json"));
    let (code, _, err) = sol(
        &[
            "record",
            "--simulate",
            "1",
            "--duration",
            "2",
            "--interval-ms",
            "250",
            "--segment-bytes",
            "6000",
            "--out",
        ],
        &first,
    );
    assert_eq!(code, Some(0), "{err}");
    let mut segments = vec![first];
    while let Some(next) =
        Some(dir.join(format!("{name}.{}.json", segments.len() + 1))).filter(|p| p.exists())
    {
        segments.push(next);
    }
    assert!(segments.len() >= 3, "{segments:?}");
    segments
}

fn sol_files(args: &[&str], files: &[std::path::PathBuf]) -> (Option<i32>, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_sol")).args(args).args(files).output().unwrap();
    let text = |b: Vec<u8>| String::from_utf8(b).unwrap();
    (out.status.code(), text(out.stdout), text(out.stderr))
}

#[test]
fn a_publish_failure_reports_only_the_retained_endpoints_and_preserves_the_fourth_segment() {
    use std::io::{BufRead, BufReader};

    let dir = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_sol"))
        .current_dir(dir.path())
        .args([
            "record",
            "--simulate",
            "1",
            "--duration",
            "10",
            "--interval-ms",
            "250",
            "--segment-bytes",
            "6000",
            "--out",
            "my capture.json",
        ])
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // The first publication confirms that the initial check for old files has passed.
    let mut progress = BufReader::new(child.stderr.take().unwrap()).lines();
    assert_eq!(progress.next().unwrap().unwrap(), "wrote my capture.json");
    let taken = dir.path().join("my capture.4.json");
    fs::File::create_new(&taken).unwrap();
    let stderr = progress.collect::<Result<Vec<_>, _>>().unwrap().join("\n");
    assert!(!child.wait().unwrap().success(), "{stderr}");
    // Progress names every segment. Only the final diagnostic must stay bounded.
    let (_, error) = stderr.split_once("recording stopped:").unwrap_or_else(|| panic!("{stderr}"));
    assert!(error.contains("storage failed while publishing my capture.4.json"), "{error}");
    assert!(error.contains(r#"kept: "my capture.json" through "my capture.3.json""#), "{error}");
    assert!(!error.contains("my capture.2.json"), "{error}");
    assert!(error.contains(r#"sol recording validate "my capture.4.json.partial""#), "{error}");
    assert_eq!(fs::metadata(taken).unwrap().len(), 0);
    let kept = ["my capture.json", "my capture.2.json", "my capture.3.json", "my capture.4.json.partial"]
        .map(|name| dir.path().join(name));
    let (code, _, err) = sol_files(&["recording", "validate"], &kept);
    assert_eq!(code, Some(0), "{err}");
}

#[test]
fn a_rotated_recording_validates_whole_and_by_segment() {
    let dir = tempfile::tempdir().unwrap();
    let segments = rotated(dir.path(), "capture");
    let last = segments.len();

    // Given in any order, every segment is the whole recording.
    let mut shuffled = segments.clone();
    shuffled.reverse();
    let (code, out, err) = sol_files(&["recording", "validate"], &shuffled);
    assert_eq!(code, Some(0), "{err}");
    assert!(out.contains(&format!("{last} files: valid recording rec:")), "{out}");
    assert!(out.contains(&format!("segments 1 to {last}")), "{out}");
    assert!(out.contains("complete"), "{out}");
    assert!(out.contains("links to the checksum of the one before"), "{out}");
    assert!(!out.contains("part of a recording"), "{out}");

    // One later segment stands alone, and says it's only part of the run.
    let (code, out, err) = sol(&["recording", "validate"], &segments[1]);
    assert_eq!(code, Some(0), "{err}");
    assert!(out.contains("segment 2,"), "{out}");
    assert!(out.contains("This is part of a recording, not all of it: segment 1 isn't here"), "{out}");
    assert!(out.contains("it continues in segment 3, which isn't here"), "{out}");
    let (code, out, err) = sol(&["recording", "inspect"], &segments[1]);
    assert_eq!(code, Some(0), "{err}");
    assert!(out.contains("Segments: 2\n"), "{out}");
    assert!(out.contains("inherited from segment 1"), "{out}");
    assert!(out.contains("into the recording"), "{out}");

    // So does a run of them from a later segment to the end.
    let (code, out, err) = sol_files(&["recording", "inspect"], &segments[1..]);
    assert_eq!(code, Some(0), "{err}");
    assert!(out.contains(&format!("Segments: 2 to {last}\n")), "{out}");
    assert!(out.contains("part of a recording, not all of it: segment 1 isn't here."), "{out}");

    let (code, out, err) = sol_files(&["recording", "inspect"], &segments);
    assert_eq!(code, Some(0), "{err}");
    assert!(out.contains(&format!("Segments: 1 to {last} (the whole recording)\n")), "{out}");
}

#[test]
fn a_gap_or_another_recording_in_a_sequence_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let a = rotated(dir.path(), "a");
    let b = rotated(dir.path(), "b");

    let gap = [a[0].clone(), a[2].clone()];
    let (code, out, err) = sol_files(&["recording", "validate"], &gap);
    assert_eq!(code, Some(1), "{out}");
    assert!(out.is_empty(), "{out}");
    assert!(err.contains("aren't one recording's consecutive segments"), "{err}");
    assert!(err.contains("segment 2 is missing between"), "{err}");

    let mixed = [a[0].clone(), b[1].clone()];
    let (code, _, err) = sol_files(&["recording", "inspect"], &mixed);
    assert_eq!(code, Some(1));
    assert!(err.contains("is from a different recording than"), "{err}");

    // A damaged segment is named before any sequence check.
    let mut text = fs::read_to_string(&a[1]).unwrap();
    text = text.replacen("\"power_limit\": 320000", "\"power_limit\": 330000", 1);
    fs::write(&a[1], text).unwrap();
    let (code, _, err) = sol_files(&["recording", "validate"], &a);
    assert_eq!(code, Some(1));
    assert!(err.contains("a.2.json isn't a valid recording"), "{err}");
    assert!(err.contains("SHA-256"), "{err}");
}

#[test]
fn a_later_segment_replays_on_its_own() {
    use sol_core::{
        Backend,
        recording::{Recording, Sequence, replay::Replay},
    };
    let dir = tempfile::tempdir().unwrap();
    let segments = rotated(dir.path(), "capture");
    let read = |path: &Path| Recording::from_json(&fs::read(path).unwrap()).unwrap();

    let later = read(&segments[1]);
    let samples = later.summary().samples;
    let replay = Replay::new(later.scripts().unwrap().remove(0).script);
    let devices = replay.backend().devices().unwrap();
    assert_eq!(devices.len(), 1);
    for _ in 0..samples {
        let telemetry = devices[0].telemetry().unwrap();
        assert!(telemetry.gpu_temp.is_some());
        assert_eq!(devices[0].tuning_state().unwrap().power_limit.unwrap().0, 320_000);
        assert_eq!(devices[0].fan_targets().unwrap().len(), 2);
    }
    replay.finish().unwrap();

    // And from that segment to the end of the recording, across the boundaries.
    let parts = segments[1..].iter().map(|p| (p.display().to_string(), read(p))).collect();
    let suffix = Sequence::new(parts).unwrap();
    let samples = suffix.summary().samples;
    let replay = Replay::new(suffix.scripts().unwrap().remove(0).script);
    let devices = replay.backend().devices().unwrap();
    for _ in 0..samples {
        devices[0].telemetry().unwrap();
        devices[0].tuning_state().unwrap();
        devices[0].fan_targets().unwrap();
    }
    replay.finish().unwrap();
}

#[test]
fn inspect_says_when_discovery_ran_again_after_a_gpu_was_lost() {
    let machine = machine::Machine::with(&["sim:secret-0", "sim:secret-1"]);
    let [text] = machine::capture(&machine, 20, sol_core::recording::SEGMENT_LIMIT, |s, m| match s {
        5 => m.lose("sim:secret-1"),
        7 => m.fail_discovery(true),
        8 => m.fail_discovery(false),
        15 => m.restore("sim:secret-1"),
        _ => {}
    })
    .try_into()
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lost.json");
    fs::write(&path, text).unwrap();
    let (code, out, err) = sol(&["recording", "inspect"], &path);
    assert_eq!(code, Some(0), "{err}");
    let line = "simulated: started, discovered 2 GPUs; after a GPU was lost, discovery ran again 3 times, 1 failed\n";
    assert!(out.contains(line), "{out}");

    // Lost at 5 and back at 6, so one run of discovery at 7 finds it.
    let machine = machine::Machine::with(&["sim:secret-0", "sim:secret-1"]);
    let [text] = machine::capture(&machine, 9, sol_core::recording::SEGMENT_LIMIT, |s, m| match s {
        5 => m.lose("sim:secret-1"),
        6 => m.restore("sim:secret-1"),
        _ => {}
    })
    .try_into()
    .unwrap();
    fs::write(&path, text).unwrap();
    let (code, out, err) = sol(&["recording", "inspect"], &path);
    assert_eq!(code, Some(0), "{err}");
    let line =
        "simulated: started, discovered 2 GPUs; after a GPU was lost, discovery ran again once, 0 failed\n";
    assert!(out.contains(line), "{out}");
}

#[test]
fn a_continuous_capture_has_no_duration_and_an_unusable_budget_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("capture.json");
    let (code, _, err) =
        sol(&["record", "--simulate", "1", "--continuous", "--duration", "5", "--out"], &path);
    assert_eq!(code, Some(2), "{err}");
    assert!(err.contains("--continuous") && err.contains("--duration"), "{err}");
    // A budget that can't hold two 32 MiB segments, refused before anything is captured.
    let (code, _, err) =
        sol(&["record", "--simulate", "1", "--continuous", "--max-storage-mib", "63", "--out"], &path);
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("--max-storage-mib 63 can't be used") && err.contains("at least 64 MiB"), "{err}");
    assert!(!path.exists());
}

#[test]
fn rolling_retention_keeps_the_newest_segments_which_validate_as_a_discarded_prefix() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("capture.json");
    // 64 simulated GPUs make a sample about 100 KB and a segment holds one, so a 1 MiB budget
    // holds about five: four seconds of polls, about 16, pass it even on a slow runner.
    let (code, _, err) = sol(
        &[
            "record",
            "--simulate",
            "64",
            "--duration",
            "4",
            "--interval-ms",
            "250",
            "--segment-bytes",
            "262144",
            "--max-storage-mib",
            "1",
            "--out",
        ],
        &first,
    );
    assert_eq!(code, Some(0), "{err}");
    assert!(
        err.contains("capture.json to stay within the storage budget"),
        "capture wrote too few segments to need a deletion (a slow runner skips polls): {err}"
    );
    assert!(!first.exists(), "segment 1 was discarded");
    let mut kept: Vec<_> = fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().path()).collect();
    kept.sort();
    assert!(!kept.is_empty(), "{kept:?}");
    let held: u64 = kept.iter().map(|p| fs::metadata(p).unwrap().len()).sum();
    assert!(held <= 1 << 20, "{held} bytes kept");
    let (code, out, err) = sol_files(&["recording", "validate"], &kept);
    assert_eq!(code, Some(0), "{err}");
    assert!(out.contains("discarded by rolling retention, to stay within a 1 MiB storage budget"), "{out}");
    let (code, out, err) = sol_files(&["recording", "inspect"], &kept);
    assert_eq!(code, Some(0), "{err}");
    assert!(out.contains("Rolling retention: kept within a 1 MiB storage budget"), "{out}");
}

/// `sol` with these arguments, its exit code, stdout and stderr.
fn sol_run(args: &[&std::ffi::OsStr]) -> (Option<i32>, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_sol")).args(args).output().unwrap();
    let text = |b: Vec<u8>| String::from_utf8(b).unwrap();
    (out.status.code(), text(out.stdout), text(out.stderr))
}

fn recover(partial: &Path, out: &Path) -> (Option<i32>, String, String) {
    sol_run(&[
        "recording".as_ref(),
        "recover".as_ref(),
        partial.as_os_str(),
        "--out".as_ref(),
        out.as_os_str(),
    ])
}

#[test]
fn a_killed_capture_leaves_a_partial_file_whose_samples_recover() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("capture.json");
    let partial = dir.path().join("capture.json.partial");
    /// Ends the capture however the test ends, a failed assertion included: it never stops on
    /// its own.
    struct Killed(std::process::Child);
    impl Drop for Killed {
        fn drop(&mut self) {
            let _killed = self.0.kill();
            let _waited = self.0.wait();
        }
    }
    let child = Killed(
        Command::new(env!("CARGO_BIN_EXE_sol"))
            .args(["record", "--simulate", "2", "--continuous", "--interval-ms", "250", "--out"])
            .arg(&first)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap(),
    );
    // Wait for a few samples to be written, then end it as a crash would: no chance to finish.
    let started = std::time::Instant::now();
    loop {
        let held = fs::read(&partial).ok().and_then(|b| sol_core::recording::Recording::recover(&b).ok());
        if held.is_some_and(|r| r.samples >= 3) {
            break;
        }
        assert!(started.elapsed().as_secs() < 30, "the capture never wrote three samples");
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    drop(child);
    assert!(!first.exists(), "a killed capture published its segment");
    let left = fs::read(&partial).unwrap();
    assert!(!String::from_utf8_lossy(&left).contains("sim:"), "a raw ID reached the partial file");

    // Capture refuses to start over it, and says how to recover it.
    let (code, _, err) =
        sol(&["record", "--simulate", "1", "--duration", "1", "--interval-ms", "250", "--out"], &first);
    assert_ne!(code, Some(0));
    assert!(err.contains("capture.json.partial is left from an earlier capture"), "{err}");
    assert!(err.contains("sol recording recover"), "{err}");

    let recovered = dir.path().join("recovered.json");
    let (code, out, err) = recover(&partial, &recovered);
    assert_eq!(code, Some(0), "{err}");
    assert!(out.contains("recovered.json: recovered"), "{out}");
    assert!(out.contains("its end was lost"), "{out}");
    assert!(out.contains("capture.json.partial is left as it was"), "{out}");
    assert_eq!(fs::read(&partial).unwrap(), left, "recovery changed the partial file");
    assert!(!fs::read_to_string(&recovered).unwrap().contains("sim:"));

    let (code, out, err) = sol(&["recording", "validate"], &recovered);
    assert_eq!(code, Some(0), "{err}");
    assert!(out.contains("recovered: capture stopped before finishing this segment"), "{out}");
    assert!(out.contains("This is part of a recording, not all of it"), "{out}");
    let (code, out, err) = sol(&["recording", "inspect"], &recovered);
    assert_eq!(code, Some(0), "{err}");
    assert!(out.contains("recovered"), "{out}");
}

#[test]
fn recovery_never_replaces_a_file_and_refuses_what_it_cant_recover() {
    let dir = tempfile::tempdir().unwrap();
    let finished = recorded(dir.path());
    let text = fs::read_to_string(&finished).unwrap();
    // The segment as it stood before its ending was written.
    let partial = dir.path().join("cut.json.partial");
    fs::write(&partial, &text[..text.find("\n  ],\n  \"stop\"").unwrap()]).unwrap();

    let taken = dir.path().join("taken.json");
    fs::write(&taken, "someone else's").unwrap();
    let (code, _, err) = recover(&partial, &taken);
    assert_ne!(code, Some(0));
    assert!(err.contains("taken.json already exists"), "{err}");
    assert_eq!(fs::read_to_string(&taken).unwrap(), "someone else's");

    let out = dir.path().join("new.json");
    let (code, stdout, err) = recover(&partial, &out);
    assert_eq!(code, Some(0), "{err}");
    assert!(stdout.contains("nothing it wrote was left out"), "{stdout}");
    let (code, _, err) = recover(&partial, &out);
    assert_ne!(code, Some(0), "recovered twice into the same file");
    assert!(err.contains("already exists"), "{err}");

    // A finished segment, and a file that isn't one at all.
    let (code, _, err) = recover(&finished, &dir.path().join("again.json"));
    assert_ne!(code, Some(0));
    assert!(err.contains("was finished"), "{err}");
    let junk = dir.path().join("junk.partial");
    fs::write(&junk, "not a recording").unwrap();
    let (code, _, err) = recover(&junk, &dir.path().join("junk.json"));
    assert_ne!(code, Some(0));
    assert!(err.contains("nothing could be recovered from") && err.contains("nothing to recover"), "{err}");
    assert!(
        err.contains("junk.partial is left as it was") && err.contains("delete it or move it away"),
        "{err}"
    );
    assert!(!dir.path().join("junk.json").exists() && !dir.path().join("again.json").exists());
}

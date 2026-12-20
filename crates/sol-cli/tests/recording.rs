//! `sol recording inspect` and `validate` on files `sol record` made from simulated GPUs.
#![allow(clippy::unwrap_used)]
#[path = "../../sol-core/tests/common/machine.rs"]
mod machine;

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

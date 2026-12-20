//! `sol record` keeps reading every GPU when one is lost, and runs discovery again on that GPU's
//! backend after 2, 4, 8 and 16 seconds and then every 30, until it returns. A returning GPU keeps
//! its pseudonym. Driven on virtual time, so nothing here sleeps.
#![allow(clippy::unwrap_used)]
#[path = "common/machine.rs"]
mod machine;

use machine::{Look, Machine};
use serde_json::Value;
use sol_core::{
    Backend, GpuDevice, Vendor,
    recording::{BackendScript, Recording, SEGMENT_LIMIT, replay::Replay},
};
use std::collections::HashMap;

/// Capture `machine` into one segment, check it, and read it as JSON.
fn record(machine: &Machine, last: u64, events: impl FnMut(u64, &Machine)) -> Value {
    checked(machine, last, events).0
}

/// Capture `machine` into one segment, and read it both as JSON and as a checked recording.
fn checked(machine: &Machine, last: u64, events: impl FnMut(u64, &Machine)) -> (Value, Recording) {
    let [text] = machine::capture(machine, last, SEGMENT_LIMIT, events).try_into().unwrap();
    let recording = Recording::from_json(text.as_bytes()).unwrap_or_else(|e| panic!("{e}"));
    (serde_json::from_str(&text).unwrap(), recording)
}

/// Each GPU's pseudonym, in discovery order.
fn pseudonyms(doc: &Value) -> Vec<String> {
    let devices = doc["backends"][0]["devices"].as_array().unwrap();
    devices.iter().map(|card| card["info"]["value"]["id"].as_str().unwrap().to_owned()).collect()
}

/// Each discovery run again: the second it ran at, and what it found.
fn rediscoveries(doc: &Value) -> Vec<(u64, Value)> {
    let polls = doc["samples"].as_array().unwrap();
    let all = polls.iter().flat_map(|poll| poll["rediscoveries"].as_array().into_iter().flatten());
    all.map(|r| (r["discovery"]["start_ns"].as_u64().unwrap() / 1_000_000_000, r.clone())).collect()
}

#[test]
fn a_lost_gpu_is_sought_again_after_2_4_8_16_and_then_every_30_seconds() {
    let machine = Machine::with(&["sim:secret-0", "sim:secret-1"]);
    let doc = record(&machine, 100, |s, m| {
        if s == 10 {
            m.lose("sim:secret-1");
        }
    });
    let ids = pseudonyms(&doc);
    let attempts = rediscoveries(&doc);
    let seconds: Vec<u64> = attempts.iter().map(|(s, _)| *s).collect();
    assert_eq!(seconds, [12, 16, 24, 40, 70, 100]);
    for (_, attempt) in &attempts {
        assert_eq!(attempt["backend"], "simulated");
        assert_eq!(attempt["discovery"]["value"]["Ok"], serde_json::json!([ids[0]]));
        assert_eq!(attempt["refreshed"], serde_json::json!([]));
    }
    // Every poll reads both GPUs once: the healthy one as before, the lost one to no avail.
    let polls = doc["samples"].as_array().unwrap();
    assert_eq!(polls.len(), 101);
    for (s, poll) in polls.iter().enumerate() {
        let readings = poll["readings"].as_array().unwrap();
        let read: Vec<&Value> = readings.iter().map(|r| &r["id"]).collect();
        assert_eq!(read, [&ids[0], &ids[1]], "second {s}");
        assert!(readings[0]["telemetry"]["value"]["Ok"].is_object(), "second {s}");
        let lost = readings[1]["telemetry"]["value"]["Err"] == "lost";
        assert_eq!(lost, s >= 10, "second {s}");
    }
}

#[test]
fn a_returning_gpu_keeps_its_pseudonym_and_is_read_through_its_new_handle() {
    let machine = Machine::with(&["sim:secret-0", "sim:secret-1"]);
    let (doc, recording) = checked(&machine, 40, |s, m| match s {
        5 => m.lose("sim:secret-1"),
        7 => m.fail_discovery(true),
        8 => m.fail_discovery(false),
        15 => m.restore("sim:secret-1"),
        _ => {}
    });
    let ids = pseudonyms(&doc);
    let attempts = rediscoveries(&doc);
    let seconds: Vec<u64> = attempts.iter().map(|(s, _)| *s).collect();
    // Lost at 5: tried at 7 (discovery fails), 11 (still missing) and 19, when it's back.
    assert_eq!(seconds, [7, 11, 19]);
    let summary = &recording.summary().backends[0];
    assert_eq!(summary.rediscoveries, [Err("not ready"), Ok(1), Ok(2)]);
    assert_eq!(attempts[0].1["discovery"]["value"]["Err"], "not_ready");
    assert_eq!(attempts[1].1["discovery"]["value"]["Ok"], serde_json::json!([ids[0]]));
    let back = &attempts[2].1;
    assert_eq!(back["discovery"]["value"]["Ok"], serde_json::json!([ids[0], ids[1]]));
    // Only the returning GPU's context is read again; the healthy one isn't taken twice.
    let refreshed = back["refreshed"].as_array().unwrap();
    assert_eq!(refreshed.len(), 1);
    assert_eq!(refreshed[0]["info"]["value"]["id"], ids[1]);
    assert!(refreshed[0]["capabilities"]["value"]["Ok"].is_object());
    for (s, poll) in doc["samples"].as_array().unwrap().iter().enumerate() {
        let readings = poll["readings"].as_array().unwrap();
        assert_eq!(readings.len(), 2, "second {s}");
        assert_eq!(readings[1]["id"], ids[1], "second {s}");
        let lost = readings[1]["telemetry"]["value"]["Err"] == "lost";
        assert_eq!(lost, (5..19).contains(&s), "second {s}");
    }
}

#[test]
fn a_gpu_never_seen_before_is_recorded_but_not_sampled() {
    let machine = Machine::with(&["sim:secret-0", "sim:secret-1"]);
    let doc = record(&machine, 10, |s, m| match s {
        3 => m.lose("sim:secret-1"),
        4 => m.plug("sim:secret-9"),
        _ => {}
    });
    let ids = pseudonyms(&doc);
    let attempts = rediscoveries(&doc);
    let seconds: Vec<u64> = attempts.iter().map(|(s, _)| *s).collect();
    assert_eq!(seconds, [5, 9]);
    let mut newcomer = None;
    for (_, attempt) in &attempts {
        let listed = attempt["discovery"]["value"]["Ok"].as_array().unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0], ids[0]);
        assert!(!ids.contains(&listed[1].as_str().unwrap().to_owned()));
        // The same pseudonym each time it's listed, with its context read each time.
        assert_eq!(*newcomer.get_or_insert(listed[1].clone()), listed[1]);
        let refreshed = attempt["refreshed"].as_array().unwrap();
        assert_eq!(refreshed.len(), 1);
        assert_eq!(refreshed[0]["info"]["value"]["id"], listed[1]);
    }
    for poll in doc["samples"].as_array().unwrap() {
        let read: Vec<&Value> = poll["readings"].as_array().unwrap().iter().map(|r| &r["id"]).collect();
        assert_eq!(read, [&ids[0], &ids[1]]);
    }
}

#[test]
fn two_captures_of_one_machine_share_no_identity() {
    let machine = Machine::with(&["sim:secret-0", "sim:secret-1"]);
    let lose = |s: u64, m: &Machine| {
        if s == 1 {
            m.lose("sim:secret-1");
        } else if s == 2 {
            m.restore("sim:secret-1");
        }
    };
    let first = record(&machine, 4, lose);
    let second = record(&machine, 4, lose);
    assert_ne!(first["recording_id"], second["recording_id"]);
    let (a, b) = (pseudonyms(&first), pseudonyms(&second));
    assert!(a.iter().all(|id| !b.contains(id)), "{a:?} and {b:?}");
    // Within one capture, the GPU that returned kept its pseudonym.
    let back = &rediscoveries(&first)[0].1;
    assert_eq!(back["discovery"]["value"]["Ok"], serde_json::json!([a[0], a[1]]));
}

/// Replay `scripts` by doing what `polls` show the recorder did, but with the backends, and the
/// GPUs in each poll, taken in the reverse of the order they were recorded in. Discovery and each
/// GPU's capabilities come first, as code that adopts its GPUs would read them.
fn replay_in_reverse(scripts: Vec<BackendScript>, polls: &[Value]) {
    let replays: Vec<(String, Replay)> =
        scripts.into_iter().map(|b| (b.backend, Replay::new(b.script))).collect();
    let replay_of = |name: &Value| &replays.iter().find(|(backend, _)| name == backend.as_str()).unwrap().1;
    let mut devices: HashMap<String, Box<dyn GpuDevice>> = HashMap::new();
    for (_, replay) in replays.iter().rev() {
        for gpu in replay.backend().devices().unwrap() {
            gpu.capabilities().unwrap();
            devices.insert(gpu.info().id.0.clone(), gpu);
        }
    }
    for poll in polls {
        let retries = poll["rediscoveries"].as_array().into_iter().flatten();
        for retry in retries.collect::<Vec<_>>().into_iter().rev() {
            let found = replay_of(&retry["backend"]).backend().devices();
            let Some(listed) = retry["discovery"]["value"]["Ok"].as_array() else {
                assert!(found.is_err());
                continue;
            };
            let found = found.unwrap();
            let ids: Vec<&str> = found.iter().map(|gpu| gpu.info().id.0.as_str()).collect();
            assert_eq!(ids, listed.iter().map(|id| id.as_str().unwrap()).collect::<Vec<_>>());
            for gpu in found {
                devices.insert(gpu.info().id.0.clone(), gpu);
            }
            for card in retry["refreshed"].as_array().unwrap().iter().rev() {
                let gpu = &devices[card["info"]["value"]["id"].as_str().unwrap()];
                assert!(gpu.capabilities().is_ok());
            }
        }
        for reading in poll["readings"].as_array().unwrap().iter().rev() {
            let gpu = &devices[reading["id"].as_str().unwrap()];
            let lost = reading["telemetry"]["value"]["Err"] == "lost";
            assert_eq!(gpu.telemetry().is_err(), lost);
            gpu.tuning_state().ok();
            gpu.fan_targets().ok();
        }
    }
    for (backend, replay) in &replays {
        replay.finish().unwrap_or_else(|e| panic!("{backend}: {e}"));
    }
}

const NVIDIA: Look = Look {
    label: "nvidia-nvml",
    vendor: Vendor::Nvidia,
    name: "NVIDIA GeForce RTX 4090",
    architecture: "Ada",
};
const AMD: Look =
    Look { label: "amd-adlx", vendor: Vendor::Amd, name: "AMD Radeon RX 7900 XTX", architecture: "RDNA 3" };

#[test]
fn discovery_run_again_replays_with_gpus_and_backends_read_in_another_order() {
    let nvidia = Machine::hardware(NVIDIA, &["nvml:secret-0", "nvml:secret-1"]);
    let amd = Machine::hardware(AMD, &["adlx:secret-0"]);
    let [text] = machine::capture_all(&[nvidia.clone(), amd], 10, SEGMENT_LIMIT, |s| match s {
        3 => nvidia.lose("nvml:secret-1"),
        4 => nvidia.plug("nvml:secret-7"),
        6 => nvidia.restore("nvml:secret-1"),
        _ => {}
    })
    .try_into()
    .unwrap();
    let recording = Recording::from_json(text.as_bytes()).unwrap_or_else(|e| panic!("{e}"));
    let doc: Value = serde_json::from_str(&text).unwrap();
    let seconds: Vec<u64> = rediscoveries(&doc).iter().map(|(s, _)| *s).collect();
    assert_eq!(seconds, [5, 9]);
    let scripts = recording.scripts().unwrap();
    assert_eq!(scripts.len(), 2);
    replay_in_reverse(scripts, doc["samples"].as_array().unwrap());
}

#[test]
fn a_later_segment_replays_discovery_run_again_on_its_own() {
    let machine = Machine::with(&["sim:secret-0", "sim:secret-1"]);
    let texts = machine::capture(&machine, 14, 16 * 1024, |s, m| match s {
        2 => m.lose("sim:secret-1"),
        5 => m.restore("sim:secret-1"),
        _ => {}
    });
    // The segment where GPU 2 returns, which isn't segment 1.
    let returns = |doc: &Value| {
        let polls = doc["samples"].as_array().unwrap();
        polls
            .iter()
            .flat_map(|p| p["rediscoveries"].as_array().into_iter().flatten())
            .any(|r| r["refreshed"].as_array().is_some_and(|cards| !cards.is_empty()))
    };
    let docs: Vec<Value> = texts.iter().map(|t| serde_json::from_str(t).unwrap()).collect();
    let k = docs.iter().position(returns).unwrap();
    assert!(k > 0, "GPU 2 returned in segment 1: make segments smaller");
    let recording = Recording::from_json(texts[k].as_bytes()).unwrap_or_else(|e| panic!("{e}"));
    replay_in_reverse(recording.scripts().unwrap(), docs[k]["samples"].as_array().unwrap());
}

#[test]
fn a_gpu_is_known_again_only_on_its_own_backend() {
    // Two backends whose drivers happen to give their GPUs the same identifier.
    let nvidia = Machine::hardware(NVIDIA, &["shared:secret-0"]);
    let amd = Machine::hardware(AMD, &["shared:secret-0"]);
    let [text] = machine::capture_all(&[nvidia, amd.clone()], 10, SEGMENT_LIMIT, |s| match s {
        2 => amd.lose("shared:secret-0"),
        5 => amd.restore("shared:secret-0"),
        _ => {}
    })
    .try_into()
    .unwrap();
    Recording::from_json(text.as_bytes()).unwrap_or_else(|e| panic!("{e}"));
    let doc: Value = serde_json::from_str(&text).unwrap();
    let id = |b: usize| doc["backends"][b]["devices"][0]["info"]["value"]["id"].clone();
    let attempts = rediscoveries(&doc);
    let seconds: Vec<u64> = attempts.iter().map(|(s, _)| *s).collect();
    assert_eq!(seconds, [4, 8]);
    let back = &attempts[1].1;
    assert_eq!(back["backend"], "amd-adlx");
    assert_eq!(back["discovery"]["value"]["Ok"], serde_json::json!([id(1)]));
    assert_eq!(back["refreshed"][0]["info"]["value"]["id"], id(1));
    for (s, poll) in doc["samples"].as_array().unwrap().iter().enumerate() {
        let readings = poll["readings"].as_array().unwrap();
        assert_eq!((&readings[0]["id"], &readings[1]["id"]), (&id(0), &id(1)), "second {s}");
        assert!(readings[0]["telemetry"]["value"]["Ok"].is_object(), "second {s}");
        let lost = readings[1]["telemetry"]["value"]["Err"] == "lost";
        assert_eq!(lost, (2..8).contains(&s), "second {s}");
    }
}

#[test]
fn a_second_gpu_lost_while_the_first_is_sought_is_sought_again_after_2_seconds() {
    let machine = Machine::with(&["sim:secret-0", "sim:secret-1", "sim:secret-2"]);
    let doc = record(&machine, 60, |s, m| match s {
        2 => m.lose("sim:secret-1"),
        20 => m.lose("sim:secret-2"),
        _ => {}
    });
    let seconds: Vec<u64> = rediscoveries(&doc).iter().map(|(s, _)| *s).collect();
    // GPU 2's retries at 4, 8 and 16 would wait until 32; GPU 3's loss at 20 starts again at 2 s.
    assert_eq!(seconds, [4, 8, 16, 22, 26, 34, 50]);
}

#[test]
fn a_lost_gpu_discovery_still_lists_is_read_again_and_sought_with_backoff() {
    let machine = Machine::with(&["sim:secret-0", "sim:secret-1"]);
    let doc = record(&machine, 40, |s, m| {
        if s == 2 {
            m.fail("sim:secret-1");
        }
    });
    let ids = pseudonyms(&doc);
    let attempts = rediscoveries(&doc);
    let seconds: Vec<u64> = attempts.iter().map(|(s, _)| *s).collect();
    // Listed but still lost each time, so the backoff goes on rather than starting over.
    assert_eq!(seconds, [4, 8, 16, 32]);
    for (_, attempt) in &attempts {
        assert_eq!(attempt["discovery"]["value"]["Ok"], serde_json::json!([ids[0], ids[1]]));
        let refreshed = attempt["refreshed"].as_array().unwrap();
        assert_eq!(refreshed.len(), 1);
        assert_eq!(refreshed[0]["info"]["value"]["id"], ids[1]);
        assert_eq!(refreshed[0]["capabilities"]["value"]["Err"], "lost");
    }
}

#[test]
fn a_gpu_a_backend_lists_twice_is_taken_once() {
    let machine = Machine::with(&["sim:secret-0", "sim:secret-1"]);
    let doc = record(&machine, 4, |s, m| match s {
        1 => m.lose("sim:secret-1"),
        2 => {
            m.plug("sim:secret-9");
            m.plug("sim:secret-9");
        }
        _ => {}
    });
    let ids = pseudonyms(&doc);
    let attempts = rediscoveries(&doc);
    assert_eq!(attempts.len(), 1);
    let listed = attempts[0].1["discovery"]["value"]["Ok"].as_array().unwrap().clone();
    assert_eq!(listed.len(), 2, "{listed:?}");
    assert_eq!(listed[0], ids[0]);
    assert_eq!(attempts[0].1["refreshed"].as_array().unwrap().len(), 1);
}

#[test]
fn a_gpu_lost_to_any_one_read_is_sought_again() {
    use machine::Read;
    for (read, key) in [
        (Read::Telemetry, "telemetry"),
        (Read::TuningState, "tuning_state"),
        (Read::FanTargets, "fan_targets"),
    ] {
        let machine = Machine::with(&["sim:secret-0", "sim:secret-1"]);
        let doc = record(&machine, 5, |s, m| {
            if s == 2 {
                m.lose_read("sim:secret-1", read);
            }
        });
        let reading = &doc["samples"][2]["readings"][1];
        for other in ["telemetry", "tuning_state", "fan_targets"] {
            let lost = reading[other]["value"]["Err"] == "lost";
            assert_eq!(lost, other == key, "{key}: {other} in {reading}");
        }
        let seconds: Vec<u64> = rediscoveries(&doc).iter().map(|(s, _)| *s).collect();
        assert_eq!(seconds, [4], "lost to {key}");
    }
}

#[test]
fn a_backend_stops_seeking_once_its_own_gpus_are_back_while_another_still_seeks() {
    let nvidia = Machine::hardware(NVIDIA, &["nvml:secret-0"]);
    let amd = Machine::hardware(AMD, &["adlx:secret-0"]);
    let [text] = machine::capture_all(&[nvidia.clone(), amd.clone()], 12, SEGMENT_LIMIT, |s| match s {
        1 => {
            nvidia.lose("nvml:secret-0");
            amd.lose("adlx:secret-0");
        }
        2 => amd.restore("adlx:secret-0"),
        _ => {}
    })
    .try_into()
    .unwrap();
    Recording::from_json(text.as_bytes()).unwrap_or_else(|e| panic!("{e}"));
    let doc: Value = serde_json::from_str(&text).unwrap();
    let attempts: Vec<(u64, String)> = rediscoveries(&doc)
        .into_iter()
        .map(|(s, retry)| (s, retry["backend"].as_str().unwrap().to_owned()))
        .collect();
    // AMD's GPU is back at 3, so AMD stops; NVIDIA's is still lost, so NVIDIA tries again at 7.
    let expected = [(3, "nvidia-nvml"), (3, "amd-adlx"), (7, "nvidia-nvml")];
    assert_eq!(attempts, expected.map(|(s, b)| (s, b.to_owned())));
}

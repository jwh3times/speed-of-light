//! A timed capture rotates into numbered segments. Each one stands on its own, and a run of them
//! is checked as one recording, then replayed across its boundaries.
#![allow(clippy::unwrap_used)]
#[path = "common/machine.rs"]
mod machine;

use sha2::{Digest, Sha256};
use sol_core::{
    Backend, GpuDevice, Vendor,
    recording::{
        Context, Due, Recording, Retention, SEGMENT_LIMIT, Sequence, Stop, Summarizer, TimedCapture,
    },
    sim::{SimBackend, SimConfig, SimulatedGpu},
};
use std::time::Duration;

fn sim(n: usize) -> Vec<SimulatedGpu> {
    (0..n).map(|i| SimulatedGpu::with_id(SimConfig::default(), &format!("sim:{i}"))).collect()
}

fn opened(gpus: Vec<SimulatedGpu>) -> TimedCapture {
    let mut capture = TimedCapture::default();
    capture.open("simulated", || Ok(Box::new(SimBackend::new(gpus))));
    capture
}

/// Capture `samples` polls of simulated GPUs into segments of at most `limit` bytes.
fn segments(gpus: Vec<SimulatedGpu>, samples: usize, limit: usize) -> Vec<String> {
    let mut capture = opened(gpus);
    let mut left = samples;
    let mut poll = || {
        let due = if left > 0 { Due::Sample } else { Due::Complete };
        left = left.saturating_sub(1);
        due
    };
    let mut out = Vec::new();
    loop {
        let mut bytes = Vec::new();
        let stop = capture.write_segment(&mut bytes, limit, &mut poll).unwrap();
        out.push(String::from_utf8(bytes).unwrap());
        match stop {
            Stop::Rotated => {}
            Stop::Complete | Stop::Interrupted => return out,
            Stop::SizeLimit => panic!("a sample didn't fit an empty segment"),
            Stop::Recovered => panic!("the writer never ends a segment recovered"),
        }
    }
}

/// A limit that holds two samples of one simulated GPU, in segment 1 and in later segments,
/// whose header is longer by a checksum link, but not three.
fn two_samples() -> usize {
    segments(sim(1), 2, SEGMENT_LIMIT)[0].len() + 200
}

fn json(text: &str) -> serde_json::Value {
    serde_json::from_str(text).unwrap()
}

fn read(text: &str) -> Recording {
    Recording::from_json(text.as_bytes()).unwrap()
}

/// What a sample adds to a segment: its separator and its text, as the writer indents it.
fn sample_len(sample: &serde_json::Value) -> usize {
    ",\n    ".len() + serde_json::to_string_pretty(sample).unwrap().replace('\n', "\n    ").len()
}

#[test]
fn rotation_splits_a_capture_into_linked_standalone_segments() {
    let limit = two_samples();
    let texts = segments(sim(1), 6, limit);
    assert_eq!(texts.len(), 3);
    let summaries: Vec<_> = texts.iter().map(|t| read(t).summary()).collect();
    let docs: Vec<_> = texts.iter().map(|t| json(t)).collect();
    for (i, (text, summary)) in texts.iter().zip(&summaries).enumerate() {
        let n = i as u32 + 1;
        assert!(text.len() <= limit, "segment {n} is {} bytes", text.len());
        assert_eq!(summary.segments, n..=n);
        assert_eq!(summary.samples, 2);
        assert_eq!(summary.recording_id, summaries[0].recording_id);
        assert_eq!(summary.gpus[0].id, summaries[0].gpus[0].id, "one pseudonym for the whole recording");
        assert!(!summary.whole(), "segment {n} alone isn't the whole recording");
    }
    assert!(summaries[0].recording_id.as_str().starts_with("rec:"));
    assert_eq!(
        summaries.iter().map(|s| s.stop).collect::<Vec<_>>(),
        [Stop::Rotated, Stop::Rotated, Stop::Complete]
    );
    assert_eq!(
        summaries.iter().map(|s| s.context).collect::<Vec<_>>(),
        [Context::Observed, Context::Inherited, Context::Inherited]
    );
    assert_eq!(docs[0]["context"], "observed");
    assert_eq!(docs[1]["context"], "inherited");
    assert!(docs[0]["previous_sha256"].is_null());
    for pair in docs.windows(2) {
        assert_eq!(pair[1]["previous_sha256"], pair[0]["sha256"]);
        // Later segments carry segment 1's discovery, so each can be read alone.
        assert_eq!(pair[1]["backends"], docs[0]["backends"]);
    }
    // One timeline: a later segment begins where its first sample was taken, after the last
    // segment's samples.
    assert_eq!(summaries[0].starts_at, Duration::ZERO);
    assert!(summaries[1].starts_at > summaries[0].span);
    assert!(summaries[2].starts_at > summaries[1].starts_at + summaries[1].span);
}

#[test]
fn rotation_never_exceeds_the_limit_and_never_rotates_early() {
    let base = two_samples();
    for limit in (base - 1000..base + 3000).step_by(137) {
        let texts = segments(sim(1), 8, limit);
        let docs: Vec<_> = texts.iter().map(|t| json(t)).collect();
        let held: usize = docs.iter().map(|d| d["samples"].as_array().unwrap().len()).sum();
        assert_eq!(held, 8, "limit {limit}: every sample is kept");
        for (i, text) in texts.iter().enumerate() {
            assert!(text.len() <= limit, "limit {limit}: segment {} is {} bytes", i + 1, text.len());
            assert!(!docs[i]["samples"].as_array().unwrap().is_empty());
            read(text);
            if let Some(next) = docs.get(i + 1) {
                // The next sample didn't fit: with it, and ending `interrupted` (the longest
                // way to end, four bytes longer than `rotated`), the segment would have passed
                // the limit.
                assert!(
                    text.len() + sample_len(&next["samples"][0]) + 4 > limit,
                    "limit {limit}: segment {} rotated early",
                    i + 1
                );
            }
        }
    }
}

#[test]
fn a_sample_too_large_for_an_empty_segment_stops_capture() {
    let mut capture = opened(sim(1));
    let mut polled = 0;
    // The smallest limit that holds the header and an empty segment's ending.
    let mut limit = 0;
    let (stop, bytes) = loop {
        let mut bytes = Vec::new();
        match capture.write_segment(&mut bytes, limit, || {
            polled += 1;
            Due::Sample
        }) {
            Ok(stop) => break (stop, bytes),
            Err(e) => {
                assert!(e.to_string().contains("exceeds the recording size limit"), "{e}");
                assert!(bytes.is_empty(), "a refused segment writes nothing");
                limit += 1;
            }
        }
    };
    assert_eq!(stop, Stop::SizeLimit);
    // The limit holds the longest ending, `interrupted`, one byte longer than `size_limit`.
    assert_eq!(bytes.len() + 1, limit, "the header and an empty segment's longest ending fill it");
    assert_eq!(polled, 1);
    let summary = Recording::from_json(&bytes).unwrap().summary();
    assert_eq!((summary.stop, summary.samples), (Stop::SizeLimit, 0));
}

/// Edit a segment as JSON. The checksum no longer matches, so expect that problem too.
fn edited(text: &str, edit: impl FnOnce(&mut serde_json::Value)) -> Vec<String> {
    let mut doc = json(text);
    edit(&mut doc);
    let found = Recording::from_json(doc.to_string().as_bytes()).unwrap_err().problems;
    assert!(mentions(&found, "SHA-256"), "{found:?}");
    found
}

fn mentions(problems: &[String], needle: &str) -> bool {
    problems.iter().any(|p| p.contains(needle))
}

#[test]
fn a_segment_says_where_it_belongs() {
    let texts = segments(sim(1), 4, two_samples());
    let (first, second) = (&texts[0], &texts[1]);
    for (text, edit, problem) in [
        (first, ("recording_id", "rec:xyz".into()), "isn't a recording identifier"),
        (first, ("recording_id", "gpu:0123456789abcdef".into()), "isn't a recording identifier"),
        (first, ("segment", 0.into()), "segments are numbered from 1"),
        (second, ("segment", 1.into()), "segment 1 links to a segment before it"),
        (first, ("context", "inherited".into()), "segment 1 marks its discovery inherited"),
        (second, ("previous_sha256", serde_json::Value::Null), "segment 2 doesn't link to segment 1"),
        (second, ("context", "observed".into()), "segment 2 marks its discovery observed"),
        (second, ("previous_sha256", "abc".into()), "`previous_sha256` field isn't a SHA-256"),
    ] {
        let (field, value) = edit;
        let found = edited(text, |doc| doc[field] = value);
        assert!(mentions(&found, problem), "{field}: {found:?}");
    }
}

#[test]
fn a_recording_from_before_segments_says_to_record_again() {
    let mut doc = json(&segments(sim(1), 1, SEGMENT_LIMIT)[0]);
    for field in ["recording_id", "segment", "previous_sha256", "context"] {
        doc.as_object_mut().unwrap().remove(field);
    }
    let found = Recording::from_json(doc.to_string().as_bytes()).unwrap_err().problems;
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(mentions(&found, "sol v0.17 wrote it"), "{found:?}");
    assert!(mentions(&found, "record it again"), "{found:?}");
}

/// Seal a segment edited as text, as `sol record` would have: the checksum covers its compact
/// JSON without the `sha256` field. The text keeps the writer's field order, so its whitespace
/// is all that changes.
fn reseal(text: &str) -> String {
    let mut compact = String::new();
    let mut in_string = false;
    let mut escaped = false;
    for c in text.chars() {
        if in_string {
            compact.push(c);
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_string = false,
                _ => {}
            }
        } else if !c.is_whitespace() {
            in_string = c == '"';
            compact.push(c);
        }
    }
    let key = ",\"sha256\":\"";
    let field = compact.rfind(key).unwrap();
    let old = &compact[field + key.len()..field + key.len() + 64];
    let digest = Sha256::digest(format!("{}}}", &compact[..field]));
    let sha: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    text.replacen(old, &sha, 1)
}

fn sequence(parts: &[(&str, &String)]) -> Result<Sequence, Vec<String>> {
    Sequence::new(parts.iter().map(|(name, text)| (name.to_string(), read(text))).collect())
        .map_err(|invalid| invalid.problems)
}

#[test]
fn resealing_matches_the_writer() {
    let text = &segments(sim(1), 2, SEGMENT_LIMIT)[0];
    assert_eq!(&reseal(text), text);
}

#[test]
fn consecutive_segments_of_one_recording_form_a_sequence() {
    let a = segments(sim(1), 8, two_samples());
    assert_eq!(a.len(), 4);
    // Given in any order.
    let whole = sequence(&[("a3", &a[2]), ("a1", &a[0]), ("a4", &a[3]), ("a2", &a[1])]).unwrap().summary();
    assert!(whole.whole());
    assert_eq!((whole.segments.clone(), whole.samples, whole.stop), (1..=4, 8, Stop::Complete));
    assert_eq!(whole.context, Context::Observed);
    assert_eq!(whole.recording_id, read(&a[0]).summary().recording_id);
    assert!(whole.polls.is_some());

    let suffix = sequence(&[("a3", &a[2]), ("a4", &a[3])]).unwrap().summary();
    assert!(!suffix.whole(), "segments 1 and 2 are missing");
    assert_eq!((suffix.segments.clone(), suffix.samples), (3..=4, 4));
    assert_eq!(suffix.context, Context::Inherited);
    assert_eq!(suffix.starts_at, read(&a[2]).summary().starts_at);

    let prefix = sequence(&[("a1", &a[0]), ("a2", &a[1])]).unwrap().summary();
    assert!(!prefix.whole(), "segment 2 rotated into one that isn't here");
    assert_eq!(prefix.stop, Stop::Rotated);
}

#[test]
fn gaps_duplicates_and_mixed_recordings_are_refused() {
    let a = segments(sim(1), 8, two_samples());
    let b = segments(sim(1), 1, SEGMENT_LIMIT);
    let found = sequence(&[("a1", &a[0]), ("a3", &a[2])]).unwrap_err();
    assert_eq!(found, ["segment 2 is missing between a1 (segment 1) and a3 (segment 3)"]);
    let found = sequence(&[("a4", &a[3]), ("a1", &a[0])]).unwrap_err();
    assert_eq!(found, ["segments 2 to 3 are missing between a1 (segment 1) and a4 (segment 4)"]);
    let found = sequence(&[("a1", &a[0]), ("again", &a[0])]).unwrap_err();
    assert_eq!(found, ["a1 and again are both segment 1"]);

    // b is a whole recording of its own.
    let found = sequence(&[("b1", &b[0]), ("a2", &a[1])]).unwrap_err();
    assert!(mentions(&found, "a2 is from a different recording than b1"), "{found:?}");
    assert!(
        mentions(&found, "b1 (segment 1) ended without rotating, but a2 (segment 2) continues it"),
        "{found:?}"
    );
    assert!(mentions(&found, "a2 (segment 2) doesn't link to the checksum of b1 (segment 1)"), "{found:?}");

    assert!(Sequence::new(Vec::new()).is_err());
}

#[test]
fn a_resealed_forgery_still_breaks_the_sequence() {
    let a = segments(sim(1), 4, two_samples());
    let b = segments(sim(1), 4, two_samples());
    let id = |text: &str| json(text)["recording_id"].as_str().unwrap().to_owned();
    let sha = |text: &str| json(text)["sha256"].as_str().unwrap().to_owned();

    // Another capture's segment, claiming this recording: its GPUs have other pseudonyms.
    let claimed = reseal(&b[1].replacen(&id(&b[1]), &id(&a[0]), 1));
    let found = sequence(&[("a1", &a[0]), ("b2", &claimed)]).unwrap_err();
    assert!(
        mentions(&found, "b2 names the same recording as a1, but not the same backends and GPUs"),
        "{found:?}"
    );

    // A link to the wrong checksum.
    let relinked = reseal(&a[1].replacen(&sha(&a[0]), &sha(&b[0]), 1));
    let found = sequence(&[("a1", &a[0]), ("a2", &relinked)]).unwrap_err();
    assert_eq!(found, ["a2 (segment 2) doesn't link to the checksum of a1 (segment 1)"]);

    // Segment 1 claiming it ended, though segment 2 continues it.
    let ended = reseal(&a[0].replacen("\"stop\": \"rotated\"", "\"stop\": \"complete\"", 1));
    let found = sequence(&[("a1", &ended), ("a2", &a[1])]).unwrap_err();
    assert!(mentions(&found, "a1 (segment 1) ended without rotating"), "{found:?}");

    // Segment 2's first sample moved back into segment 1's last.
    let last = &json(&a[0])["samples"][1]["readings"][0]["telemetry"];
    let inside = last["start_ns"].as_u64().unwrap() + 1;
    let first = json(&a[1])["samples"][0]["readings"][0]["telemetry"]["start_ns"].as_u64().unwrap();
    let moved =
        reseal(&a[1].replacen(&format!("\"start_ns\": {first},"), &format!("\"start_ns\": {inside},"), 1));
    read(&moved);
    let found = sequence(&[("a1", &a[0]), ("a2", &moved)]).unwrap_err();
    assert_eq!(found, ["a2 (segment 2) starts before a1 (segment 1) ended"]);

    // Starting the moment segment 1's last call ended is in order.
    let fans = &json(&a[0])["samples"][1]["readings"][0]["fan_targets"];
    let ended = fans["start_ns"].as_u64().unwrap() + fans["duration_ns"].as_u64().unwrap();
    let adjoining =
        reseal(&a[1].replacen(&format!("\"start_ns\": {first},"), &format!("\"start_ns\": {ended},"), 1));
    assert_ne!(adjoining, a[1]);
    sequence(&[("a1", &a[0]), ("a2", &adjoining)]).unwrap();
}

/// Replay every sample read the recorder made, in order, and return the power limits read.
fn read_every_sample(gpu: &dyn GpuDevice, samples: usize) -> Vec<Option<u32>> {
    (0..samples)
        .map(|_| {
            gpu.telemetry().unwrap();
            let state = gpu.tuning_state().unwrap();
            gpu.fan_targets().unwrap();
            state.power_limit.map(|p| p.0)
        })
        .collect()
}

#[test]
fn segment_1_replays_discovery_capabilities_and_its_samples() {
    let texts = segments(sim(1), 4, two_samples());
    let recording = read(&texts[0]);
    let mut scripts = recording.scripts().unwrap();
    assert_eq!(scripts.len(), 1);
    assert_eq!(scripts[0].backend, "simulated");
    let replay = sol_core::recording::replay::Replay::new(scripts.remove(0).script);
    let devices = replay.backend().devices().unwrap();
    assert_eq!(devices[0].info().id.0, recording.summary().gpus[0].id);
    assert_eq!(devices[0].capabilities().unwrap().fans.unwrap().count, 2);
    assert_eq!(read_every_sample(devices[0].as_ref(), 2), [Some(320_000); 2]);
    replay.finish().unwrap();
}

#[test]
fn a_later_segment_replays_on_its_own() {
    let texts = segments(sim(1), 6, two_samples());
    let recording = read(&texts[1]);
    let replay = sol_core::recording::replay::Replay::new(recording.scripts().unwrap().remove(0).script);
    // Discovery is inherited: answered so the test finds its GPU, then the samples.
    let devices = replay.backend().devices().unwrap();
    assert_eq!(devices[0].info().id.0, recording.summary().gpus[0].id);
    let first = &json(&texts[1])["samples"][0]["readings"][0]["telemetry"];
    assert_eq!(replay.now(), Duration::from_nanos(first["start_ns"].as_u64().unwrap()));
    assert_eq!(read_every_sample(devices[0].as_ref(), 2), [Some(320_000); 2]);
    replay.finish().unwrap();

    // Inherited capabilities answer as context, so code that adopts the GPU can replay it.
    let replay = sol_core::recording::replay::Replay::new(recording.scripts().unwrap().remove(0).script);
    let devices = replay.backend().devices().unwrap();
    assert_eq!(devices[0].capabilities().unwrap().fans.unwrap().count, 2);
    assert_eq!(read_every_sample(devices[0].as_ref(), 2), [Some(320_000); 2]);
    replay.finish().unwrap();
    assert_eq!(replay.now(), read(&texts[1]).summary().starts_at + read(&texts[1]).summary().span);
}

#[test]
fn a_sequence_replays_across_segment_boundaries() {
    let texts = segments(sim(2), 6, two_samples() * 2);
    assert!(texts.len() >= 2, "{} segments", texts.len());
    let parts: Vec<_> = texts.iter().enumerate().map(|(i, t)| (format!("s{}", i + 1), read(t))).collect();
    let whole = Sequence::new(parts).unwrap();
    let summary = whole.summary();
    let replay = sol_core::recording::replay::Replay::new(whole.scripts().unwrap().remove(0).script);
    let devices = replay.backend().devices().unwrap();
    assert_eq!(devices.len(), 2);
    for gpu in &devices {
        gpu.capabilities().unwrap();
    }
    // The recorder reads each GPU in turn; replay matches each GPU's own order.
    for _ in 0..6 {
        for gpu in &devices {
            read_every_sample(gpu.as_ref(), 1);
        }
    }
    replay.finish().unwrap();
    assert_eq!(replay.now(), summary.span, "virtual time ends where the last call did");

    // From a later segment on, with segment 1 left out.
    let later: Vec<_> =
        texts.iter().enumerate().skip(1).map(|(i, t)| (format!("s{}", i + 1), read(t))).collect();
    let samples: usize = later.iter().map(|(_, r)| r.summary().samples).sum();
    let suffix = Sequence::new(later).unwrap();
    let replay = sol_core::recording::replay::Replay::new(suffix.scripts().unwrap().remove(0).script);
    let devices = replay.backend().devices().unwrap();
    for _ in 0..samples {
        for gpu in &devices {
            read_every_sample(gpu.as_ref(), 1);
        }
    }
    replay.finish().unwrap();
}

#[test]
fn a_sequence_replays_each_gpu_only_on_the_backend_that_found_it() {
    use machine::{Look, Machine};
    use serde_json::Value;
    let look = |label, vendor, name| Look { label, vendor, name, architecture: "Ada" };
    let nvidia = || {
        let look = look("nvidia-nvml", Vendor::Nvidia, "NVIDIA GeForce RTX 4090");
        Machine::hardware(look, &["nvml:secret-0", "nvml:secret-1"])
    };
    let amd =
        || Machine::hardware(look("amd-adlx", Vendor::Amd, "AMD Radeon RX 7900 XTX"), &["adlx:secret-0"]);
    const LIMIT: usize = 96 * 1024;
    // NVIDIA loses a GPU at 1 and finds one it never had, at 3; its own is back at 5, found at 7.
    let nvidia_events = |s: u64, m: &Machine| match s {
        1 => {
            m.lose("nvml:secret-1");
            m.plug("nvml:secret-7");
        }
        5 => m.restore("nvml:secret-1"),
        _ => {}
    };
    let doc = |text: &str| serde_json::from_str::<Value>(text).unwrap();
    // Where segment 1 ends.
    let (n, a) = (nvidia(), amd());
    let probe = machine::capture_all(&[n.clone(), a], 120, LIMIT, |s| nvidia_events(s, &n));
    let held = doc(&probe[0])["samples"].as_array().unwrap().len() as u64;
    assert!(probe.len() > 1 && held > 8, "segment 1 holds {held} samples: make segments larger");
    // AMD's GPU is lost and back in segment 2, and found again there.
    let (n, a) = (nvidia(), amd());
    let texts = machine::capture_all(&[n.clone(), a.clone()], held + 5, LIMIT, |s| {
        nvidia_events(s, &n);
        if s == held + 1 {
            a.lose("adlx:secret-0");
        } else if s == held + 2 {
            a.restore("adlx:secret-0");
        }
    });
    assert_eq!(texts.len(), 2);
    sequence(&[("s1", &texts[0]), ("s2", &texts[1])]).unwrap().scripts().unwrap();

    // Edited and resealed: AMD's discovery in segment 2 lists and reads again the GPU NVIDIA
    // found in segment 1, as though it were AMD's own newcomer.
    let first = doc(&texts[0]);
    let newcomer = &first["samples"][3]["rediscoveries"][0]["refreshed"][0]["info"]["value"]["id"];
    let newcomer = newcomer.as_str().unwrap();
    let amds = doc(&texts[1])["backends"][1]["devices"][0]["info"]["value"]["id"].clone();
    let amds = amds.as_str().unwrap();
    let from = texts[1].find("\"rediscoveries\"").unwrap();
    let to = from + texts[1][from..].find("\"readings\"").unwrap();
    assert!(texts[1][from..to].contains("amd-adlx") && !texts[1][to..].contains("\"rediscoveries\""));
    let edited =
        format!("{}{}{}", &texts[1][..from], texts[1][from..to].replace(amds, newcomer), &texts[1][to..]);
    let forged = reseal(&edited);
    read(&forged);
    let scripts = sequence(&[("s1", &texts[0]), ("s2", &forged)]).unwrap().scripts().unwrap();
    let gpus = |backend: &str| scripts.iter().find(|b| b.backend == backend).unwrap().script.gpus().len();
    // NVIDIA's two and its newcomer; AMD's one and the GPU it now reads again as its own.
    assert_eq!((gpus("nvidia-nvml"), gpus("amd-adlx")), (3, 2));
}

/// Write one segment, taking a sample each time `schedule` says so.
fn written(capture: &mut TimedCapture, limit: usize, schedule: &[Due]) -> (String, Stop) {
    let mut answers = schedule.iter().copied();
    let mut out = Vec::new();
    let stop = capture.write_segment(&mut out, limit, || answers.next().unwrap_or(Due::Complete)).unwrap();
    (String::from_utf8(out).unwrap(), stop)
}

#[test]
fn a_capture_asked_to_stop_ends_its_segment_interrupted() {
    let mut capture = opened(sim(1));
    let (text, stop) = written(&mut capture, SEGMENT_LIMIT, &[Due::Sample, Due::Sample, Due::Interrupted]);
    assert_eq!(stop, Stop::Interrupted);
    assert_eq!(json(&text)["stop"], "interrupted");
    let summary = read(&text).summary();
    assert_eq!((summary.stop, summary.samples), (Stop::Interrupted, 2));
    assert!(summary.whole(), "an interrupted recording ended: nothing follows it");

    // Stopped before its first sample, it still validates.
    let (text, stop) = written(&mut opened(sim(1)), SEGMENT_LIMIT, &[Due::Interrupted]);
    assert_eq!((stop, read(&text).summary().samples), (Stop::Interrupted, 0));

    // A segment that ended interrupted has no successor.
    let limit = two_samples();
    let mut capture = opened(sim(1));
    let (first, stop) = written(&mut capture, limit, &[Due::Sample; 3]);
    assert_eq!(stop, Stop::Rotated);
    let (second, _) = written(&mut capture, limit, &[Due::Interrupted]);
    let interrupted = reseal(&first.replacen("\"stop\": \"rotated\"", "\"stop\": \"interrupted\"", 1));
    assert_eq!(read(&interrupted).summary().stop, Stop::Interrupted);
    let found = sequence(&[("a1", &interrupted), ("a2", &second)]).unwrap_err();
    assert!(mentions(&found, "a1 (segment 1) ended without rotating"), "{found:?}");
}

#[test]
fn an_interrupted_segment_never_passes_its_limit() {
    let base = two_samples();
    for limit in (base - 400..base + 400).step_by(37) {
        let mut capture = opened(sim(1));
        let (text, stop) = written(&mut capture, limit, &[Due::Sample, Due::Sample, Due::Interrupted]);
        assert!(text.len() <= limit, "limit {limit}: {} bytes, {stop:?}", text.len());
        read(&text);
    }
}

/// Capture `samples` polls into segments of `limit` bytes under a storage budget, as `sol record`
/// does: before each segment after the first `keep`, the oldest is discarded.
fn retained(samples: usize, limit: usize, keep: u32) -> Vec<String> {
    const BUDGET: u64 = 1 << 20;
    let mut capture = opened(sim(1));
    let mut left = samples;
    let mut texts = Vec::new();
    loop {
        let discarded = (texts.len() as u32).saturating_sub(keep);
        capture.set_retention(Some(Retention { max_storage_bytes: BUDGET, discarded }));
        let (text, stop) = written(&mut capture, limit, &vec![Due::Sample; left.min(1000)]);
        left = left.saturating_sub(json(&text)["samples"].as_array().unwrap().len());
        texts.push(text);
        if stop != Stop::Rotated || left == 0 {
            return texts;
        }
    }
}

#[test]
fn a_segment_written_under_a_storage_budget_records_it() {
    let texts = retained(8, two_samples(), 2);
    assert_eq!(texts.len(), 4);
    for (i, text) in texts.iter().enumerate() {
        let doc = json(text);
        let discarded = i.saturating_sub(2);
        assert_eq!(
            doc["retention"],
            serde_json::json!({"max_storage_bytes": 1 << 20, "discarded": discarded})
        );
        let summary = read(text).summary();
        assert_eq!(
            summary.retention,
            Some(Retention { max_storage_bytes: 1 << 20, discarded: discarded as u32 })
        );
    }
    // Without a budget, a segment says nothing about retention.
    let plain = &segments(sim(1), 2, SEGMENT_LIMIT)[0];
    assert!(json(plain).get("retention").is_none());
    assert_eq!(read(plain).summary().retention, None);
}

#[test]
fn a_segment_can_only_have_discarded_segments_before_it() {
    let texts = retained(8, two_samples(), 2);
    for (text, value, problem) in [
        (&texts[2], serde_json::json!({"max_storage_bytes": 1 << 20, "discarded": 3}), "segment 3 says"),
        (&texts[0], serde_json::json!({"max_storage_bytes": 1 << 20, "discarded": 1}), "segment 1 says"),
        (
            &texts[1],
            serde_json::json!({"max_storage_bytes": 0, "discarded": 0}),
            "a storage budget of 0 bytes",
        ),
    ] {
        let found = edited(text, |doc| doc["retention"] = value.clone());
        assert!(mentions(&found, problem), "{value}: {found:?}");
    }
}

#[test]
fn a_prefix_discarded_by_rolling_retention_is_told_from_one_that_is_missing() {
    let texts = retained(10, two_samples(), 2);
    assert_eq!(texts.len(), 5);
    // Segments 1 and 2 were discarded before segment 5 began; 3 to 5 are what's left.
    let kept = sequence(&[("c5", &texts[4]), ("c3", &texts[2]), ("c4", &texts[3])]).unwrap().summary();
    assert_eq!(kept.segments, 3..=5);
    assert!(!kept.whole());
    assert!(kept.discarded_prefix(), "segment 5 says segments 1 and 2 were discarded");
    // A whole recording kept to a budget has no discarded start, though it records one.
    let whole = read(&texts[0]).summary();
    assert_eq!(whole.retention.map(|r| r.discarded), Some(0));
    assert!(!whole.discarded_prefix());
    // Held without segment 5, nothing says segment 2 was discarded: it's simply not here.
    let partial = sequence(&[("c3", &texts[2]), ("c4", &texts[3])]).unwrap().summary();
    assert!(!partial.discarded_prefix());
    // Nor is a missing start explained in a capture with no budget.
    let plain = segments(sim(1), 6, two_samples());
    assert!(!sequence(&[("p2", &plain[1]), ("p3", &plain[2])]).unwrap().summary().discarded_prefix());
    // A gap in the middle is never retention's doing.
    let found = sequence(&[("c3", &texts[2]), ("c5", &texts[4])]).unwrap_err();
    assert!(mentions(&found, "segment 4 is missing between c3 (segment 3) and c5 (segment 5)"), "{found:?}");
}

#[test]
fn every_segment_of_a_retained_recording_has_the_same_budget_and_never_forgets_a_discard() {
    let texts = retained(10, two_samples(), 2);
    // The writer's text for a segment's retention, in its field order.
    let block = |budget: u64, discarded: u64| {
        format!(
            "\"retention\": {{\n    \"max_storage_bytes\": {budget},\n    \"discarded\": {discarded}\n  }}"
        )
    };
    let rewritten = |text: &str, budget: u64, discarded: u64| {
        let doc = json(text);
        let r = &doc["retention"];
        let old = block(r["max_storage_bytes"].as_u64().unwrap(), r["discarded"].as_u64().unwrap());
        assert!(text.contains(&old), "{old}");
        reseal(&text.replacen(&old, &block(budget, discarded), 1))
    };
    let other_budget = rewritten(&texts[3], 2 << 20, 1);
    read(&other_budget);
    let found = sequence(&[("c3", &texts[2]), ("c4", &other_budget)]).unwrap_err();
    assert!(
        mentions(
            &found,
            "c4 (segment 4) has a storage budget of 2097152 bytes, but c3 (segment 3) has 1048576"
        ),
        "{found:?}"
    );
    let forgot = rewritten(&texts[4], 1 << 20, 0);
    let found = sequence(&[("c4", &texts[3]), ("c5", &forgot)]).unwrap_err();
    assert!(
        mentions(&found, "c5 (segment 5) says fewer segments were discarded than c4 (segment 4) did"),
        "{found:?}"
    );
    // A budget in one segment and not in its neighbour, either way round.
    let unbudgeted = |text: &str| {
        let r = &json(text)["retention"];
        let old = block(r["max_storage_bytes"].as_u64().unwrap(), r["discarded"].as_u64().unwrap()) + ",\n  ";
        assert!(text.contains(&old), "{old}");
        reseal(&text.replacen(&old, "", 1))
    };
    let (plain3, plain4) = (unbudgeted(&texts[2]), unbudgeted(&texts[3]));
    assert!(json(&plain4).get("retention").is_none());
    read(&plain4);
    let found = sequence(&[("c3", &texts[2]), ("c4", &plain4)]).unwrap_err();
    assert!(
        mentions(&found, "c3 (segment 3) kept to a storage budget, but c4 (segment 4) doesn't"),
        "{found:?}"
    );
    let found = sequence(&[("c3", &plain3), ("c4", &texts[3])]).unwrap_err();
    assert!(
        mentions(&found, "c4 (segment 4) keeps to a storage budget, but c3 (segment 3) didn't"),
        "{found:?}"
    );
}

/// Check segments as `sol recording` does with a long run of them: each one's link first, then
/// each segment again in order for the summary, one segment held at a time.
fn streamed(parts: &[(&str, &String)]) -> Result<sol_core::recording::Summary, Vec<String>> {
    let links: Vec<_> = parts.iter().map(|(name, text)| (name.to_string(), read(text).link())).collect();
    let order = Sequence::order(&links).map_err(|invalid| invalid.problems)?;
    let mut summarizer = Summarizer::default();
    for i in order {
        summarizer.add(&read(parts[i].1));
    }
    Ok(summarizer.finish().unwrap())
}

#[test]
fn a_run_of_segments_is_checked_holding_one_segment_at_a_time() {
    let a = segments(sim(1), 8, two_samples());
    // Given in any order, as one recording.
    let parts = [("a3", &a[2]), ("a1", &a[0]), ("a4", &a[3]), ("a2", &a[1])];
    let whole = sequence(&parts).unwrap().summary();
    assert_eq!(streamed(&parts).unwrap(), whole);
    assert_eq!((whole.segments.clone(), whole.samples), (1..=4, 8));
    // A suffix, with its inherited context, and a retained suffix.
    let suffix = [("a3", &a[2]), ("a4", &a[3])];
    assert_eq!(streamed(&suffix).unwrap(), sequence(&suffix).unwrap().summary());
    let kept = retained(10, two_samples(), 2);
    let parts = [("c5", &kept[4]), ("c3", &kept[2]), ("c4", &kept[3])];
    let summary = streamed(&parts).unwrap();
    assert!(summary.discarded_prefix());
    assert_eq!(summary, sequence(&parts).unwrap().summary());
    // What retention kept replays on its own, with discovery inherited.
    let suffix = sequence(&parts).unwrap();
    let replay = sol_core::recording::replay::Replay::new(suffix.scripts().unwrap().remove(0).script);
    let devices = replay.backend().devices().unwrap();
    assert_eq!(read_every_sample(devices[0].as_ref(), summary.samples), vec![Some(320_000); summary.samples]);
    replay.finish().unwrap();
    // The same problems as checking them all at once.
    for parts in [
        vec![("a1", &a[0]), ("a3", &a[2])],
        vec![("a1", &a[0]), ("a1 again", &a[0])],
        vec![("a1", &a[0]), ("c4", &kept[3])],
    ] {
        assert_eq!(streamed(&parts).unwrap_err(), sequence(&parts).unwrap_err());
    }
    // A link knows its segment and its checksum, so a segment read again can be matched.
    let link = read(&a[1]).link();
    assert_eq!(link.segment(), 2);
    assert_eq!(link.sha256(), json(&a[1])["sha256"].as_str().unwrap());
}

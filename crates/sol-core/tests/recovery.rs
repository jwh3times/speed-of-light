//! A capture that ends before its segment is finished leaves a partial file. Recovery copies its
//! complete, checked samples into a new segment marked `recovered`, which checks and replays like
//! any other.
#![allow(clippy::unwrap_used)]

use sol_core::{
    Backend, GpuDevice,
    recording::{
        Due, Recording, Rest, Retention, SEGMENT_LIMIT, Sequence, Stop, TimedCapture, replay::Replay,
    },
    sim::{SimBackend, SimConfig, SimulatedGpu},
};
use std::io::{self, Write};

fn sim(n: usize) -> Vec<SimulatedGpu> {
    (0..n).map(|i| SimulatedGpu::with_id(SimConfig::default(), &format!("sim:{i}"))).collect()
}

fn opened(gpus: Vec<SimulatedGpu>) -> TimedCapture {
    let mut capture = TimedCapture::default();
    capture.open("simulated", || Ok(Box::new(SimBackend::new(gpus))));
    capture
}

/// What a writer was given, and how much of it there was at each flush.
#[derive(Default)]
struct Flushes {
    bytes: Vec<u8>,
    points: Vec<usize>,
}

impl Write for Flushes {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.points.push(self.bytes.len());
        Ok(())
    }
}

/// Capture `samples` polls into one segment, stopped as by Ctrl+C, keeping each flush point.
fn captured(gpus: Vec<SimulatedGpu>, samples: usize) -> Flushes {
    let mut capture = opened(gpus);
    let mut left = samples;
    let mut out = Flushes::default();
    let poll = || {
        let due = if left > 0 { Due::Sample } else { Due::Interrupted };
        left = left.saturating_sub(1);
        due
    };
    assert_eq!(capture.write_segment(&mut out, SEGMENT_LIMIT, poll).unwrap(), Stop::Interrupted);
    out
}

#[test]
fn every_point_the_writer_flushes_recovers_the_samples_written_by_then() {
    let out = captured(sim(2), 5);
    // The header, then each sample.
    assert_eq!(out.points.len(), 6);
    for (k, &at) in out.points.iter().enumerate() {
        let recovered = Recording::recover(&out.bytes[..at]).unwrap();
        assert_eq!((recovered.samples, &recovered.rest), (k, &Rest::Nothing), "flush {k}");
        let summary = Recording::from_json(recovered.json.as_bytes()).unwrap().summary();
        assert_eq!((summary.stop, summary.samples), (Stop::Recovered, k));
        assert_eq!(recovered.recording.summary().samples, k);
    }
}

/// Each GPU's samples as `sol record` reads them, returning the power limits read.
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
fn a_sample_cut_short_is_left_out() {
    let out = captured(sim(2), 5);
    let partial = &out.bytes[..out.points[3] + 40];
    let recovered = Recording::recover(partial).unwrap();
    assert_eq!((recovered.samples, recovered.rest), (3, Rest::Torn { bytes: 40 }));
}

#[test]
fn a_tail_of_zeros_left_by_a_system_crash_is_left_out() {
    let out = captured(sim(1), 4);
    let mut partial = out.bytes[..out.points[2]].to_vec();
    partial.extend(std::iter::repeat_n(0u8, 4096));
    let recovered = Recording::recover(&partial).unwrap();
    assert_eq!((recovered.samples, recovered.rest), (2, Rest::Torn { bytes: 4096 }));
    assert!(Recording::from_json(recovered.json.as_bytes()).is_ok());
}

#[test]
fn recovery_stops_at_damage_in_the_middle_and_copies_nothing_after_it() {
    let out = captured(sim(1), 5);
    let mut partial = out.bytes.clone();
    // A brace in sample 3 becomes something no sample holds.
    let brace = out.points[2] + 20 + out.bytes[out.points[2] + 20..].iter().position(|&b| b == b'{').unwrap();
    partial[brace] = b'#';
    let end = *out.points.last().unwrap();
    let recovered = Recording::recover(&partial[..end]).unwrap();
    assert_eq!(recovered.samples, 2);
    // Not mistaken for a sample cut short: samples follow it.
    assert_eq!(recovered.rest, Rest::Damaged { bytes: end - out.points[2] });
}

#[test]
fn a_sample_followed_by_anything_but_a_comma_is_damage() {
    let out = captured(sim(1), 3);
    for stray in ["#", "\n    {"] {
        let mut partial = out.bytes[..out.points[2]].to_vec();
        partial.extend_from_slice(stray.as_bytes());
        let recovered = Recording::recover(&partial).unwrap();
        assert_eq!(recovered.samples, 2, "{stray:?}");
        assert_eq!(recovered.rest, Rest::Damaged { bytes: stray.len() }, "{stray:?}");
    }
}

#[test]
fn a_finished_segment_that_fails_its_checks_is_not_sealed_again() {
    let out = captured(sim(1), 3);
    let text = String::from_utf8(out.bytes.clone()).unwrap();
    // A reading changed after the segment was sealed: its checksum no longer matches.
    let at = out.points[2] + text[out.points[2]..].find("\"gpu_temp\": ").unwrap() + "\"gpu_temp\": ".len();
    let mut altered = out.bytes.clone();
    altered[at] = if altered[at] == b'9' { b'1' } else { b'9' };
    let error = Recording::recover(&altered).unwrap_err();
    assert!(error.problems[0].contains("fails the checks"), "{error:?}");
    assert!(error.problems.iter().any(|p| p.contains("checksum")), "{error:?}");
}

#[test]
fn a_sample_that_fails_the_checks_ends_recovery_there() {
    let out = captured(sim(1), 5);
    let end = *out.points.last().unwrap();
    let text = String::from_utf8(out.bytes[..end].to_vec()).unwrap();
    let gpu = Recording::recover(text.as_bytes()).unwrap().recording.summary().gpus[0].id.clone();
    // Sample 3 reads a GPU discovery never listed.
    let (before, after) = text.split_at(out.points[2]);
    let partial = format!("{before}{}", after.replacen(&gpu, "gpu-0000000000000000", 1));
    let recovered = Recording::recover(partial.as_bytes()).unwrap();
    assert_eq!(recovered.samples, 2);
    let Rest::Refused { bytes, problems } = recovered.rest else { panic!("{:?}", recovered.rest) };
    assert_eq!(bytes, partial.len() - out.points[2]);
    assert!(problems.iter().any(|p| p.contains("sample 3")), "{problems:?}");
}

#[test]
fn a_header_cut_short_or_damaged_has_nothing_to_recover() {
    let out = captured(sim(1), 2);
    let cut = Recording::recover(&out.bytes[..out.points[0] - 5]).unwrap_err();
    assert!(cut.problems[0].contains("nothing to recover"), "{cut:?}");

    let text = String::from_utf8(out.bytes.clone()).unwrap();
    let damaged = text.replacen("\"segment\": 1", "\"segment\": \"one\"", 1);
    let error = Recording::recover(damaged.as_bytes()).unwrap_err();
    assert!(error.problems[0].starts_with("the header, line"), "{error:?}");

    // A header that reads but fails its checks.
    let unlinked = text.replacen("\"segment\": 1", "\"segment\": 2", 1);
    let error = Recording::recover(unlinked.as_bytes()).unwrap_err();
    assert!(error.problems.iter().any(|p| p.contains("doesn't link")), "{error:?}");
}

#[test]
fn a_finished_segment_needs_no_recovering() {
    let out = captured(sim(1), 2);
    let error = Recording::recover(&out.bytes).unwrap_err();
    assert!(error.problems[0].contains("was finished"), "{error:?}");
    // One whose ending was cut short is recovered: its samples are all there.
    let recovered = Recording::recover(&out.bytes[..out.bytes.len() - 10]).unwrap();
    assert_eq!(recovered.samples, 2);
    assert!(matches!(recovered.rest, Rest::Torn { .. }));
}

#[test]
fn no_raw_identifier_reaches_a_partial_or_a_recovered_file() {
    let out = captured(sim(2), 3);
    let partial = &out.bytes[..out.points[2] + 30];
    let recovered = Recording::recover(partial).unwrap();
    for raw in ["sim:0", "sim:1"] {
        assert!(!String::from_utf8_lossy(partial).contains(raw), "{raw} in the partial file");
        assert!(!recovered.json.contains(raw), "{raw} in the recovered file");
    }
}

#[test]
fn a_recovered_segment_follows_the_finished_ones_and_replays() {
    let mut capture = opened(sim(1));
    capture.set_retention(Some(Retention { max_storage_bytes: 1 << 30, discarded: 0 }));
    let mut left = 6usize;
    let mut poll = || {
        let due = if left > 0 { Due::Sample } else { Due::Interrupted };
        left = left.saturating_sub(1);
        due
    };
    // Segment 1 holds two samples and rotates; segment 2 is cut short after two more.
    let mut first = Vec::new();
    let limit = {
        let mut probe = opened(sim(1));
        let mut two = 2usize;
        let mut bytes = Vec::new();
        probe
            .write_segment(&mut bytes, SEGMENT_LIMIT, || {
                let due = if two > 0 { Due::Sample } else { Due::Complete };
                two = two.saturating_sub(1);
                due
            })
            .unwrap();
        bytes.len() + 300
    };
    assert_eq!(capture.write_segment(&mut first, limit, &mut poll).unwrap(), Stop::Rotated);
    let mut second = Flushes::default();
    capture.write_segment(&mut second, limit, &mut poll).unwrap();
    let partial = &second.bytes[..second.points[2] + 15];
    let recovered = Recording::recover(partial).unwrap();
    assert_eq!(recovered.samples, 2);

    let finished = Recording::from_json(&first).unwrap();
    let held = finished.summary().samples;
    let whole = Sequence::new(vec![("s1".into(), finished), ("s2".into(), recovered.recording)]).unwrap();
    let summary = whole.summary();
    assert_eq!((summary.segments.clone(), summary.stop, summary.samples), (1..=2, Stop::Recovered, held + 2));
    assert!(!summary.whole(), "a recovered recording lost its end");
    assert_eq!(summary.retention.map(|r| r.max_storage_bytes), Some(1 << 30));

    // Its samples replay across the boundary, and nothing is left over.
    let replay = Replay::new(whole.scripts().unwrap().remove(0).script);
    let devices = replay.backend().devices().unwrap();
    devices[0].capabilities().unwrap();
    assert_eq!(read_every_sample(devices[0].as_ref(), held + 2).len(), held + 2);
    replay.finish().unwrap();
}

#[test]
fn a_recovered_segment_replays_on_its_own() {
    let out = captured(sim(1), 4);
    let recovered = Recording::recover(&out.bytes[..out.points[3] + 7]).unwrap();
    let replay = Replay::new(recovered.recording.scripts().unwrap().remove(0).script);
    let devices = replay.backend().devices().unwrap();
    devices[0].capabilities().unwrap();
    assert_eq!(read_every_sample(devices[0].as_ref(), 3), [Some(320_000); 3]);
    replay.finish().unwrap();
}

#[test]
fn nothing_may_follow_a_recovered_segment() {
    // A capture that went on into segment 3 after segment 2 was recovered from a copy of it.
    let mut capture = opened(sim(1));
    let mut left = 9usize;
    let mut poll = || {
        let due = if left > 0 { Due::Sample } else { Due::Complete };
        left = left.saturating_sub(1);
        due
    };
    let limit = 4096;
    let mut first = Vec::new();
    assert_eq!(capture.write_segment(&mut first, limit, &mut poll).unwrap(), Stop::Rotated);
    let mut second = Flushes::default();
    assert_eq!(capture.write_segment(&mut second, limit, &mut poll).unwrap(), Stop::Rotated);
    let mut third = Vec::new();
    capture.write_segment(&mut third, limit, &mut poll).unwrap();

    let recovered = Recording::recover(&second.bytes[..second.points[1]]).unwrap().recording;
    let parts = vec![
        ("s1".into(), Recording::from_json(&first).unwrap()),
        ("s2".into(), recovered),
        ("s3".into(), Recording::from_json(&third).unwrap()),
    ];
    let error = Sequence::new(parts).unwrap_err();
    assert!(
        error.problems.iter().any(|p| p.contains("s2") && p.contains("ended without rotating")),
        "{error:?}"
    );
}

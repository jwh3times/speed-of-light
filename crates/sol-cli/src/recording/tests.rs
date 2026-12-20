#![allow(clippy::unwrap_used)]

use super::*;
use sol_core::{recording::TimedCapture, sim::SimBackend};
use sol_service::backends;

/// Consecutive segments of one simulated capture, rotated at 4 KiB.
fn segments() -> Vec<Vec<u8>> {
    let mut capture = TimedCapture::default();
    capture.open("simulated", || Ok(Box::new(SimBackend::new(backends::simulated(1, 0.0, false)))));
    let mut left = 20;
    let mut texts = Vec::new();
    loop {
        let mut bytes = Vec::new();
        let stop = capture
            .write_segment(&mut bytes, 4096, || {
                left -= 1;
                if left > 0 { sol_core::recording::Due::Sample } else { sol_core::recording::Due::Complete }
            })
            .unwrap();
        texts.push(bytes);
        if stop != Stop::Rotated {
            return texts;
        }
    }
}

#[test]
fn a_segment_that_changes_between_the_two_reads_is_refused() {
    let texts = segments();
    assert!(texts.len() >= 3, "{} segments", texts.len());
    let files: Vec<PathBuf> = ["a.json", "a.2.json"].map(PathBuf::from).into();
    let parse = |bytes: &[u8]| Ok(Recording::from_json(bytes).unwrap());
    // Read as they are, the two are one recording's first two segments.
    let summary =
        summarize(&files, |path| parse(&texts[usize::from(path == Path::new("a.2.json"))])).unwrap();
    assert_eq!(summary.segments, 1..=2);
    // The second read of a.2.json finds segment 3 there instead.
    let mut reads = 0;
    let found = summarize(&files, |path| {
        reads += 1;
        if path == Path::new("a.json") {
            parse(&texts[0])
        } else if reads <= 2 {
            parse(&texts[1])
        } else {
            parse(&texts[2])
        }
    })
    .unwrap_err()
    .to_string();
    assert_eq!(found, "a.2.json changed while it was being checked");
}

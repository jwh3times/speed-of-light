#![allow(clippy::unwrap_used)]

use super::*;
use crate::{Cli, Command};
use clap::Parser;
use sol_core::recording::{BACKEND_LABELS, Recording, Stop};
use std::cell::Cell;
use std::path::{Path, PathBuf};

#[test]
fn record_defaults_and_long_durations() {
    let parse = |extra: &[&str]| {
        let cli =
            Cli::try_parse_from(["sol", "record", "--out", "new"].into_iter().chain(extra.iter().copied()))
                .unwrap();
        let Command::Record(options) = cli.command else { panic!() };
        (options.duration, options.interval_ms)
    };
    assert_eq!(parse(&[]), (60, 1000));
    assert_eq!(parse(&["--duration", "86400", "--interval-ms", "5000"]), (86400, 5000));
    for args in
        [["--simulate", "0"], ["--duration", "0"], ["--interval-ms", "5001"], ["--interval-ms", "249"]]
    {
        assert!(Cli::try_parse_from(["sol", "record", "--out", "unused"].into_iter().chain(args)).is_err());
    }
}

#[derive(Default)]
struct TestClock(Cell<Duration>);
impl Clock for TestClock {
    fn elapsed(&self) -> Duration {
        self.0.get()
    }
    fn sleep(&self, wait: Duration) {
        self.0.set(self.0.get() + wait);
    }
}

fn poll_times(first_poll_ms: u64) -> Vec<u128> {
    let clock = TestClock::default();
    let mut due = polls(Duration::from_millis(950), Duration::from_millis(250), &clock);
    let mut times = Vec::new();
    while due() {
        times.push(clock.elapsed().as_millis());
        assert!(times.len() <= 4, "unexpected extra poll");
        clock.0.set(Duration::from_millis(first_poll_ms).max(clock.elapsed()));
    }
    assert_eq!(clock.elapsed(), Duration::from_millis(950));
    times
}

#[test]
fn late_poll_skips_missed_deadlines_and_stops_on_time() {
    assert_eq!(poll_times(610), [0, 750]);
}

#[test]
fn a_poll_finishing_exactly_on_a_deadline_does_not_skip_it() {
    assert_eq!(poll_times(250), [0, 250, 500, 750]);
    assert_eq!(poll_times(500), [0, 500, 750]);
}

#[test]
fn rotation_keeps_every_scheduled_sample() {
    let clock = TestClock::default();
    let mut capture = TimedCapture::default();
    capture.open("simulated", || Ok(Box::new(SimBackend::new(backends::simulated(1, 0.0, false)))));
    let mut poll = polls(Duration::from_secs(5), Duration::from_millis(250), &clock);
    let mut held = 0;
    for n in 1.. {
        let mut bytes = Vec::new();
        let stop = capture.write_segment(&mut bytes, 4096, &mut poll).unwrap();
        assert!(bytes.len() <= 4096);
        let summary = Recording::from_json(&bytes).unwrap().summary();
        assert_eq!(summary.segments, n..=n);
        held += summary.samples;
        if stop == Stop::Complete {
            assert!(n > 2, "{n} segments");
            break;
        }
        assert_eq!(stop, Stop::Rotated);
    }
    // A sample taken as a segment filled opens the next one: none of the 20 polls is lost.
    assert_eq!(held, 20);
}

#[test]
fn a_suggested_command_quotes_paths_with_spaces() {
    let paths = [PathBuf::from("C:/My Recordings/capture.json"), PathBuf::from("capture.2.json")];
    assert_eq!(shell_words(&paths), "\"C:/My Recordings/capture.json\" capture.2.json");
}

#[test]
fn later_segments_are_numbered_beside_the_first() {
    let path = |out: &str, n| segment_path(Path::new(out), n).to_string_lossy().replace('\\', "/");
    assert_eq!(path("dir/capture.json", 1), "dir/capture.json");
    assert_eq!(path("dir/capture.json", 2), "dir/capture.2.json");
    assert_eq!(path("capture.json", 12), "capture.12.json");
    assert_eq!(path("capture", 3), "capture.3");
    assert_eq!(path("dir/my.capture.json", 2), "dir/my.capture.2.json");
}

#[test]
fn every_hardware_backend_label_is_one_a_recording_may_carry() {
    for (name, _) in backends::HARDWARE {
        assert!(BACKEND_LABELS.contains(name), "{name}");
    }
}

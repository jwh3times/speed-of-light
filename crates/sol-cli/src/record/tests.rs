#![allow(clippy::unwrap_used)]

use super::*;
use crate::{Cli, Command};
use clap::Parser;
use std::cell::Cell;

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

// Simulate a first poll that returns after two deadlines. No clock sleeps in this test.
struct LatePoll(Cell<Duration>);
impl Clock for LatePoll {
    fn elapsed(&self) -> Duration {
        self.0.get()
    }
    fn sleep(&self, wait: Duration) {
        self.0.set(self.0.get() + wait);
    }
}

#[test]
fn late_poll_skips_missed_deadlines_and_stops_on_time() {
    let clock = LatePoll(Cell::default());
    let mut polls = Vec::new();
    let mut bytes = Vec::new();
    let complete = write_recording(
        &mut bytes,
        Vec::<u8>::new(),
        || {
            polls.push(clock.elapsed());
            assert!(polls.len() <= 2, "unexpected extra poll");
            clock.0.set(Duration::from_millis(610).max(clock.elapsed()));
            vec![42]
        },
        Duration::from_millis(950),
        Duration::from_millis(250),
        LIMIT,
        &clock,
    )
    .unwrap();
    assert!(complete);
    assert_eq!(polls, [Duration::ZERO, Duration::from_millis(750)]);
    assert_eq!(clock.elapsed(), Duration::from_millis(950));
}

#[test]
fn size_stop_keeps_only_whole_samples() {
    let mut bytes = Vec::new();
    let clock = LatePoll(Cell::default());
    let complete = write_recording(
        &mut bytes,
        Vec::<u8>::new(),
        || "x".repeat(100),
        Duration::from_secs(2),
        Duration::from_millis(250),
        250,
        &clock,
    )
    .unwrap();
    assert!(!complete);
    assert!(bytes.len() <= 250);
    let doc: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(doc["samples"].as_array().unwrap().len(), 1);
    assert_eq!(doc["stop"], "size_limit");
}

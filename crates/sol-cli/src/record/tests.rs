#![allow(clippy::unwrap_used)]

use super::*;
use crate::{Cli, Command};
use clap::Parser;
use sol_core::recording::{BACKEND_LABELS, Recording, Sequence, Stop};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;

#[test]
fn record_defaults_and_long_durations() {
    let parse = |extra: &[&str]| {
        let cli =
            Cli::try_parse_from(["sol", "record", "--out", "new"].into_iter().chain(extra.iter().copied()))
                .unwrap();
        let Command::Record(options) = cli.command else { panic!() };
        (options.duration, options.interval_ms, options.continuous, options.max_storage_mib)
    };
    assert_eq!(parse(&[]), (60, 1000, false, None));
    assert_eq!(parse(&["--duration", "86400", "--interval-ms", "5000"]), (86400, 5000, false, None));
    assert_eq!(parse(&["--continuous", "--max-storage-mib", "64"]), (60, 1000, true, Some(64)));
    for args in [
        &["--simulate", "0"][..],
        &["--duration", "0"],
        &["--interval-ms", "5001"],
        &["--interval-ms", "249"],
        &["--max-storage-mib", "0"],
        // A continuous capture has no duration.
        &["--continuous", "--duration", "60"],
    ] {
        let argv = ["sol", "record", "--out", "unused"].into_iter().chain(args.iter().copied());
        assert!(Cli::try_parse_from(argv).is_err(), "{args:?}");
    }
}

#[test]
fn fixed_samples_require_simulation_and_exclude_timed_options() {
    let parse = |args: &[&str]| {
        Cli::try_parse_from(
            ["sol", "record", "--out", "unused", "--simulate-samples"]
                .into_iter()
                .chain(args.iter().copied()),
        )
    };
    assert!(parse(&["8", "--simulate", "1"]).is_ok());
    for args in [
        &["8"][..],
        &["0", "--simulate", "1"],
        &["8", "--simulate", "1", "--duration", "2"],
        &["8", "--simulate", "1", "--continuous"],
        &["8", "--simulate", "1", "--interval-ms", "250"],
    ] {
        assert!(parse(args).is_err(), "{args:?}");
    }
}

#[test]
fn a_storage_budget_must_hold_two_full_segments() {
    assert_eq!(budget_bytes(64, LIMIT).unwrap(), 64 << 20);
    let refused = budget_bytes(63, LIMIT).unwrap_err().to_string();
    assert!(refused.contains("two full segments of 32 MiB"), "{refused}");
    assert!(
        refused.contains("--max-storage-mib 63 can't be used") && refused.contains("at least 64 MiB"),
        "{refused}"
    );
    // Smaller segments need a smaller budget, rounded up to whole MiB.
    assert_eq!(budget_bytes(1, 4096).unwrap(), 1 << 20);
    let refused = budget_bytes(2, 1536 << 10).unwrap_err().to_string();
    assert!(refused.contains("two full segments of 1572864 bytes, so at least 3 MiB"), "{refused}");
    // A budget too large to count in bytes is refused, not wrapped round.
    let refused = budget_bytes(u64::MAX, LIMIT).unwrap_err().to_string();
    assert!(refused.contains("is too large"), "{refused}");
}

/// Virtual time, and when capture is asked to stop, if it is.
#[derive(Default)]
struct TestClock(Cell<Duration>, Option<Duration>);
impl Clock for TestClock {
    fn elapsed(&self) -> Duration {
        self.0.get()
    }
    fn wait(&self, wait: Duration) -> bool {
        let until = self.0.get() + wait;
        match self.1 {
            Some(stop) if stop <= until => {
                self.0.set(stop.max(self.0.get()));
                true
            }
            _ => {
                self.0.set(until);
                false
            }
        }
    }
}

fn poll_times(first_poll_ms: u64) -> Vec<u128> {
    let clock = TestClock::default();
    let mut due = polls(Some(Duration::from_millis(950)), Duration::from_millis(250), &clock);
    let mut times = Vec::new();
    while due() == Due::Sample {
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
fn fixed_samples_ignore_elapsed_time_but_honor_a_stop_request() {
    let cli = Cli::try_parse_from([
        "sol",
        "record",
        "--out",
        "unused",
        "--simulate",
        "1",
        "--simulate-samples",
        "2",
    ])
    .unwrap();
    let Command::Record(options) = cli.command else { panic!() };
    let clock = TestClock(Cell::default(), Some(Duration::from_secs(120)));
    let mut poll = capture_polls(&options, &clock);
    assert_eq!(poll(), Due::Sample);
    clock.0.set(Duration::from_secs(90));
    assert_eq!(poll(), Due::Sample);
    assert_eq!(poll(), Due::Complete);

    let mut interrupted = capture_polls(&options, &clock);
    assert_eq!(interrupted(), Due::Sample);
    clock.0.set(Duration::from_secs(120));
    assert_eq!(interrupted(), Due::Interrupted);
}

#[test]
fn a_poll_finishing_exactly_on_a_deadline_does_not_skip_it() {
    assert_eq!(poll_times(250), [0, 250, 500, 750]);
    assert_eq!(poll_times(500), [0, 500, 750]);
}

/// The schedule's answers, and when each came, until it stops sampling.
fn schedule(duration: Option<u64>, stop_ms: u64) -> Vec<(u128, Due)> {
    let clock = TestClock(Cell::default(), Some(Duration::from_millis(stop_ms)));
    let mut due = polls(duration.map(Duration::from_millis), Duration::from_millis(1000), &clock);
    let mut answers = Vec::new();
    loop {
        let answer = due();
        answers.push((clock.elapsed().as_millis(), answer));
        if answer != Due::Sample {
            return answers;
        }
        assert!(answers.len() < 100, "the schedule never stopped");
    }
}

#[test]
fn a_stop_request_ends_the_schedule_promptly_even_mid_wait() {
    // Continuous: polls at 0 and 1000 ms, then the request at 1100 ms ends the wait for 2000.
    assert_eq!(schedule(None, 1100), [(0, Due::Sample), (1000, Due::Sample), (1100, Due::Interrupted)]);
    // With a duration, the same request ends it early; after the duration, it isn't needed.
    assert_eq!(schedule(Some(5000), 1100), [(0, Due::Sample), (1000, Due::Sample), (1100, Due::Interrupted)]);
    assert_eq!(schedule(Some(1500), 9000).last(), Some(&(1500, Due::Complete)));
    // A request that came while a sample was being taken is seen before the next one.
    assert_eq!(schedule(None, 0), [(0, Due::Interrupted)]);
}

/// Segments in memory. Segment `fail` refuses writes past its first `fail_after` bytes.
#[derive(Default)]
struct Memory {
    published: BTreeMap<usize, Vec<u8>>,
    /// Each unfinished segment's partial file, written through as it's written.
    partials: Rc<RefCell<BTreeMap<usize, Vec<u8>>>>,
    discarded: Vec<usize>,
    /// The most bytes held at once, counting the segment being written.
    peak: Rc<Cell<u64>>,
    created: usize,
    fail: Option<(usize, usize)>,
    /// Segments moved away before they are discarded, and one whose delete is refused.
    moved: Vec<usize>,
    undeletable: Option<usize>,
    /// When each write and sync happened, by the clock, with the segment's length then.
    clock: Rc<TestClock>,
    events: Rc<RefCell<Vec<(Duration, Event)>>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Event {
    Wrote(usize),
    Synced(usize),
}

struct Sink {
    n: usize,
    bytes: Vec<u8>,
    held: u64,
    peak: Rc<Cell<u64>>,
    fail_after: Option<usize>,
    partials: Rc<RefCell<BTreeMap<usize, Vec<u8>>>>,
    clock: Rc<TestClock>,
    events: Rc<RefCell<Vec<(Duration, Event)>>>,
}

impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.fail_after.is_some_and(|after| self.bytes.len() + buf.len() > after) {
            return Err(io::Error::new(io::ErrorKind::StorageFull, "the disk is full"));
        }
        self.bytes.extend_from_slice(buf);
        self.partials.borrow_mut().entry(self.n).or_default().extend_from_slice(buf);
        self.peak.set(self.peak.get().max(self.held + self.bytes.len() as u64));
        self.events.borrow_mut().push((self.clock.elapsed(), Event::Wrote(self.bytes.len())));
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Durable for Sink {
    fn sync(&mut self) -> io::Result<()> {
        self.events.borrow_mut().push((self.clock.elapsed(), Event::Synced(self.bytes.len())));
        Ok(())
    }
}

impl Storage for Memory {
    type Segment = Sink;
    fn create(&mut self, n: usize) -> io::Result<Sink> {
        self.created += 1;
        assert!(self.partials.borrow_mut().insert(n, Vec::new()).is_none(), "partial {n} created twice");
        let fail_after = self.fail.filter(|&(n, _)| n == self.created).map(|(_, after)| after);
        let held = self.published.values().map(|s| s.len() as u64).sum();
        Ok(Sink {
            n,
            bytes: Vec::new(),
            held,
            peak: self.peak.clone(),
            fail_after,
            partials: self.partials.clone(),
            clock: self.clock.clone(),
            events: self.events.clone(),
        })
    }
    fn publish(&mut self, mut segment: Sink, n: usize) -> io::Result<u64> {
        segment.sync()?;
        let size = segment.bytes.len() as u64;
        self.partials.borrow_mut().remove(&n);
        assert!(self.published.insert(n, segment.bytes).is_none(), "segment {n} published twice");
        Ok(size)
    }
    fn abandon(&mut self, segment: Sink, n: usize) -> bool {
        let mut partials = self.partials.borrow_mut();
        if segment.bytes.is_empty() {
            partials.remove(&n);
        }
        partials.contains_key(&n)
    }
    fn discard(&mut self, n: usize) -> io::Result<()> {
        if self.undeletable == Some(n) {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied));
        }
        if self.moved.contains(&n) {
            self.published.remove(&n);
            return Err(io::Error::from(io::ErrorKind::NotFound));
        }
        self.published.remove(&n).ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        self.discarded.push(n);
        Ok(())
    }
    fn name(&self, n: usize) -> PathBuf {
        PathBuf::from(format!("memory/{n}"))
    }
}

fn simulated() -> TimedCapture {
    let mut capture = TimedCapture::default();
    capture.open("simulated", || Ok(Box::new(SimBackend::new(backends::simulated(1, 0.0, false)))));
    capture
}

#[test]
fn rolling_retention_discards_only_the_oldest_segments_and_keeps_to_its_budget() {
    const SEGMENT: usize = 4096;
    let budget = 3 * SEGMENT as u64;
    let mut storage = Memory::default();
    let outcome = record(&mut simulated(), &mut storage, SEGMENT, Some(budget), samples(40)).unwrap();
    assert_eq!(outcome.stop, Stop::Complete);
    let total = storage.created;
    assert!(total >= 6, "{total} segments");
    // The oldest go first, in order, and what's left is the newest, as the outcome says.
    let kept: Vec<usize> = storage.published.keys().copied().collect();
    assert_eq!(outcome.kept, kept[0]..total + 1);
    assert!(outcome.kept.eq(kept.iter().copied()));
    assert_eq!(storage.discarded, (1..kept[0]).collect::<Vec<_>>());
    assert_eq!(*kept.last().unwrap(), total);
    // Never more than the budget, counting the segment being written.
    assert!(storage.peak.get() <= budget, "{} of {budget} bytes", storage.peak.get());
    // What's kept is checked as a suffix whose missing start was discarded.
    let links =
        storage.published.iter().map(|(n, bytes)| (n.to_string(), Recording::from_json(bytes).unwrap()));
    let summary = Sequence::new(links.collect()).unwrap().summary();
    assert!(summary.discarded_prefix());
    assert_eq!(summary.retention.unwrap().discarded as usize, kept[0] - 1);
}

#[test]
fn the_newest_completed_segment_is_kept_even_under_a_budget_too_small_for_two() {
    // The CLI refuses such a budget; `record` still never deletes the segment before the one
    // it writes.
    let mut storage = Memory::default();
    let outcome = record(&mut simulated(), &mut storage, 4096, Some(4096), samples(40)).unwrap();
    let total = storage.created;
    assert!(total >= 3, "{total} segments");
    assert_eq!(outcome.kept, total - 1..total + 1);
}

#[test]
fn without_a_budget_every_segment_is_kept() {
    let mut storage = Memory::default();
    let outcome = record(&mut simulated(), &mut storage, 4096, None, samples(40)).unwrap();
    // A long capture needs only the two endpoints, even without a storage budget.
    assert_eq!(outcome.kept, 1..storage.created + 1);
    assert!(outcome.kept.eq(storage.published.keys().copied()));
    assert!(storage.discarded.is_empty());
}

#[test]
fn a_storage_failure_keeps_the_completed_segments_and_says_which() {
    let mut storage = Memory { fail: Some((3, 1000)), ..Memory::default() };
    let failure = record(&mut simulated(), &mut storage, 4096, None, samples(40)).unwrap_err();
    assert_eq!(failure.failed, Failed::Writing(3));
    assert_eq!(failure.error.kind(), io::ErrorKind::StorageFull);
    assert_eq!(failure.kept, 1..3);
    // The unfinished segment isn't published; the completed ones are whole.
    assert_eq!(storage.published.keys().copied().collect::<Vec<_>>(), [1, 2]);
    for bytes in storage.published.values() {
        assert_eq!(Recording::from_json(bytes).unwrap().summary().stop, Stop::Rotated);
    }
}

#[test]
fn an_interrupted_capture_keeps_its_last_segment() {
    let mut storage = Memory::default();
    let mut n = 0;
    let poll = || {
        n += 1;
        if n > 12 { Due::Interrupted } else { Due::Sample }
    };
    let outcome = record(&mut simulated(), &mut storage, 4096, None, poll).unwrap();
    assert_eq!(outcome.stop, Stop::Interrupted);
    let last = storage.published.values().last().unwrap();
    assert_eq!(Recording::from_json(last).unwrap().summary().stop, Stop::Interrupted);
}

#[test]
fn rotation_keeps_every_scheduled_sample() {
    let clock = TestClock::default();
    let mut capture = TimedCapture::default();
    capture.open("simulated", || Ok(Box::new(SimBackend::new(backends::simulated(1, 0.0, false)))));
    let mut poll = polls(Some(Duration::from_secs(5)), Duration::from_millis(250), &clock);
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
    let path = Path::new("my capture.json");
    let saved = SegmentNames { path, kept: 2..5 };
    assert_eq!(saved.to_string(), r#""my capture.2.json" "my capture.3.json" "my capture.4.json""#);
    assert_eq!(saved.summary(), r#""my capture.2.json" through "my capture.4.json""#);
    assert_eq!(SegmentNames { path, kept: 1..2 }.summary(), r#""my capture.json""#);
}

#[test]
fn a_long_validation_command_streams_in_bounded_writes() {
    use std::fmt::{self, Write};

    // Count separators without retaining the command. A single write of the joined
    // argument list would exceed this sink's buffer even for a modest capture.
    struct CountingWriter {
        spaces: usize,
    }
    impl Write for CountingWriter {
        fn write_str(&mut self, text: &str) -> fmt::Result {
            assert!(text.len() <= 64, "received {} bytes in one write", text.len());
            self.spaces += text.matches(' ').count();
            Ok(())
        }
    }

    let saved = SegmentNames { path: Path::new("capture.json"), kept: 1..10_001 };
    let mut sink = CountingWriter { spaces: 0 };
    write!(sink, "{saved}").unwrap();
    assert_eq!(sink.spaces, 9_999);
    assert_eq!(saved.summary(), "capture.json through capture.10000.json");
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

#[test]
fn a_segment_moved_away_counts_as_discarded_and_a_refused_delete_says_which() {
    const SEGMENT: usize = 4096;
    let budget = Some(3 * SEGMENT as u64);
    // Segment 1 moved away, as to be shared: capture goes on, and segment 2 says it's gone.
    let mut storage = Memory { moved: vec![1], ..Memory::default() };
    let outcome = record(&mut simulated(), &mut storage, SEGMENT, budget, samples(40)).unwrap();
    assert_eq!(outcome.stop, Stop::Complete);
    assert!(!outcome.kept.contains(&1));
    assert_eq!(storage.discarded.first(), Some(&2));
    // A delete refused stops capture, naming the segment it couldn't delete, which is kept.
    let mut storage = Memory { undeletable: Some(1), ..Memory::default() };
    let failure = record(&mut simulated(), &mut storage, SEGMENT, budget, samples(40)).unwrap_err();
    assert_eq!(failure.failed, Failed::Discarding(1));
    assert_eq!(failure.error.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(failure.kept, 1..storage.created + 1);
}

#[test]
fn a_capture_failure_is_told_from_a_storage_failure() {
    // Discovery of 64 GPUs doesn't fit a 4 KiB segment: capture's problem, not storage's.
    let mut capture = TimedCapture::default();
    capture.open("simulated", || Ok(Box::new(SimBackend::new(backends::simulated(64, 0.0, false)))));
    let failure = record(&mut capture, &mut Memory::default(), 4096, None, samples(1)).unwrap_err();
    assert_eq!(failure.failed, Failed::Capturing(1));
    assert!(failure.kept.is_empty());
}

#[test]
fn any_segment_left_from_an_earlier_capture_is_found_before_capture_starts() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("capture.json");
    // Not segments of this recording.
    for other in ["capture.json.bak", "capture.x.json", "capture..json", "other.2.json", "capture.2.txt"] {
        fs::write(dir.path().join(other), "").unwrap();
    }
    assert_eq!(taken_segment(&first).unwrap(), None);
    // A budget's run leaves its newest segments, far past the second.
    fs::write(dir.path().join("capture.38.json"), "").unwrap();
    assert_eq!(taken_segment(&first).unwrap(), Some(dir.path().join("capture.38.json")));
    fs::write(&first, "").unwrap();
    assert_eq!(taken_segment(&first).unwrap(), Some(first.clone()));
    // Without an extension, as `segment_path` names them.
    let bare = dir.path().join("bare");
    assert_eq!(taken_segment(&bare).unwrap(), None);
    fs::write(dir.path().join("bare.3"), "").unwrap();
    assert_eq!(taken_segment(&bare).unwrap(), Some(dir.path().join("bare.3")));
    // A folder that doesn't exist holds nothing.
    assert_eq!(taken_segment(&dir.path().join("missing/capture.json")).unwrap(), None);
}

#[test]
fn everything_written_is_synced_before_capture_waits_for_the_next_sample() {
    let clock = Rc::new(TestClock::default());
    let mut storage = Memory { clock: clock.clone(), ..Memory::default() };
    let poll = polls(Some(Duration::from_secs(10)), Duration::from_secs(1), &*clock);
    record(&mut simulated(), &mut storage, LIMIT, None, poll).unwrap();
    let events = storage.events.borrow();
    // The clock moves only while capture waits, so a sync at the moment of the write comes
    // before the wait and before the next read, however long that read then takes.
    for (i, &(written_at, event)) in events.iter().enumerate() {
        let Event::Wrote(end) = event else { continue };
        let synced = events[i..].iter().find(|(_, e)| matches!(e, Event::Synced(n) if *n >= end));
        assert!(
            matches!(synced, Some(&(t, _)) if t == written_at),
            "byte {end}, written at {written_at:?}, synced: {synced:?}"
        );
    }
    let samples =
        storage.published[&1].windows(b"\"readings\"".len()).filter(|w| w == b"\"readings\"").count();
    assert!(samples >= 10, "{samples} samples");
}

#[test]
fn a_storage_failure_keeps_what_the_unfinished_segment_held() {
    let mut storage = Memory { fail: Some((1, 6000)), ..Memory::default() };
    let failure = record(&mut simulated(), &mut storage, LIMIT, None, samples(40)).unwrap_err();
    assert_eq!((failure.failed, failure.partial), (Failed::Writing(1), Some(1)));
    let partials = storage.partials.borrow();
    let recovered = Recording::recover(&partials[&1]).unwrap();
    assert!(recovered.samples >= 1, "{recovered:?}");
    assert_eq!(recovered.recording.summary().stop, Stop::Recovered);
}

#[test]
fn an_unfinished_segment_that_holds_nothing_is_not_kept() {
    // Discovery of 64 GPUs doesn't fit a 4 KiB segment, so nothing is written.
    let mut capture = TimedCapture::default();
    capture.open("simulated", || Ok(Box::new(SimBackend::new(backends::simulated(64, 0.0, false)))));
    let mut storage = Memory::default();
    let failure = record(&mut capture, &mut storage, 4096, None, samples(1)).unwrap_err();
    assert_eq!((failure.failed, failure.partial), (Failed::Capturing(1), None));
    assert!(storage.partials.borrow().is_empty());
}

#[test]
fn finished_segments_leave_no_partial_file() {
    let mut storage = Memory::default();
    let outcome = record(&mut simulated(), &mut storage, 4096, None, samples(20)).unwrap();
    assert!(outcome.kept.len() > 1);
    assert!(storage.partials.borrow().is_empty());
}

#[test]
fn on_disk_a_segment_is_its_partial_file_until_published_which_never_replaces_anything() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("capture.json");
    let mut files = Files::new(&first);
    let mut segment = files.create(2).unwrap();
    segment.write_all(b"held").unwrap();
    segment.sync().unwrap();
    let partial = dir.path().join("capture.2.json.partial");
    assert_eq!(fs::read(&partial).unwrap(), b"held");
    // A second capture can't take the same partial file.
    assert_eq!(files.create(2).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(files.publish(segment, 2).unwrap(), 4);
    assert!(!partial.exists());
    assert_eq!(fs::read(dir.path().join("capture.2.json")).unwrap(), b"held");

    // One whose name was taken meanwhile stays, as its partial file.
    fs::write(&first, "someone else's").unwrap();
    let segment = files.create(1).unwrap();
    assert!(files.publish(segment, 1).is_err());
    assert!(dir.path().join("capture.json.partial").exists());
    assert_eq!(fs::read(&first).unwrap(), b"someone else's");

    // Given up: kept when it holds anything, removed when it holds nothing.
    let mut segment = files.create(3).unwrap();
    segment.write_all(b"x").unwrap();
    assert!(files.abandon(segment, 3));
    assert!(dir.path().join("capture.3.json.partial").exists());
    let segment = files.create(4).unwrap();
    assert!(!files.abandon(segment, 4));
    assert!(!dir.path().join("capture.4.json.partial").exists());
}

#[test]
fn a_partial_file_left_by_an_earlier_capture_is_found_before_capture_starts() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("capture.json");
    for other in ["other.json.partial", "capture.json.partial.bak", "capture.x.json.partial"] {
        fs::write(dir.path().join(other), "").unwrap();
    }
    assert_eq!(taken_segment(&first).unwrap(), None);
    fs::write(dir.path().join("capture.7.json.partial"), "").unwrap();
    let taken = taken_segment(&first).unwrap().unwrap();
    assert_eq!(taken, dir.path().join("capture.7.json.partial"));
    assert!(is_partial(&taken));
    fs::remove_file(&taken).unwrap();
    fs::write(dir.path().join("capture.json.partial"), "").unwrap();
    assert_eq!(taken_segment(&first).unwrap(), Some(dir.path().join("capture.json.partial")));
}

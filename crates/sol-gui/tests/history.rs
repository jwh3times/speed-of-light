//! The history graphs' buffer (MON-6): the last hour of each GPU's readings, kept by the GUI core
//! from its 1 Hz `Status` poll whether the window is open or not. No hardware.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use sol_core::backend::GpuDevice;
use sol_core::device::{DeviceId, Telemetry};
use sol_core::units::Celsius;
use sol_gui::{History, HistoryView};
use sol_ipc::{DeviceStatus, FanModeView};
use std::sync::LazyLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

mod common;
use common::*;

/// Where the tests' monotonic clock starts.
static START: LazyLock<Instant> = LazyLock::new(Instant::now);

/// `secs` seconds after an arbitrary start, on the wall clock.
fn wall(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_800_000_000 + secs)
}

/// Record a poll `secs` seconds after the start, with the wall clock telling the time too.
fn record(history: &mut History, secs: u64, devices: &[DeviceStatus]) {
    history.record(*START + Duration::from_secs(secs), wall(secs), devices);
}

fn id(id: &str) -> DeviceId {
    DeviceId(id.into())
}

fn chart<'a>(view: &'a HistoryView, title: &str) -> &'a sol_gui::ChartView {
    view.charts.iter().find(|c| c.title == title).unwrap_or_else(|| panic!("no chart {title}"))
}

fn status(id: &str, telemetry: Option<Telemetry>) -> DeviceStatus {
    DeviceStatus {
        info: sim(id).info().clone(),
        capabilities: None,
        telemetry,
        telemetry_error: None,
        fan_mode: FanModeView::Firmware,
        active_profile: None,
        notices: Vec::new(),
    }
}

fn hot(id: &str, temp: f32) -> DeviceStatus {
    status(id, Some(Telemetry { gpu_temp: Some(Celsius(temp)), ..Telemetry::default() }))
}

/// One series of the view, by its chart's title and its own label.
fn series<'a>(view: &'a HistoryView, chart: &str, label: &str) -> &'a [Option<f64>] {
    let c = view.charts.iter().find(|c| c.title == chart).unwrap_or_else(|| panic!("no chart {chart}"));
    let s =
        c.series.iter().find(|s| s.label == label).unwrap_or_else(|| panic!("no series {label} in {chart}"));
    &s.values
}

fn temps(view: &HistoryView) -> &[Option<f64>] {
    series(view, "Temperature", "GPU")
}

// Through the GUI core: its poll is the only thing that fills the history.

fn no_profiles() -> std::path::PathBuf {
    std::env::temp_dir().join("sol-gui-tests-history-no-profiles")
}

#[tokio::test]
async fn every_poll_fills_the_history_with_no_window_open() {
    let dir = tempfile::tempdir().unwrap();
    let running = Running::new(dir.path(), 2);
    let (mut gui, _) = gui_with_profiles(&running, &no_profiles());

    // The shell polls from start to quit; with the window closed, nothing reads what it returns.
    for _ in 0..5 {
        running.run(1);
        gui.poll().await;
    }

    let view = gui.history().unwrap();
    assert_eq!(view.device, "sim:0", "the selected GPU");
    assert_eq!(view.times.len(), 5);
    let now = running.gpus[0].telemetry().unwrap().gpu_temp.unwrap().0;
    assert_eq!(temps(&view).last(), Some(&Some(f64::from(now))));
    assert!(temps(&view).iter().all(Option::is_some), "{:?}", temps(&view));

    gui.select_device("sim:1").unwrap();
    assert_eq!(gui.history().unwrap().device, "sim:1");
}

#[tokio::test]
async fn a_poll_while_the_service_is_down_is_a_gap() {
    let dir = tempfile::tempdir().unwrap();
    let running = Running::new(dir.path(), 1);
    running.run(1);
    let (mut gui, link) = gui_with_profiles(&running, &no_profiles());
    gui.poll().await;

    link.take_down(sol_gui::Unreachable::Stopped);
    gui.poll().await;
    link.bring_up();
    gui.poll().await;

    let view = gui.history().unwrap();
    let present: Vec<bool> = temps(&view).iter().map(Option::is_some).collect();
    assert_eq!(present, [true, false, true]);
}

#[test]
fn it_keeps_an_hour_per_gpu_and_drops_the_oldest() {
    let mut history = History::default();
    for s in 0..=3600 {
        record(&mut history, s, &[hot("sim:0", s as f32 % 90.0)]);
    }

    let view = history.view(&id("sim:0")).unwrap();

    assert_eq!(view.times.len(), 3600);
    // The first poll, at 0 s, has gone; the second is now the oldest.
    assert_eq!(temps(&view).first(), Some(&Some(1.0)));
    assert_eq!(temps(&view).last(), Some(&Some(0.0)), "3600 % 90");
    assert_eq!(view.times[1] - view.times[0], 1.0, "times are in seconds");
}

#[test]
fn slower_polls_still_keep_only_the_last_hour() {
    // A busy PC delays the poll: here one every 2 s, so an hour holds 1800 slots, not 3600.
    let mut history = History::default();
    for i in 0..2000 {
        record(&mut history, 2 * i, &[hot("sim:0", 50.0)]);
    }

    let view = history.view(&id("sim:0")).unwrap();

    let (oldest, newest) = (view.times[0], *view.times.last().unwrap());
    assert_eq!(newest - oldest, 3600.0, "{oldest}..{newest}");
    assert_eq!(view.times.len(), 1801);
}

#[test]
fn a_sensor_the_driver_doesnt_expose_is_a_gap_never_zero() {
    let mut history = History::default();
    record(&mut history, 0, &[status("sim:0", Some(Telemetry::default()))]);
    record(&mut history, 1, &[hot("sim:0", 60.0)]);

    let view = history.view(&id("sim:0")).unwrap();

    assert_eq!(temps(&view), [None, Some(60.0)]);
    assert_eq!(series(&view, "Clocks", "Core"), [None, None]);
}

#[test]
fn a_failed_read_is_a_gap_not_the_stale_reading() {
    // The service keeps the last good telemetry beside the error; the dashboard hides it, and
    // so does the history.
    let mut stale = hot("sim:0", 64.0);
    stale.telemetry_error = Some("the driver stopped answering".into());
    let mut history = History::default();
    record(&mut history, 0, &[hot("sim:0", 64.0)]);
    record(&mut history, 1, &[stale]);

    assert_eq!(temps(&history.view(&id("sim:0")).unwrap()), [Some(64.0), None]);
}

#[test]
fn a_poll_that_couldnt_reach_the_service_is_a_gap_for_every_gpu() {
    let mut history = History::default();
    record(&mut history, 0, &[hot("sim:0", 50.0), hot("sim:1", 70.0)]);
    record(&mut history, 1, &[]);
    record(&mut history, 2, &[hot("sim:0", 51.0), hot("sim:1", 71.0)]);

    assert_eq!(temps(&history.view(&id("sim:0")).unwrap()), [Some(50.0), None, Some(51.0)]);
    assert_eq!(temps(&history.view(&id("sim:1")).unwrap()), [Some(70.0), None, Some(71.0)]);
}

#[test]
fn a_gpu_first_seen_later_has_gaps_before_it() {
    let mut history = History::default();
    record(&mut history, 0, &[hot("sim:0", 50.0)]);
    record(&mut history, 1, &[hot("sim:0", 50.0), hot("sim:1", 70.0)]);

    let view = history.view(&id("sim:1")).unwrap();

    assert_eq!(view.times.len(), 2);
    assert_eq!(temps(&view), [None, Some(70.0)]);
    assert!(history.view(&id("sim:2")).is_none(), "no history for a GPU never seen");
}

#[test]
fn a_gpu_that_left_goes_once_its_last_reading_is_an_hour_old() {
    let mut history = History::default();
    record(&mut history, 0, &[hot("sim:0", 50.0), hot("sim:1", 70.0)]);
    for s in 1..3600 {
        record(&mut history, s, &[hot("sim:0", 50.0)]);
    }
    assert!(history.view(&id("sim:1")).is_some(), "its reading at 0 s is still in the hour");

    record(&mut history, 3600, &[hot("sim:0", 50.0)]);

    assert!(history.view(&id("sim:1")).is_none());
    assert!(history.view(&id("sim:0")).is_some());
}

#[test]
fn each_fan_has_its_own_line_and_a_missing_fan_is_a_gap() {
    use sol_core::device::FanReading;
    use sol_core::units::Percent;
    let fans = |duties: &[(u32, f32)]| {
        let fans = duties
            .iter()
            .map(|&(index, d)| FanReading { index, duty: Some(Percent::new(d).unwrap()), rpm: None })
            .collect();
        status("sim:0", Some(Telemetry { fans, ..Telemetry::default() }))
    };
    let mut history = History::default();
    record(&mut history, 0, &[fans(&[(0, 30.0)])]);
    record(&mut history, 1, &[fans(&[(0, 35.0), (1, 40.0)])]);
    record(&mut history, 2, &[fans(&[(1, 45.0)])]);

    let view = history.view(&id("sim:0")).unwrap();

    assert_eq!(series(&view, "Fan duty", "Fan 1"), [Some(30.0), Some(35.0), None]);
    assert_eq!(series(&view, "Fan duty", "Fan 2"), [None, Some(40.0), Some(45.0)]);
}

#[test]
fn each_line_says_its_latest_value_and_its_range_in_words() {
    // The graphs are pictures: a screen reader gets these instead, and so does anyone who wants
    // the numbers.
    let mut history = History::default();
    record(&mut history, 0, &[hot("sim:0", 48.4)]);
    record(&mut history, 1, &[status("sim:0", Some(Telemetry::default()))]);
    record(&mut history, 2, &[hot("sim:0", 71.0)]);
    record(&mut history, 3, &[hot("sim:0", 66.0)]);

    let view = history.view(&id("sim:0")).unwrap();
    let summary = |chart: &str, label: &str| {
        let c = view.charts.iter().find(|c| c.title == chart).unwrap();
        c.series.iter().find(|s| s.label == label).unwrap().summary.clone()
    };

    assert_eq!(summary("Temperature", "GPU"), "now 66 °C; over the last hour 48 to 71 °C");
    assert_eq!(summary("Clocks", "Core"), "n/a: no readings");
}

#[test]
fn setting_the_clock_back_keeps_the_times_in_order() {
    // The slots are kept by a clock that only moves forward. The wall clock only labels them,
    // counted back from the newest poll.
    let mut history = History::default();
    let at = |s| *START + Duration::from_secs(s);
    history.record(at(0), wall(1000), &[hot("sim:0", 50.0)]);
    history.record(at(1), wall(1001), &[hot("sim:0", 51.0)]);
    history.record(at(2), wall(500), &[hot("sim:0", 52.0)]);

    let view = history.view(&id("sim:0")).unwrap();

    let newest = 1_800_000_500.0;
    assert_eq!(view.times, [newest - 2.0, newest - 1.0, newest]);
    assert_eq!(temps(&view), [Some(50.0), Some(51.0), Some(52.0)], "nothing was dropped");
}

#[test]
fn percentages_always_span_0_to_100_and_other_units_fit_their_readings() {
    let mut history = History::default();
    record(&mut history, 0, &[hot("sim:0", 50.0)]);

    let view = history.view(&id("sim:0")).unwrap();

    assert_eq!(chart(&view, "Utilization").range, Some([0.0, 100.0]));
    assert_eq!(chart(&view, "Fan duty").range, Some([0.0, 100.0]));
    assert_eq!(chart(&view, "Temperature").range, None);
}

#[test]
fn a_graph_with_no_lines_says_so() {
    let mut history = History::default();
    record(&mut history, 0, &[hot("sim:0", 50.0)]);

    let view = history.view(&id("sim:0")).unwrap();

    let fans = chart(&view, "Fan duty");
    assert!(fans.series.is_empty());
    assert_eq!(fans.empty_note.as_deref(), Some("No fan duty readings."));
    assert_eq!(chart(&view, "Temperature").empty_note, None);
}

#[test]
fn a_pause_in_the_polls_breaks_the_line() {
    // Sleep, or a stalled GUI: the graphs mustn't draw a straight line across the time nothing
    // was read, so a gap goes in after the last reading before it.
    let mut history = History::default();
    for s in [0, 1, 2, 300, 301] {
        record(&mut history, s, &[hot("sim:0", 50.0)]);
    }

    let view = history.view(&id("sim:0")).unwrap();

    let start = view.times[0];
    let times: Vec<f64> = view.times.iter().map(|t| t - start).collect();
    assert_eq!(times, [0.0, 1.0, 2.0, 3.0, 300.0, 301.0]);
    assert_eq!(temps(&view), [Some(50.0), Some(50.0), Some(50.0), None, Some(50.0), Some(50.0)]);
}

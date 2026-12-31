//! The development GUI on the fake platform and in-memory service.
#![allow(clippy::unwrap_used)]
mod common;
#[path = "../examples/frames/monitor.rs"]
mod monitor;

use common::*;
use monitor::{Action, Browse, Monitor, simulation::feeds::Hub};

fn scripted_instance(m: &Monitor<'_>, name: &str) -> monitor::Instance {
    m.view().windows.iter().find(|w| w.label.starts_with(name)).unwrap().id
}

#[test]
fn graph_retains_peaks_and_keyboard_inspection_is_stable_as_time_advances() {
    let hub = Hub::default();
    let mut m = Monitor::new(&hub);
    m.act(Action::Toggle);
    m.act(Action::Lock(scripted_instance(&m, "Puzzle.exe")));
    for _ in 0..8 {
        m.tick();
    }
    m.act(Action::Browse(Browse::Seek(0)));
    assert_eq!(m.view().chart.unwrap().inspection, "0.008 s · 8.00 ms");
    m.act(Action::Browse(Browse::Seek(100)));
    assert_eq!(m.view().chart.unwrap().inspection, "2.000 s · 8.00 ms");
    m.act(Action::Browse(Browse::Worst));
    let plot = m.view().chart.unwrap();
    assert!(plot.columns.len() <= 320);
    assert_eq!(plot.columns[plot.marker.unwrap()].worst, 120.0);
    m.act(Action::Browse(Browse::Previous));
    m.tick();
    assert_eq!(m.view().chart.unwrap().inspection, "0.960 s · 8.00 ms");
    m.act(Action::Browse(Browse::Next));
    assert_eq!(m.view().chart.unwrap().inspection, "1.080 s · 120.00 ms");
    m.act(Action::Browse(Browse::Hour));
    m.act(Action::Browse(Browse::Worst));
    let chart = m.view().chart.unwrap();
    let peak = &chart.columns[chart.marker.unwrap()];
    assert_eq!(peak.worst, 120.0);
    assert!((peak.mean - 8.965517).abs() < 0.000001);
    m.act(Action::Browse(Browse::Follow));
    m.tick();
    assert_eq!(m.view().chart.unwrap().inspection, "2–3 s · mean 8.00 ms · worst 8.00 ms");
}

#[test]
fn delayed_reader_drains_bounded_batches_and_flags_only_the_lost_part() {
    let hub = Hub::default();
    let mut m = Monitor::new(&hub);
    m.act(Action::Toggle);
    let sprint = scripted_instance(&m, "Sprint.exe");
    m.act(Action::Lock(sprint));
    m.tick();
    assert_eq!(m.view().chart.unwrap().samples, 250);
    m.act(Action::Delay);
    for _ in 0..18 {
        m.tick();
    }
    // 4500 new intervals overflow this reader's 4096-slot queue.
    m.act(Action::Browse(Browse::Gap));
    let chart = m.view().chart.unwrap();
    assert_eq!(chart.samples, 4346);
    assert_eq!(chart.inspection, "0.250 s · Reader loss");
    assert_eq!(m.view().values.displayed, "1000.00 FPS");
    for _ in 0..222 {
        m.tick();
    }
    let minute = m.view().chart.unwrap();
    assert_eq!(minute.samples, 59_596);
    assert_eq!(minute.gaps, 0);
    // At exactly 60 seconds the gap expires. Step from the displayed frame.
    assert_eq!(minute.inspection, "60.250 s · 1.00 ms");
    m.act(Action::Browse(Browse::Previous));
    assert_eq!(m.view().chart.unwrap().inspection, "60.249 s · 1.00 ms");
    for _ in 0..22 {
        m.tick();
    }
    assert_eq!(m.view().chart.unwrap().samples, 60_000);
    m.act(Action::Browse(Browse::Hour));
    let hour = m.view().chart.unwrap();
    assert_eq!(hour.gaps, 1);
    assert_eq!(hour.samples, 66);
    m.act(Action::Restart(sprint));
    m.act(Action::Lock(scripted_instance(&m, "Sprint.exe")));
    m.tick();
    assert_eq!(m.view().chart.unwrap().session, "Sprint.exe · PID 314 · run 1 · completed");
    m.act(Action::Browse(Browse::Follow));
    let fresh = m.view().chart.unwrap();
    assert_eq!(fresh.samples, 1);
    assert_eq!(fresh.gaps, 0);
    assert_eq!(fresh.session, "Sprint.exe · PID 314 · run 2 · running");
    m.act(Action::Browse(Browse::Older));
    assert_eq!(m.view().chart.unwrap().samples, 66);
    m.act(Action::Browse(Browse::Worst));
    assert!(m.view().chart.unwrap().inspection.ends_with("worst 1.00 ms"));
}

#[test]
fn focus_and_capture_gaps_are_inspectable_without_inventing_stalls() {
    let hub = Hub::default();
    let mut m = Monitor::new(&hub);
    m.act(Action::Toggle);
    focus_orbit(&mut m);
    m.tick();
    m.act(Action::Focus(None));
    for _ in 0..8 {
        m.tick();
    }
    focus_orbit(&mut m);
    m.tick();
    m.act(Action::Interrupt);
    for _ in 0..7 {
        m.tick();
    }
    m.act(Action::Browse(Browse::Gap));
    let chart = m.view().chart.unwrap();
    assert_eq!(chart.gaps, 2);
    assert!(chart.columns[chart.marker.unwrap()].gap);
    assert!(chart.columns.iter().any(|c| c.worst == 0.0));
    assert_eq!(chart.inspection, "3.500 s · Capture interrupted");
    m.act(Action::Browse(Browse::Gap));
    assert_eq!(m.view().chart.unwrap().inspection, "0.750 s · Paused");
    m.act(Action::Browse(Browse::Worst));
    assert!(m.view().chart.unwrap().inspection.ends_with(" · 8.00 ms"));
    m.act(Action::Browse(Browse::Hour));
    assert_eq!(m.view().chart.unwrap().gaps, 2);
    m.act(Action::Browse(Browse::Worst));
    assert!(m.view().chart.unwrap().inspection.ends_with("worst 8.00 ms"));
}

#[tokio::test]
async fn browsing_completed_runs_preserves_live_values_and_leaves_no_record() {
    let dir = tempfile::tempdir().unwrap();
    let running = Running::new(dir.path(), 1);
    let (mut gui, _) = gui_with_profiles(&running, dir.path());
    let before = gui.poll().await;
    let status = || running.service.lock().unwrap().handle(sol_ipc::Request::Status);
    let initial = status();
    let files = || std::fs::read_dir(dir.path()).unwrap().count();
    let baseline = files();
    let hub = Hub::default();
    let mut m = Monitor::new(&hub).with_preferences(dir.path().join("preferences.toml"));
    m.act(Action::Toggle);
    let puzzle = scripted_instance(&m, "Puzzle.exe");
    m.act(Action::Lock(puzzle));
    for _ in 0..8 {
        m.tick();
    }
    m.act(Action::Restart(puzzle));
    m.act(Action::Lock(scripted_instance(&m, "Puzzle.exe")));
    m.tick();
    let current = m.view().chart.unwrap();
    assert_eq!(current.session, "Puzzle.exe · PID 312 · run 2 · running");
    assert_eq!(current.samples, 31);
    m.act(Action::Browse(Browse::Older));
    m.act(Action::Browse(Browse::Worst));
    for _ in 0..4 {
        m.tick();
    }
    let old = m.view().chart.unwrap();
    assert_eq!(old.session, "Puzzle.exe · PID 312 · run 1 · completed");
    assert_eq!(old.inspection, "1.080 s · 120.00 ms");
    assert_eq!(m.view().time, "1.25 s");
    m.act(Action::Browse(Browse::Newer));
    assert_eq!(m.view().chart.unwrap().samples, 142);
    assert_eq!(gui.poll().await, before);
    assert_eq!(status(), initial);
    let mut backend = sol_core::sim::SimBackend::new(running.gpus.clone());
    let diagnostic = sol_core::recording::Snapshot::capture(&mut backend).unwrap().to_json().unwrap();
    for private in ["Puzzle.exe", "inspection", "intervals", "chart", "120.00 ms"] {
        assert!(!diagnostic.contains(private));
    }
    m.act(Action::Toggle);
    assert!(m.view().chart.is_none());
    m.act(Action::Toggle);
    assert!(m.view().chart.is_none());
    focus_orbit(&mut m);
    m.tick();
    assert!(m.view().chart.is_some());
    drop(m);
    assert!(Monitor::new(&Hub::default()).view().chart.is_none());
    assert_eq!(files(), baseline);
}

#[test]
fn hitch_belongs_to_its_ending_second_and_survives_detail_expiry() {
    let hub = Hub::default();
    let mut m = Monitor::new(&hub);
    m.act(Action::Toggle);
    let puzzle = scripted_instance(&m, "Puzzle.exe");
    m.act(Action::Lock(puzzle));
    for _ in 0..8 {
        m.tick();
    }
    m.act(Action::Browse(Browse::Worst));
    let detail = m.view().chart.unwrap();
    // Puzzle skips the displays between 960 ms and 1080 ms.
    assert_eq!(detail.inspection, "1.080 s · 120.00 ms");
    assert_eq!(detail.samples, 236);
    m.act(Action::Browse(Browse::Hour));
    m.act(Action::Browse(Browse::Worst));
    let hour = m.view().chart.unwrap();
    assert_eq!(hour.samples, 2);
    // 120 ms plus 115 intervals of 8 ms, rounded only for display.
    assert_eq!(hour.inspection, "1–2 s · mean 8.97 ms · worst 120.00 ms");
    m.act(Action::Restart(puzzle));
    for _ in 0..239 {
        m.tick();
    }
    m.act(Action::Browse(Browse::Detail));
    assert_eq!(m.view().chart.unwrap().samples, 32);
    m.tick();
    assert_eq!(m.view().chart.unwrap().samples, 0);
    m.act(Action::Browse(Browse::Hour));
    for _ in 0..14159 {
        m.tick();
    }
    assert_eq!(m.view().chart.unwrap().samples, 1);
    m.tick();
    assert!(m.view().chart.is_none());
}

#[tokio::test]
async fn automatic_exceptions_persist_by_executable_and_locks_override_them() {
    use monitor::Rule;
    let dir = tempfile::tempdir().unwrap();
    let running = Running::new(dir.path(), 2);
    let (mut gui, _) = gui_with_profiles(&running, dir.path());
    gui.poll().await;
    gui.select_device("sim:1").unwrap();
    let apps = gui.tuning().manager.apps;
    let path = dir.path().join("frames-example").join("targeting.toml");
    let hub = Hub::default();
    let mut m = Monitor::new(&hub).with_preferences(path.clone());
    m.act(Action::Toggle);
    focus_orbit(&mut m);
    let w = m.view().windows;
    m.act(Action::SetRule(w[0].id, Rule::Exclude));
    assert!(m.view().target.is_none());
    m.act(Action::SetRule(w[4].id, Rule::Include));
    drop(m);
    let hub = Hub::default();
    let mut m = Monitor::new(&hub).with_preferences(path);
    m.act(Action::Toggle);
    assert_eq!(m.view().windows[1].rule, Rule::Exclude);
    m.act(Action::Focus(Some(w[1].id)));
    m.tick();
    m.tick();
    assert_eq!(m.view().state, "Waiting");
    m.act(Action::Lock(w[1].id));
    m.act(Action::Focus(Some(w[4].id)));
    m.tick();
    m.tick();
    assert_eq!(m.view().target, Some(w[1].label.clone()));
    assert_eq!(m.view().state, "Active");
    m.act(Action::Release);
    m.tick();
    assert!(m.view().target.is_none());
    m.tick();
    assert_eq!(m.view().target, Some(w[4].label.clone()));
    m.act(Action::SetRule(w[4].id, Rule::Default));
    assert!(m.view().target.is_none());
    m.act(Action::SetRule(w[1].id, Rule::Default));
    focus_orbit(&mut m);
    assert_eq!(m.view().target, Some(w[0].label.clone()));
    assert_eq!(gui.tuning().manager.apps, apps);
    assert_eq!(gui.tuning().selected.as_deref(), Some("sim:1"));
}

#[test]
fn lock_follows_one_run_until_release_or_exit() {
    let hub = Hub::default();
    let mut m = Monitor::new(&hub);
    m.act(Action::Toggle);
    let w = m.view().windows;
    m.act(Action::Lock(w[1].id));
    let mut peer = hub.subscribe(monitor::OWNER, m.target().unwrap()).unwrap();
    focus_orbit(&mut m);
    m.act(Action::Focus(None));
    m.tick();
    assert!(m.view().locked);
    assert_eq!(m.view().target, Some(w[1].label.clone()));
    assert_eq!(m.view().time, "0.75 s");
    m.act(Action::Restart(w[3].id));
    assert!(m.view().locked);
    assert_eq!(m.view().time, "0.75 s");
    m.act(Action::Release);
    assert!(!m.view().locked);
    focus_orbit(&mut m);
    assert_eq!(m.view().target, Some(w[0].label.clone()));
    m.act(Action::Lock(w[1].id));
    m.act(Action::Restart(w[1].id));
    assert!(peer.read().is_err());
    assert!(!m.view().locked);
    assert_eq!(m.view().state, "Waiting");
    m.act(Action::Lock(w[1].id));
    assert!(m.view().target.is_none());
    m.tick();
    m.tick();
    assert_eq!(m.view().target, Some(w[0].label.clone()));
    m.act(Action::Focus(Some(m.view().windows[1].id)));
    m.tick();
    m.tick();
    assert_eq!(m.view().target.as_deref(), Some("Orbit.exe · PID 259 · run 2"));
    let current = m.view().windows[1].id;
    m.act(Action::Lock(current));
    m.tick();
    m.act(Action::Restart(current));
    m.tick();
    assert!(!m.view().locked);
    assert!(m.view().target.is_none());
    m.tick();
    assert_eq!(m.view().target.as_deref(), Some("Orbit.exe · PID 259 · run 3"));
    assert_eq!(m.view().state, "Gathering");
}

fn focus_orbit(frames: &mut Monitor<'_>) {
    frames.act(Action::Focus(Some(frames.view().windows[0].id)));
    frames.tick();
    frames.tick();
}

#[test]
fn foreground_needs_consecutive_activity_from_the_same_game() {
    let hub = Hub::default();
    let mut m = Monitor::new(&hub);
    m.act(Action::Toggle);
    let windows = m.view().windows;
    for window in &windows[2..] {
        m.act(Action::Focus(Some(window.id)));
        for _ in 0..4 {
            m.tick();
        }
        assert_eq!(m.view().state, "Waiting", "{}", window.label);
    }
    m.act(Action::Focus(Some(windows[0].id)));
    m.tick();
    assert!(m.view().target.is_none());
    m.act(Action::Focus(Some(windows[1].id)));
    m.tick();
    assert!(m.view().target.is_none());
    m.tick();
    assert_eq!(m.view().target.as_deref(), Some("Orbit.exe · PID 259 · run 1"));
    assert_eq!(m.view().state, "Gathering");
    m.tick();
    assert_eq!(m.view().state, "Active");
    m.act(Action::Focus(Some(windows[0].id)));
    assert_eq!(m.view().state, "Paused");
    m.tick();
    m.tick();
    assert_eq!(m.view().target.as_deref(), Some("Orbit.exe · PID 258 · run 1"));
    assert!(m.view().time.is_empty());
}

#[test]
fn scripted_game_displays_a_generated_frame_between_two_game_renders() {
    use monitor::simulation::Change;
    use std::time::Duration;

    // The rates alone cannot tell which kind of frame starts the stream.
    let mut frames = monitor::scripted_frames();
    let (start, first) = frames.next().unwrap();
    let (middle, second) = frames.next().unwrap();
    let (end, third) = frames.next().unwrap();
    assert_eq!([start, middle, end], [Duration::ZERO, Duration::from_millis(8), Duration::from_millis(16)]);
    assert!(matches!(first, Change::Displayed(1)));
    assert!(matches!(second, Change::Generated(1)));
    assert!(matches!(third, Change::Displayed(1)));
}

#[tokio::test]
async fn tray_and_window_share_measurements_without_a_gpu() {
    let dir = tempfile::tempdir().unwrap();
    let running = Running::new(dir.path(), 0);
    let (mut gui, _) = gui_with_profiles(&running, dir.path());
    let before = gui.poll().await;
    assert!(before.devices.is_empty());
    let hub = Hub::default();
    let mut frames = Monitor::new(&hub);
    assert_eq!(frames.view().state, "Disabled");
    assert!(!frames.view().enabled);
    frames.act(Action::Toggle);
    assert_eq!(frames.view().state, "Waiting");
    focus_orbit(&mut frames);
    assert_eq!(frames.view().state, "Gathering");
    frames.tick();
    let first = frames.view();
    assert_eq!(first.state, "Active");
    assert_eq!(first.values.displayed, "125.00 FPS");
    assert_eq!(first.values.mean, "8.00 ms");
    assert_eq!(first.values.low, "n/a · need 100 intervals");
    assert_eq!(first.values.very_low, "n/a · need 1000 intervals");
    assert_eq!(first.values.application, "62.50 FPS");
    // No window reads while closed to the tray.
    for _ in 1..32 {
        frames.tick();
    }
    let reopened = frames.view();
    assert_eq!(reopened.time, "8.00 s");
    assert_eq!(reopened.values.low, "125.00 FPS");
    assert_eq!(reopened.values.very_low, "125.00 FPS");
    frames.act(Action::Toggle);
    assert!(!frames.view().enabled);
    assert!(frames.view().time.is_empty());
    assert_eq!(gui.poll().await, before);
}

#[tokio::test]
async fn pause_and_quit_are_local_to_the_frame_reader() {
    let dir = tempfile::tempdir().unwrap();
    let running = Running::new(dir.path(), 2);
    let (mut gui, _) = gui_with_profiles(&running, dir.path());
    let before = gui.poll().await;
    gui.select_device("sim:1").unwrap();
    let hub = Hub::default();
    let mut frames = Monitor::new(&hub);
    focus_orbit(&mut frames);
    assert_eq!(frames.view().state, "Disabled");
    frames.act(Action::Toggle);
    focus_orbit(&mut frames);
    let mut peer = hub.subscribe(monitor::OWNER, frames.target().unwrap()).unwrap();
    frames.tick();
    for _ in 0..4 {
        frames.tick();
    }
    assert_eq!(frames.view().values.low, "125.00 FPS");
    frames.act(Action::Focus(None));
    frames.tick();
    assert_eq!(frames.view().state, "Paused");
    assert_eq!(frames.view().time, "1.25 s");
    assert_eq!(frames.view().gaps, 1);
    assert_eq!(peer.read().unwrap().reading.time.as_millis(), 1500);
    assert_eq!(frames.view().values.displayed, "125.00 FPS");
    focus_orbit(&mut frames);
    assert_eq!(frames.view().state, "Gathering");
    assert!(frames.view().time.is_empty());
    frames.tick();
    assert_eq!(frames.view().gaps, 1);
    assert_eq!(frames.view().values.low, "n/a · need 100 intervals");
    assert_eq!(peer.read().unwrap().reading.intervals, 125);
    frames.act(Action::Toggle);
    frames.act(Action::Toggle);
    assert_eq!(frames.view().state, "Waiting");
    assert!(frames.view().time.is_empty());
    focus_orbit(&mut frames);
    frames.tick();
    drop(frames);
    hub.advance();
    assert_eq!(peer.read().unwrap().reading.intervals, 125);
    assert_eq!(gui.poll().await.tooltip, before.tooltip);
    assert_eq!(gui.tuning().selected.as_deref(), Some("sim:1"));
}

#[test]
fn faults_clear_current_values_and_offer_retry_only_after_exhaustion() {
    let hub = Hub::default();
    let mut frames = Monitor::new(&hub);
    frames.act(Action::Toggle);
    focus_orbit(&mut frames);
    frames.tick();
    frames.act(Action::Interrupt);
    // A queued fault wins even when Pause arrives before the next source tick.
    frames.act(Action::Focus(None));
    frames.tick();
    assert_eq!(frames.view().state, "Interrupted");
    assert!(frames.view().time.is_empty());
    assert!(!frames.view().retry);
    frames.act(Action::Focus(Some(frames.view().windows[0].id)));
    for _ in 0..5 {
        frames.tick();
    }
    assert_eq!(frames.view().state, "Active");
    frames.act(Action::Exhaust);
    for _ in 0..144 {
        frames.tick();
    }
    assert_eq!(frames.view().state, "Interrupted");
    frames.tick();
    assert_eq!(frames.view().state, "Failed");
    assert!(frames.view().retry);
    frames.act(Action::Retry);
    assert_eq!(frames.view().state, "Gathering");
    frames.tick();
    assert_eq!(frames.view().state, "Active");
    frames.act(Action::Unavailable);
    for _ in 0..5 {
        frames.tick();
    }
    assert_eq!(frames.view().state, "Unavailable");
    assert!(frames.view().time.is_empty());
    assert!(!frames.view().retry);
    frames.act(Action::Toggle);
    frames.act(Action::Toggle);
    focus_orbit(&mut frames);
    frames.tick();
    assert_eq!(frames.view().state, "Active");
}

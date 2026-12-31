//! The development GUI on the fake platform and in-memory service.
#![allow(clippy::unwrap_used)]
mod common;
#[path = "../examples/frames/monitor.rs"]
mod monitor;

use common::*;
use monitor::{Action, Monitor, simulation::feeds::Hub};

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

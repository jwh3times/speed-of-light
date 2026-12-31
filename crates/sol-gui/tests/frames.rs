//! The development GUI on the fake platform and in-memory service.
#![allow(clippy::unwrap_used)]
mod common;
#[path = "../examples/frames/monitor.rs"]
mod monitor;

use common::*;
use monitor::{Action, Monitor, simulation::feeds::Hub};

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
    frames.act(Action::Play);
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
    frames.act(Action::Play);
    assert_eq!(frames.view().state, "Disabled");
    frames.act(Action::Toggle);
    frames.act(Action::Play);
    let mut peer = hub.subscribe(monitor::OWNER, frames.game).unwrap();
    frames.tick();
    frames.act(Action::Pause);
    frames.tick();
    assert_eq!(frames.view().state, "Paused");
    assert_eq!(frames.view().time, "0.25 s");
    assert_eq!(frames.view().values.displayed, "125.00 FPS");
    frames.act(Action::Play);
    assert_eq!(frames.view().state, "Gathering");
    assert!(frames.view().time.is_empty());
    frames.tick();
    frames.act(Action::Toggle);
    frames.act(Action::Toggle);
    assert_eq!(frames.view().state, "Waiting");
    assert!(frames.view().time.is_empty());
    frames.act(Action::Play);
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
    frames.act(Action::Play);
    frames.tick();
    frames.act(Action::Interrupt);
    // A queued fault wins even when Pause arrives before the next source tick.
    frames.act(Action::Pause);
    frames.tick();
    assert_eq!(frames.view().state, "Interrupted");
    assert!(frames.view().time.is_empty());
    assert!(!frames.view().retry);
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
    frames.act(Action::Play);
    frames.tick();
    assert_eq!(frames.view().state, "Active");
}

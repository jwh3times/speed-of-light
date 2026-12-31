//! Exercise the development example without adding it to the service library.
#[path = "../examples/frame_sim/client.rs"]
mod client;
#[path = "../examples/frame_sim/simulation.rs"]
mod simulation;

use simulation::{Change::*, Event, Simulation, State};
use sol_ipc::Response;
use std::{rc::Rc, time::Duration};

#[test]
fn monitoring_is_opt_in_and_cancellation_releases_the_source() {
    let mut service = Simulation::new().unwrap();
    assert_eq!(service.read().state, State::Disabled);
    assert_eq!(service.read().target, None);
    let handle = Rc::new(());
    let lease = Rc::downgrade(&handle);
    let source = std::iter::from_fn(move || {
        let _keep_alive = &handle;
        None::<Event>
    });
    service.start("Rally #1", 1, source);
    assert_eq!(service.read().state, State::Gathering);
    assert_eq!(service.read().target, Some("Rally #1"));
    assert!(lease.upgrade().is_some());
    assert!(matches!(service.status(), Response::Status { devices, .. } if devices.is_empty()));
    service.stop();
    assert_eq!(service.read().state, State::Disabled);
    assert_eq!(service.read().target, None);
    assert!(lease.upgrade().is_none());
}

#[test]
fn quarter_second_reports_keep_fractional_display_timestamps() {
    let mut service = Simulation::new().unwrap();
    // Three intervals at 60,000 / 1,001 FPS, rounded once at each display.
    let source = [0, 16_683_333, 33_366_667, 50_050_000, 250_000_001]
        .map(|ns| (Duration::from_nanos(ns), Displayed(1)));
    service.start("Rally #1", 1, source.into_iter());
    service.advance();
    let r = service.read();
    assert_eq!(r.time, Duration::from_millis(250));
    assert_eq!(r.state, State::Active);
    assert_eq!(r.intervals, 3);
    assert!((r.mean_ms.unwrap() - 16.68333333333333).abs() < 1e-10);
    assert!((r.fps.unwrap() - 59.94005994005994).abs() < 1e-10);
    service.advance();
    let r = service.read();
    assert_eq!(r.time, Duration::from_millis(500));
    assert_eq!(r.intervals, 4);
    assert!((r.mean_ms.unwrap() - 62.50000025).abs() < 1e-10);
}

fn script(changes: impl IntoIterator<Item = (u64, simulation::Change)>) -> impl Iterator<Item = Event> {
    changes.into_iter().map(|(ms, event)| (Duration::from_millis(ms), event))
}

#[test]
fn only_displayed_changes_of_the_primary_chain_count() {
    let mut service = Simulation::new().unwrap();
    service.start(
        "Rally #1",
        1,
        script([
            (0, Displayed(1)),
            (4, Undisplayed),
            (8, Generated(1)),
            (10, Displayed(2)),
            (12, Generated(2)),
            (16, Displayed(1)),
            (250, Primary(1)),
            (251, Primary(2)),
            (252, Displayed(1)),
            (300, Displayed(2)),
            (510, Generated(2)),
        ]),
    );
    service.advance();
    let r = service.read();
    assert_eq!(r.intervals, 2);
    assert_eq!(r.mean_ms, Some(8.0));
    assert_eq!(r.fps, Some(125.0));
    service.advance();
    assert_eq!(service.read().fps, None);
    service.advance();
    assert_eq!(service.read().mean_ms, Some(210.0));
}

#[test]
fn only_current_health_evidence_can_report_zero_and_a_stall_counts_in_full() {
    let mut service = Simulation::new().unwrap();
    service.start(
        "Rally #1",
        1,
        script([
            (0, Displayed(1)),
            (250, Displayed(1)),
            (1000, Healthy(1)),
            (1250, Healthy(2)),
            (1500, Healthy(1)),
            (1600, Healthy(1)),
            (2000, Displayed(1)),
            (2001, Primary(2)),
            (2250, Healthy(2)),
        ]),
    );
    for _ in 0..4 {
        service.advance();
    }
    assert_eq!(service.read().fps, Some(4.0));
    service.advance();
    assert_eq!(service.read().fps, None);
    service.advance();
    assert_eq!(service.read().fps, Some(0.0));
    assert_eq!(service.read().mean_ms, None);
    service.advance();
    assert_eq!(service.read().fps, None);
    service.advance();
    assert_eq!(service.read().mean_ms, Some(1750.0));
    service.advance();
    assert_eq!(service.read().fps, None);
}

#[test]
fn a_minute_at_one_thousand_fps_keeps_exactly_one_second_of_intervals() {
    let mut service = Simulation::new().unwrap();
    service.start("Rally #1", 1, script((0..=60_000).map(|ms| (ms, Displayed(1)))));
    for i in 1..=240 {
        service.advance();
        let r = service.read();
        assert_eq!(r.time, Duration::from_millis(i * 250));
        assert_eq!(r.intervals, (i * 250).min(1000) as usize);
        assert_eq!(r.mean_ms, Some(1.0));
        assert_eq!(r.fps, Some(1000.0));
    }
    service.advance();
    assert_eq!(service.read().intervals, 750);
}

#[test]
fn a_burst_over_the_budget_interrupts_instead_of_publishing_partial_numbers() {
    let mut service = Simulation::new().unwrap();
    for n in [1024, 1025] {
        service.start("Rally #1", 1, (0..n).map(|us| (Duration::from_micros(us), Displayed(1))));
        service.advance();
        let r = service.read();
        if n == 1024 {
            assert_eq!(r.intervals, 1023);
        } else {
            assert_eq!(r.state, State::Interrupted("source capacity exceeded"));
            assert_eq!(r.fps, None);
            assert_eq!(r.mean_ms, None);
            service.advance();
            assert_eq!(service.read().state, r.state);
        }
    }
}

#[test]
fn broken_evidence_clears_readings_and_requires_a_fresh_start() {
    for bad in [(300, Lost), (250, Displayed(1)), (200, Displayed(1)), (260, Displayed(1))] {
        let mut service = Simulation::new().unwrap();
        service.start(
            "Rally #1",
            1,
            script([(0, Displayed(1)), (250, Displayed(1)), (260, Displayed(1)), bad, (350, Displayed(1))]),
        );
        service.advance();
        assert_eq!(service.read().fps, Some(4.0));
        service.advance();
        let r = service.read();
        assert!(matches!(r.state, State::Interrupted(_)));
        assert_eq!(r.intervals, 0);
        assert_eq!(r.fps, None);
        service.start("Rally #2", 1, script([(10, Displayed(1))]));
        service.advance();
        assert_eq!(service.read().state, State::Gathering);
    }
}

#[test]
fn demo_labels_simulated_readings_and_keeps_ordinary_status_private() {
    let mut service = Simulation::new().unwrap();
    let before = format!("{:?}", service.status());
    let mut output = Vec::new();
    client::demo(&mut service, &mut output).unwrap();
    let text = String::from_utf8(output).unwrap();
    let rows: Vec<_> = text.lines().collect();
    assert_eq!(rows.first(), Some(&"[simulated] Disabled"));
    assert_eq!(rows.last(), rows.first());
    assert!(text.contains("[simulated] Rally #1 250 ms Active | 125.00 FPS | 8.00 ms"));
    assert!(text.contains("Gathering | n/a FPS | n/a ms"));
    assert!(text.contains("Active | 0.00 FPS | n/a ms"));
    assert!(text.contains("Interrupted (source lost evidence) | n/a FPS | n/a ms"));
    assert_eq!(service.read().state, State::Disabled);
    service.start("Rally #1", 1, script([(0, Displayed(1)), (10, Displayed(1))]));
    service.advance();
    assert_eq!(format!("{:?}", service.status()), before);
}

#[test]
fn a_long_stall_never_displays_as_healthy_zero() {
    let mut service = Simulation::new().unwrap();
    service.start(
        "Rally #1",
        1,
        script([(0, Displayed(1)), (100_000, Displayed(1)), (350_000, Displayed(1)), (351_000, Healthy(1))]),
    );
    for _ in 0..400 {
        service.advance();
    }
    let mut output = Vec::new();
    client::report(&mut output, service.read()).unwrap();
    assert!(String::from_utf8(output).unwrap().contains("| 0.01 FPS | 100000.00 ms"));
    for _ in 0..1000 {
        service.advance();
    }
    let mut output = Vec::new();
    client::report(&mut output, service.read()).unwrap();
    assert!(String::from_utf8(output).unwrap().contains("<0.01 FPS | 250000.00 ms"));
    for _ in 0..4 {
        service.advance();
    }
    let mut output = Vec::new();
    client::report(&mut output, service.read()).unwrap();
    assert!(String::from_utf8(output).unwrap().contains("0.00 FPS | n/a ms"));
}

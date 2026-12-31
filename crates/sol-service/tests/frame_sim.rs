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

use simulation::feeds::{Error, Hub, Identity};
const ME: Identity = Identity { user: 1, session: 2 };

#[test]
fn access_is_bound_to_resolved_user_session_and_instance() {
    let hub = Hub::default();
    let target = hub.launch(42, Some(ME), std::iter::empty);
    for caller in [None, Some(Identity { user: 2, ..ME }), Some(Identity { session: 3, ..ME })] {
        assert_eq!(hub.subscribe(caller, target).err(), Some(Error::Unavailable));
    }
    for bad in [hub.launch(0, Some(ME), std::iter::empty), hub.launch(7, None, std::iter::empty)] {
        assert_eq!(hub.subscribe(Some(ME), bad).err(), Some(Error::Unavailable));
    }
    let unresolved = hub.launch(8, None, std::iter::empty);
    assert_eq!(hub.subscribe(None, unresolved).err(), Some(Error::Unavailable));
    let mut old = hub.subscribe(Some(ME), target).unwrap();
    let replacement = hub.launch(42, Some(ME), std::iter::empty);
    assert_eq!(old.read().err(), Some(Error::Unavailable));
    assert_eq!(hub.subscribe(Some(ME), target).err(), Some(Error::Unavailable));
    assert!(hub.subscribe(Some(ME), replacement).is_ok());
}

#[test]
fn four_sources_are_shared_and_released_on_final_disconnect_or_shutdown() {
    let hub = Hub::default();
    let leases = Rc::new(());
    let targets = [1, 2, 3, 4, 5].map(|pid| {
        let weak = Rc::downgrade(&leases);
        hub.launch(pid, Some(ME), move || {
            let lease = weak.upgrade().unwrap();
            std::iter::from_fn(move || {
                let _keep = &lease;
                None::<Event>
            })
        })
    });
    let mut clients: Vec<_> = targets[..4].iter().map(|&t| hub.subscribe(Some(ME), t).unwrap()).collect();
    let shared = hub.subscribe(Some(ME), targets[0]).unwrap();
    assert_eq!(Rc::strong_count(&leases), 5);
    assert_eq!(hub.subscribe(Some(ME), targets[4]).err(), Some(Error::Capacity));
    assert_eq!(hub.subscribe(None, targets[4]).err(), Some(Error::Unavailable));
    shared.cancel();
    assert_eq!(Rc::strong_count(&leases), 5);
    for c in &mut clients {
        c.read().unwrap();
    }
    drop(clients.remove(0));
    assert_eq!(Rc::strong_count(&leases), 4);
    let mut fifth = hub.subscribe(Some(ME), targets[4]).unwrap();
    assert_eq!(Rc::strong_count(&leases), 5);
    hub.shutdown();
    assert_eq!(Rc::strong_count(&leases), 1);
    assert_eq!(fifth.read().err(), Some(Error::Unavailable));
    assert!(hub.subscribe(Some(ME), targets[0]).is_err());
}

#[test]
fn independent_reads_skip_background_and_never_bridge_a_pause_or_switch() {
    let hub = Hub::default();
    let target = hub.launch(12, Some(ME), || {
        script([
            (0, Displayed(1)),
            (10, Generated(1)),
            (11, Undisplayed),
            (12, Displayed(2)),
            (300, Displayed(1)),
            (480, Displayed(1)),
            (510, Displayed(1)),
            (530, Displayed(1)),
            (550, Primary(2)),
            (560, Displayed(2)),
            (590, Displayed(2)),
        ])
    });
    let mut locked = hub.subscribe(Some(ME), target).unwrap();
    let mut auto = hub.subscribe(Some(ME), target).unwrap();
    hub.advance();
    assert_eq!(locked.read().unwrap().intervals, vec![(0, 10_000_000)]);
    assert!(locked.read().unwrap().intervals.is_empty());
    auto.pause(true).unwrap();
    hub.advance();
    assert!(auto.read().unwrap().intervals.is_empty());
    assert_eq!(locked.read().unwrap().intervals.len(), 2);
    auto.pause(false).unwrap();
    let mut late = hub.subscribe(Some(ME), target).unwrap();
    hub.advance();
    let fresh = vec![(510_000_000, 530_000_000), (560_000_000, 590_000_000)];
    assert_eq!(auto.read().unwrap().intervals, fresh);
    assert_eq!(late.read().unwrap().intervals, fresh);
    assert_eq!(locked.read().unwrap().intervals.len(), 3);
}

#[test]
fn four_fast_streams_keep_exact_independent_pages_and_loss_counts() {
    let hub = Hub::default();
    let targets = [1, 2, 3, 4].map(|pid| {
        hub.launch(pid, Some(ME), move || {
            (0..).map(move |n: u64| (Duration::from_nanos(n * 1_000_000 + u64::from(pid)), Displayed(1)))
        })
    });
    let mut fast = targets.map(|t| hub.subscribe(Some(ME), t).unwrap());
    let mut slow = hub.subscribe(Some(ME), targets[2]).unwrap();
    for tick in 0..40 {
        hub.advance();
        for (i, reader) in fast.iter_mut().enumerate() {
            let b = reader.read().unwrap();
            assert_eq!(b.missed, 0);
            assert!(!b.interrupted);
            let expected: Vec<_> = ((tick * 250u128).max(1)..(tick + 1) * 250)
                .map(|n| {
                    let end = n * 1_000_000 + i as u128 + 1;
                    (end - 1_000_000, end)
                })
                .collect();
            assert_eq!(b.intervals, expected);
        }
    }
    for page in 0..16 {
        let b = slow.read().unwrap();
        assert_eq!(b.missed, if page == 0 { 9999 - 4096 } else { 0 });
        assert!(!b.interrupted);
        assert_eq!(b.intervals.len(), 256);
        assert_eq!(b.intervals[0].0, (9999 - 4096 + page * 256) * 1_000_000 + 3);
    }
    assert!(slow.read().unwrap().intervals.is_empty());
}

#[test]
fn interruption_discards_partial_tick_and_does_not_reconnect_old_clients() {
    let hub = Hub::default();
    let target = hub.launch(10, Some(ME), || {
        script([(0, Displayed(1)), (50, Displayed(1)), (300, Displayed(1)), (320, Lost)])
    });
    let mut old = hub.subscribe(Some(ME), target).unwrap();
    hub.advance();
    hub.advance();
    let batch = old.read().unwrap();
    assert!(batch.interrupted);
    assert_eq!(batch.missed, 0);
    assert_eq!(batch.intervals, vec![(0, 50_000_000)]);
    let mut new = hub.subscribe(Some(ME), target).unwrap();
    hub.advance();
    assert_eq!(new.read().unwrap().intervals.len(), 1);
    assert!(old.read().unwrap().intervals.is_empty());
    assert!(old.read().unwrap().interrupted);
    assert_eq!(old.pause(false), Err(Error::Unavailable));
}

#[tokio::test]
async fn framed_client_pages_are_complete_and_bounded_including_newline() {
    let hub = Hub::default();
    let target = hub.launch(1, Some(ME), || (0..=257).map(|n| (Duration::from_nanos(n), Displayed(1))));
    let mut reader = hub.subscribe(Some(ME), target).unwrap();
    hub.advance();
    let line = reader.read_line().await.unwrap();
    assert!(line.len() <= 1024 * 1024);
    assert!(line.ends_with(b"[255,256]]}\n"));
    assert_eq!(line.iter().filter(|&&b| b == b'\n').count(), 1);
    let next = reader.read_line().await.unwrap();
    assert!(next.ends_with(b"[[256,257]]}\n"));
}

#[test]
fn pausing_keeps_the_overrun_count_but_skips_background_intervals() {
    let hub = Hub::default();
    let target = hub.launch(7, Some(ME), || (0..).map(|n| (Duration::from_millis(n), Displayed(1))));
    let mut reader = hub.subscribe(Some(ME), target).unwrap();
    for _ in 0..17 {
        hub.advance();
    }
    reader.pause(true).unwrap();
    hub.advance();
    reader.pause(false).unwrap();
    hub.advance();
    let batch = reader.read().unwrap();
    assert_eq!(batch.missed, 154);
    assert_eq!(batch.intervals.len(), 249);
    assert_eq!(batch.intervals[0], (4_501_000_000, 4_502_000_000));
}

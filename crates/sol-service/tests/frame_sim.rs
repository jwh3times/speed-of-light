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

fn report(service: &Simulation) -> String {
    let mut out = Vec::new();
    assert!(client::report(&mut out, service.read()).is_ok());
    String::from_utf8_lossy(&out).into_owned()
}

#[test]
fn each_low_warms_independently_without_hiding_displayed_fps() {
    for (count, one, tenth) in [
        (99, "n/a (need 100 intervals)", "n/a (need 1000 intervals)"),
        (100, "1000.00 FPS", "n/a (need 1000 intervals)"),
        (999, "1000.00 FPS", "n/a (need 1000 intervals)"),
        (1000, "1000.00 FPS", "1000.00 FPS"),
    ] {
        let mut service = Simulation::new().unwrap();
        service.start("Rally", 1, script((0..=count).map(|ms| (ms, Displayed(1)))));
        for _ in 0..4 {
            service.advance();
        }
        let line = report(&service);
        assert!(line.contains("1000.00 FPS | 1.00 ms"), "{line}");
        assert!(line.contains(&format!("| 1% low {one} | 0.1% low {tenth}")), "{line}");
    }
}

#[test]
fn walkthrough_counts_exact_tails_even_at_a_tie() {
    let mut service = Simulation::new().unwrap();
    let mut out = Vec::new();
    client::demo(&mut service, &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    // 1,498 x 10 ms, then 20 and 80 ms. The slowest 15 total 230 ms.
    assert!(text.contains("| 1% low 65.22 FPS | 0.1% low 20.00 FPS"));
}

#[test]
fn application_rate_uses_only_identified_renders_on_the_selected_chain() {
    let mut service = Simulation::new().unwrap();
    service.start(
        "Rally",
        1,
        script([
            (0, Displayed(1)),
            (1, Undisplayed),
            (5, Displayed(2)),
            (10, Generated(1)),
            (20, Displayed(1)),
            (30, Generated(1)),
            (40, Displayed(1)),
            (251, Primary(2)),
            (260, Generated(2)),
            (270, Displayed(2)),
        ]),
    );
    service.advance();
    assert_eq!(service.read().fps, Some(100.0));
    assert!(report(&service).contains("| application 50.00 FPS"));
    service.advance();
    assert_eq!(service.read().fps, Some(100.0));
    assert!(report(&service).contains("| application n/a (need two rendered frames)"));
}

#[test]
fn unknown_display_keeps_the_lows_and_repeats_add_no_interval() {
    let mut service = Simulation::new().unwrap();
    let mut out = Vec::new();
    client::demo(&mut service, &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    // 15,250 to 15,260 ms is one change. A repeat at 15,255 adds nothing.
    assert!(text.contains("15500 ms Active | 89.47 FPS | 11.18 ms (68 intervals)"));
    // 1,501 intervals now use 16 for the 1% tail, totalling 240 ms.
    assert!(text.contains("1% low 66.67 FPS | 0.1% low 20.00 FPS | application n/a (unknown frame type)"));
}

#[test]
fn a_full_minute_at_one_thousand_fps_expires_a_stall_by_its_end() {
    let mut service = Simulation::new().unwrap();
    let times = std::iter::once(0).chain(1250..=61250);
    service.start("Rally", 1, script(times.map(|ms| (ms, Displayed(1)))));
    for _ in 0..244 {
        service.advance();
    }
    // At 61 seconds the 1,250 ms stall still counts in full alongside 59 fast intervals.
    let line = report(&service);
    assert!(line.contains("0.1% low 45.84 FPS"), "{line}");
    assert!(line.contains("59751 intervals in last 60 s"));
    service.advance();
    let line = report(&service);
    assert!(line.contains("60000 intervals in last 60 s"));
    assert!(line.contains("1% low 1000.00 FPS | 0.1% low 1000.00 FPS"));
}

#[test]
fn sparse_minute_keeps_valid_lows_and_explains_missing_live_values() {
    let mut service = Simulation::new().unwrap();
    service.start("Rally", 1, script((0..=999).map(|i| (i * 50, Displayed(1))).chain([(60250, Healthy(1))])));
    for _ in 0..240 {
        service.advance();
    }
    let line = report(&service);
    assert!(line.contains("1% low 20.00 FPS | 0.1% low n/a (need 1000 intervals)"));
    assert!(line.contains("displayed FPS unavailable (no complete interval or health evidence)"));
    assert!(line.contains("frame time unavailable (no complete interval)"));
    assert!(line.contains("application n/a (no recent render interval)"));
    service.advance();
    let line = report(&service);
    assert!(line.contains("0.00 FPS | n/a ms"));
    assert!(!line.contains("displayed FPS unavailable"));
    assert!(line.contains("frame time unavailable (no complete interval)"));
}

#[test]
fn application_recovers_when_uncertainty_expires_then_drops_stale_renders() {
    let mut service = Simulation::new().unwrap();
    let mut out = Vec::new();
    client::demo(&mut service, &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    // Unknown at 15,750 ms, two classified renders at 16,000 and 16,250.
    for (time, expected) in [
        (16500, "application n/a (unknown frame type)"),
        (16750, "application 4.00 FPS"),
        (17250, "application n/a (no recent render interval)"),
    ] {
        assert!(
            text.lines().any(|line| line.contains(&format!("Rally #2 {time} ms")) && line.contains(expected))
        );
    }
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
fn pending_reconnect_cannot_outlive_interest_instance_or_session() {
    for action in ["cancel", "drop", "exit", "reuse", "session", "shutdown"] {
        let hub = Hub::default();
        let opened = Rc::new(std::cell::Cell::new(0));
        let observed = opened.clone();
        let target = hub.supervise(8, Some(ME), move || {
            observed.set(observed.get() + 1);
            Ok(script([(10, CollectorExit)]))
        });
        let mut client = hub.subscribe(Some(ME), target).unwrap();
        hub.advance();
        assert_eq!(client.read().unwrap().reading.state, State::Interrupted("collector exited"));
        match action {
            "cancel" => client.cancel(),
            "drop" => drop(client),
            _ => {
                match action {
                    "exit" => hub.exit(target),
                    "reuse" => {
                        hub.launch(8, Some(ME), std::iter::empty);
                    }
                    "session" => hub.identify(target, Some(Identity { session: 9, ..ME })),
                    _ => hub.shutdown(),
                }
                assert_eq!(client.read().err(), Some(Error::Unavailable));
            }
        }
        for _ in 0..8 {
            hub.advance();
        }
        assert_eq!(opened.get(), 1, "{action}");
    }
}

#[test]
fn silent_source_stops_before_a_late_frame_but_covered_stalls_survive() {
    let hub = Hub::default();
    let silent = hub.launch(1, Some(ME), || script([(0, Displayed(1)), (1100, Displayed(1))]));
    let healthy = hub.launch(2, Some(ME), || {
        script([(0, Displayed(1)), (500, Undisplayed), (1000, Healthy(1)), (1100, Displayed(1))])
    });
    let mut a = hub.subscribe(Some(ME), silent).unwrap();
    let mut b = hub.subscribe(Some(ME), healthy).unwrap();
    for _ in 0..3 {
        hub.advance();
    }
    assert_eq!(a.read().unwrap().reading.state, State::Gathering);
    hub.advance();
    let gap = a.read().unwrap();
    assert_eq!(gap.reading.state, State::Interrupted("collector silent"));
    assert_eq!(gap.reading.fps, None);
    assert_eq!(b.read().unwrap().reading.fps, Some(0.0));
    hub.advance();
    assert!(a.read().unwrap().intervals.is_empty());
    let stall = b.read().unwrap();
    assert_eq!(stall.reading.mean_ms, Some(1100.0));
    assert_eq!(stall.intervals, vec![(0, 1_100_000_000)]);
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
async fn resumed_readers_rebuild_rates_and_loss_explains_each_missing_value() {
    let hub = Hub::default();
    let target = hub.launch(1, Some(ME), || {
        script((0..=250).map(|ms| (ms, Displayed(1))).chain([
            (400, Unknown(1)),
            (500, Displayed(1)),
            (510, Displayed(1)),
            (530, Displayed(1)),
            (751, Lost),
        ]))
    });
    let mut locked = hub.subscribe(Some(ME), target).unwrap();
    let mut reader = hub.subscribe(Some(ME), target).unwrap();
    hub.advance();
    reader.pause(true).unwrap();
    hub.advance();
    reader.pause(false).unwrap();
    hub.advance();
    let line = String::from_utf8(reader.read_line().await.unwrap()).unwrap();
    assert!(line.contains(r#""minute_intervals":1,"#));
    assert!(line.contains(r#""one_percent":{"fps":null,"reason":"need 100 intervals"}"#));
    assert!(line.contains(r#""application":{"fps":50.0,"reason":null}"#));
    let line = String::from_utf8(locked.read_line().await.unwrap()).unwrap();
    assert!(line.contains(r#""minute_intervals":254,"#));
    assert!(line.contains("unknown frame type"));
    hub.advance();
    let line = String::from_utf8(locked.read_line().await.unwrap()).unwrap();
    assert!(line.contains(r#""minute_intervals":0,"#));
    for field in ["one_percent", "point_one_percent", "application"] {
        assert!(line.contains(&format!(r#""{field}":{{"fps":null,"reason":"no continuous capture"}}"#)));
    }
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

#[test]
fn broken_ticks_report_a_reason_before_delivering_any_affected_interval() {
    for (fault, reason) in [
        (Lost, "source lost evidence"),
        (CollectorExit, "collector exited"),
        (Displayed(1), "duplicate display timestamp"),
    ] {
        let hub = Hub::default();
        let target = hub.launch(4, Some(ME), move || {
            script([(0, Displayed(1)), (10, Displayed(1)), (300, Displayed(1)), (300, fault)])
        });
        let mut client = hub.subscribe(Some(ME), target).unwrap();
        hub.advance();
        assert_eq!(client.read().unwrap().reading.fps, Some(100.0));
        hub.advance();
        let b = client.read().unwrap();
        assert_eq!(b.reading.state, State::Interrupted(reason));
        assert!(b.intervals.is_empty());
        assert_eq!((b.reading.fps, b.reading.mean_ms, b.reading.intervals), (None, None, 0));
    }
}

#[test]
fn reconnect_waits_a_second_then_starts_with_a_new_baseline() {
    let hub = Hub::default();
    let first = std::cell::Cell::new(true);
    let target = hub.supervise(1, Some(ME), move || {
        Ok(if first.replace(false) {
            script(vec![(0, Displayed(1)), (10, Displayed(1)), (300, Lost)])
        } else {
            script(vec![(5, Displayed(1)), (305, Displayed(1))])
        })
    });
    let mut c = hub.subscribe(Some(ME), target).unwrap();
    let mut slow = hub.subscribe(Some(ME), target).unwrap();
    hub.advance();
    assert_eq!(c.read().unwrap().reading.fps, Some(100.0));
    hub.advance();
    for _ in 0..4 {
        let b = c.read().unwrap();
        assert_eq!(b.retry_at, Some(Duration::from_millis(1500)));
        assert_eq!(b.reading.state, State::Interrupted("source lost evidence"));
        hub.advance();
    }
    assert_eq!(c.read().unwrap().reading.state, State::Gathering);
    hub.advance();
    assert_eq!(c.read().unwrap().reading.fps, None);
    hub.advance();
    let fresh = c.read().unwrap();
    assert_eq!(fresh.reading.mean_ms, Some(300.0));
    assert_eq!(fresh.intervals, vec![(1_505_000_000, 1_805_000_000)]);
    let gap = slow.read().unwrap();
    assert_eq!(gap.reading.state, State::Interrupted("source lost evidence"));
    assert!(gap.intervals.is_empty());
    assert_eq!(slow.read().unwrap().intervals, fresh.intervals);
}

use simulation::feeds::Fault;

#[test]
fn retries_wait_one_five_and_thirty_seconds_then_require_manual_retry() {
    let hub = Hub::default();
    let attempts = std::cell::Cell::new(0);
    let target = hub.supervise(4, Some(ME), move || {
        attempts.set(attempts.get() + 1);
        if attempts.get() <= 4 {
            Err(Fault::Transient("collector busy"))
        } else {
            Ok(script([(0, Displayed(1)), (20, Displayed(1))]))
        }
    });
    let mut client = hub.subscribe(Some(ME), target).unwrap();
    for (ticks, deadline) in [(4, 1), (20, 6), (120, 36)] {
        for _ in 0..ticks {
            let b = client.read().unwrap();
            assert_eq!(b.reading.state, State::Interrupted("collector busy"));
            assert_eq!(b.retry_at, Some(Duration::from_secs(deadline)));
            assert!(client.retry().is_err());
            hub.advance();
        }
    }
    for _ in 0..8 {
        let b = client.read().unwrap();
        assert_eq!(b.reading.state, State::Failed("collector busy"));
        assert!(b.retry_at.is_none());
        hub.advance();
    }
    client.retry().unwrap();
    hub.advance();
    assert_eq!(client.read().unwrap().reading.fps, Some(50.0));
    assert!(client.retry().is_err());
}

#[test]
fn restart_reconnects_only_interested_readers_and_permanent_faults_offer_a_remedy() {
    let hub = Hub::default();
    let first = std::cell::Cell::new(true);
    let target = hub.supervise(2, Some(ME), move || {
        if first.replace(false) {
            Ok(script([(0, Displayed(1)), (10, Displayed(1))]))
        } else {
            Err(Fault::Permanent("restore collector access"))
        }
    });
    let mut client = hub.subscribe(Some(ME), target).unwrap();
    hub.advance();
    hub.restart();
    let b = client.read().unwrap();
    assert_eq!(b.reading.state, State::Interrupted("service restarted"));
    assert!(b.intervals.is_empty());
    for _ in 0..4 {
        hub.advance();
    }
    for _ in 0..24 {
        let b = client.read().unwrap();
        assert_eq!(b.reading.state, State::Unavailable("restore collector access"));
        assert_eq!((b.reading.fps, b.retry_at), (None, None));
        assert!(client.retry().is_err());
        hub.advance();
    }
}

#[test]
fn joining_a_retry_and_resuming_after_recovery_never_exposes_background_stats() {
    let hub = Hub::default();
    let first = std::cell::Cell::new(true);
    let target = hub.supervise(3, Some(ME), move || {
        if first.replace(false) {
            Err(Fault::Transient("busy"))
        } else {
            Ok(script([(0, Displayed(1)), (10, Displayed(1)), (300, Displayed(1)), (400, Displayed(1))]))
        }
    });
    let original = hub.subscribe(Some(ME), target).unwrap();
    let mut other = hub.subscribe(Some(ME), target).unwrap();
    assert_eq!(other.read().unwrap().retry_at, Some(Duration::from_secs(1)));
    original.cancel();
    for _ in 0..4 {
        hub.advance();
    }
    other.pause(true).unwrap();
    hub.advance();
    assert_eq!(other.read().unwrap().reading.state, State::Paused);
    other.pause(false).unwrap();
    assert_eq!(other.read().unwrap().reading.fps, None);
    let late = hub.subscribe(Some(ME), target).unwrap();
    hub.advance();
    for mut c in [other, late] {
        let b = c.read().unwrap();
        assert_eq!(b.reading.mean_ms, Some(100.0));
        assert_eq!(b.reading.intervals, 1);
    }
}

#[test]
fn walkthrough_shows_deadlines_manual_action_and_recovered_numbers() {
    let mut out = Vec::new();
    client::recovery_demo(&mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("Interrupted (collector exited)"));
    assert!(text.contains("retry at 1250 ms"));
    assert!(text.contains("Failed (collector busy)"));
    assert!(text.contains("Retry manually"));
    assert!(text.contains("Active | 50.00 FPS | 20.00 ms"));
    assert!(text.contains("Unavailable (restore collector access)"));
}

#[test]
fn a_reader_overrun_is_reported_separately_on_the_interruption() {
    let hub = Hub::default();
    let target =
        hub.supervise(6, Some(ME), || Ok((0..=4250).map(|n| (Duration::from_millis(n), Displayed(1)))));
    let mut reader = hub.subscribe(Some(ME), target).unwrap();
    for _ in 0..17 {
        hub.advance();
    }
    hub.restart();
    let gap = reader.read().unwrap();
    assert_eq!(gap.missed, 154);
    assert!(gap.interrupted && gap.intervals.is_empty());
    assert_eq!(reader.read().unwrap().missed, 0);
}

#[test]
fn slow_reader_keeps_original_gap_across_another_clients_manual_retry() {
    let hub = Hub::default();
    let attempts = std::cell::Cell::new(0);
    let target = hub.supervise(7, Some(ME), move || {
        attempts.set(attempts.get() + 1);
        match attempts.get() {
            1 => Ok(script(vec![(0, Lost)])),
            2..=4 => Err(Fault::Transient("busy")),
            _ => Ok(script(vec![(0, Displayed(1)), (20, Displayed(1))])),
        }
    });
    let mut slow = hub.subscribe(Some(ME), target).unwrap();
    let mut fast = hub.subscribe(Some(ME), target).unwrap();
    hub.advance();
    assert_eq!(fast.read().unwrap().reading.state, State::Interrupted("source lost evidence"));
    for _ in 0..144 {
        hub.advance();
        fast.read().unwrap();
    }
    fast.retry().unwrap();
    hub.advance();
    let gap = slow.read().unwrap();
    assert_eq!(gap.reading.state, State::Interrupted("source lost evidence"));
    assert_eq!(gap.reading.time, Duration::from_millis(250));
    assert!(gap.intervals.is_empty());
    assert_eq!(slow.read().unwrap().reading.fps, Some(50.0));
}

#[test]
fn join_and_resume_at_reconnect_include_the_first_fresh_display() {
    let hub = Hub::default();
    let target = hub.supervise(12, Some(ME), || {
        Ok(script([
            (0, Displayed(1)),
            (20, Displayed(1)),
            (500, Displayed(1)),
            (600, Displayed(1)),
            (620, Displayed(1)),
        ]))
    });
    let mut resumed = hub.subscribe(Some(ME), target).unwrap();
    resumed.pause(true).unwrap();
    hub.advance();
    hub.restart();
    assert!(resumed.read().unwrap().interrupted);
    for _ in 0..4 {
        hub.advance();
    }
    resumed.pause(false).unwrap();
    let mut joined = hub.subscribe(Some(ME), target).unwrap();
    hub.advance();
    for client in [&mut joined, &mut resumed] {
        let b = client.read().unwrap();
        assert_eq!(b.intervals, vec![(1_250_000_000, 1_270_000_000)]);
        assert_eq!(b.reading.fps, Some(50.0));
    }
    // A later join must exclude the display already consumed at the 500 ms tick.
    hub.advance();
    let mut late = hub.subscribe(Some(ME), target).unwrap();
    hub.advance();
    let b = late.read().unwrap();
    assert_eq!(b.reading.intervals, 1);
    assert_eq!(b.reading.mean_ms, Some(20.0));
    assert_eq!(b.intervals, vec![(1_850_000_000, 1_870_000_000)]);
}

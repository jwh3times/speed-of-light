//! End-to-end development simulator only. No OS pipe, installed service or real adapter.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
#[path = "../examples/frames/monitor.rs"]
mod monitor;

use common::{Running, gui_with_profiles};
use monitor::simulation::feeds::{BATCH_LIMIT, Client, Error, Identity, QUEUE_LIMIT, Target};
use monitor::{
    Action, Monitor, OWNER,
    simulation::{Change, feeds::Hub},
};
use sol_core::{backend::GpuDevice, profile::Profile, units::MhzOffset};
use sol_gui::{DeviceView, POLL_INTERVAL};
use sol_ipc::{Request, Response};
use std::time::Instant;
use std::{cell::Cell, rc::Rc};
use std::{sync::mpsc, time::Duration};

#[tokio::test]
async fn cooling_and_tuning_finish_while_the_collector_is_still_blocked() {
    let (entered, waiting) = mpsc::sync_channel(1);
    let (release, resume) = mpsc::sync_channel(1);
    let worker = std::thread::spawn(move || {
        let hub = Hub::default();
        let mut gui = Monitor::new(&hub);
        let resume = std::rc::Rc::new(resume);
        let stalled = hub.launch(900, OWNER, move || {
            let resume = resume.clone();
            let entered = entered.clone();
            std::iter::once_with(move || {
                entered.send(()).unwrap();
                resume.recv_timeout(Duration::from_secs(15)).expect("control waited on the collector");
                (Duration::ZERO, Change::CollectorExit)
            })
        });
        let mut peer = hub.subscribe(OWNER, stalled).unwrap();
        gui.act(Action::Toggle);
        gui.act(Action::Lock(gui.view().windows[0].id));
        gui.tick();
        assert!(peer.read().unwrap().interrupted);
        assert_eq!(gui.view().values.displayed, "125.00 FPS");
    });
    waiting.recv_timeout(Duration::from_secs(10)).unwrap();
    let trace = control_run(false, None).await;
    assert_eq!(trace.len(), 12);
    release.send(()).unwrap();
    worker.join().unwrap();
}

fn tune(run: &Running, offset: i32) {
    let mut profile = Profile::from_toml(
        r#"
schema = 1
name = "Simulation"
[fan]
mode = "curve"
points = [[40, 30], [60, 50], [75, 100]]
"#,
    )
    .unwrap();
    profile.clocks.core_offset_mhz = Some(offset);
    let result =
        run.service.lock().unwrap().handle(Request::ApplyProfile { profile, allow_unverified: false });
    assert!(matches!(result, Response::Applied{ref reports} if reports[0].all_applied()), "{result:?}");
    assert_eq!(run.gpus[0].clone().tuning_state().unwrap().core_offset, Some(MhzOffset(offset)));
}

async fn control_run(paced: bool, virtual_ticks: Option<mpsc::Receiver<u32>>) -> Vec<DeviceView> {
    let dir = tempfile::tempdir().unwrap();
    let run = Running::new(dir.path(), 1);
    let (mut gui, _) = gui_with_profiles(&run, dir.path());
    let gpu = &run.gpus[0];
    gpu.set_load(1.0);
    let mut trace = Vec::new();
    let start = Instant::now();
    let mut worst = Duration::ZERO;
    let mut missed = 0;
    for tick in 0..12 {
        const PERIOD: Duration = Duration::from_millis(250);
        for part in 1..=4 {
            let due = start + POLL_INTERVAL * tick + PERIOD * part;
            if paced {
                tokio::time::sleep_until(due.into()).await;
            }
            // Only the unpaced trial synchronizes virtual clocks. The wall-clock
            // trial and the stalled collector never wait here.
            if let Some(ticks) = &virtual_ticks {
                assert_eq!(ticks.recv_timeout(Duration::from_secs(10)).unwrap(), tick * 4 + part);
            }
            if part == 1 {
                gpu.with_faults(|f| {
                    f.temp_sensor_fails = (2..5).contains(&tick);
                    f.fan_writes_fail = (7..10).contains(&tick);
                });
                if matches!(tick, 0 | 5 | 10) {
                    tune(&run, 60 + tick as i32);
                }
                if tick == 7 {
                    gpu.set_temp(74.0);
                }
            }
            gpu.step(PERIOD);
            run.service.lock().unwrap().tick(PERIOD);
            if paced {
                let elapsed = due.elapsed();
                worst = worst.max(elapsed);
                missed += usize::from(elapsed >= PERIOD);
            }
        }
        let device = gui.poll().await.devices.remove(0);
        let temp = device.readings.iter().find(|r| r.label == "Temperature").unwrap();
        assert_eq!(temp.value == "n/a", (2..5).contains(&tick));
        let firmware = gpu.fans_on_firmware();
        assert_eq!(firmware, device.fan_mode == "firmware control");
        match tick {
            1 | 6 | 11 => assert!(!firmware),
            4 | 9 => assert!(firmware, "tick {tick}"),
            _ => {}
        }
        trace.push(device);
    }
    run.service.lock().unwrap().shutdown();
    assert!(gpu.fans_on_firmware());
    if paced {
        println!("48 fan ticks, worst scheduled start to completion {worst:?}, missed {missed}");
        assert_eq!(missed, 0);
    }
    trace
}

#[tokio::test]
async fn four_targets_and_source_failures_preserve_the_control_trace() {
    let paced = std::env::var_os("SOL_FRAME_PACED").is_some();
    let baseline = control_run(paced, None).await;
    let (ready, start) = mpsc::sync_channel(0);
    let worker = std::thread::spawn(move || stress_frames(ready, paced));
    start.recv_timeout(Duration::from_secs(10)).unwrap();
    let began = Instant::now();
    let active = control_run(paced, (!paced).then_some(start)).await;
    let ended = Instant::now();
    let (burst, loss) = worker.join().unwrap();
    assert!(began <= burst && loss <= ended);
    assert_eq!(active, baseline);
}

fn stress_frames(ready: mpsc::SyncSender<u32>, paced: bool) -> (Instant, Instant) {
    let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
    let hub = Hub::default();
    let dir = tempfile::tempdir().unwrap();
    let mut gui = Monitor::new(&hub).with_preferences(dir.path().join("targeting.toml"));
    gui.act(Action::Toggle);
    let sprint = sprint_instance(&gui);
    gui.act(Action::Lock(sprint));
    let target = gui.target().unwrap();
    let mut slow = hub.subscribe(OWNER, target).unwrap();
    let mut wire = hub.subscribe(OWNER, target).unwrap();
    let events = Rc::new(Cell::new(0));
    let (registered, mut peers) = competing_targets(&hub, &events);
    for caller in [None, Some(Identity { user: 1, session: 2 }), Some(Identity { user: 2, session: 1 })] {
        assert!(matches!(hub.subscribe(caller, target), Err(Error::Unavailable)));
    }
    ready.send(0).unwrap();
    let start = Instant::now();
    let mut phases = Vec::new();
    let mut last = start;
    let mut gap = Duration::ZERO;
    let mut latency = Duration::ZERO;
    let mut max_bytes = 0;
    for step in 1..=48 {
        let due = start + Duration::from_millis(250) * step;
        if paced {
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
        }
        match step {
            21 => gui.act(Action::Interrupt),
            28 => gui.act(Action::Exhaust),
            _ => {}
        }
        gui.tick();
        let panel = gui.view();
        if !paced {
            ready.send(step).unwrap();
        }
        let now = Instant::now();
        if matches!(step, 20 | 28) {
            phases.push(now);
        }
        gap = gap.max(now - last);
        last = now;
        if paced {
            latency = latency.max(now.saturating_duration_since(due));
        }
        for (pid, peer) in &mut peers {
            let batch = peer.read().unwrap();
            assert_eq!(batch.missed, 0);
            assert_eq!(batch.intervals.len(), if step == 1 { 249 } else { 250 });
            for (a, b) in batch.intervals {
                assert_eq!(a % 1_000_000, u128::from(*pid));
                assert_eq!(b - a, 1_000_000);
            }
        }
        max_bytes = max_bytes.max(check_sprint(&runtime, &mut wire, step));
        match step {
            1..=20 => {
                assert_eq!(panel.values.displayed, "1000.00 FPS");
                assert_eq!(panel.chart.unwrap().samples, step as usize * 250);
            }
            21 | 28.. => {
                assert_eq!(panel.state, "Interrupted");
                assert!(panel.time.is_empty());
            }
            26 | 27 => {
                assert_eq!(panel.state, "Active");
                assert_eq!(panel.time, if step == 26 { "6.50 s" } else { "6.75 s" });
            }
            _ => assert_ne!(panel.state, "Active"),
        }
        if step == 20 {
            drain_slow_reader(&mut slow);
        }
    }
    println!("48 panels in {:?}, max gap {gap:?}, max line {max_bytes} bytes", last - start);
    if paced {
        println!("worst scheduled update to panel {latency:?}");
    }
    slow.cancel();
    // Steps 28 through 48 consumed the first 21 ticks of the retry schedule.
    for _ in 21..145 {
        gui.tick();
    }
    assert_eq!(gui.view().state, "Failed");
    // The wire reader still owes its client the gap from the retry window.
    check_sprint(&runtime, &mut wire, 172);
    gui.act(Action::Retry);
    gui.tick();
    assert_eq!(gui.view().values.displayed, "1000.00 FPS");
    assert_eq!(gui.view().time, "43.25 s");
    check_sprint(&runtime, &mut wire, 173);
    hub.restart();
    gui.tick();
    assert_eq!(gui.view().state, "Interrupted");
    check_sprint(&runtime, &mut wire, 174);
    for _ in 0..4 {
        gui.tick();
    }
    assert_eq!(gui.view().values.displayed, "1000.00 FPS");
    assert_eq!(gui.view().time, "44.50 s");
    check_sprint(&runtime, &mut wire, 178);
    gui.act(Action::Restart(sprint));
    assert!(matches!(wire.read(), Err(Error::Unavailable)));
    assert!(matches!(hub.subscribe(OWNER, target), Err(Error::Unavailable)));
    let next = sprint_instance(&gui);
    gui.act(Action::Lock(next));
    gui.tick();
    assert_eq!(gui.view().values.displayed, "1000.00 FPS");
    gui.act(Action::Toggle);
    assert!(gui.target().is_none());
    drop(peers);
    let stopped = events.get();
    gui.tick();
    assert_eq!(events.get(), stopped);
    // All four slots must be reusable, including the one released by Toggle.
    let mut readers: Vec<_> = registered.iter().map(|t| hub.subscribe(OWNER, *t).unwrap()).collect();
    hub.shutdown();
    assert!(readers.iter_mut().all(|r| matches!(r.read(), Err(Error::Unavailable))));
    assert!(matches!(hub.subscribe(OWNER, registered[0]), Err(Error::Unavailable)));
    (phases[0], phases[1])
}

fn check_sprint(runtime: &tokio::runtime::Runtime, wire: &mut Client<'_>, step: u32) -> usize {
    #[derive(serde::Deserialize)]
    struct Page {
        intervals: Vec<(u64, u64)>,
        interrupted: bool,
        missed: u64,
    }
    let line = runtime.block_on(wire.read_line()).unwrap();
    assert!(line.ends_with(b"\n") && line.len() <= sol_ipc::framing::MAX_MESSAGE_BYTES);
    let page: Page = serde_json::from_slice(&line).unwrap();
    assert_eq!(page.missed, 0);
    assert_eq!(page.interrupted, matches!(step, 21..=24 | 28..=48 | 172 | 174), "tick {step}");
    if matches!(step, 1..=20 | 26 | 27 | 173 | 178) {
        assert_eq!(page.intervals.len(), 250);
        let mut start = u64::from(step - 1) * 250_000_000;
        for pair in page.intervals {
            assert_eq!(pair, (start, start + 1_000_000));
            start += 1_000_000;
        }
    } else {
        assert!(page.intervals.is_empty());
    }
    line.len()
}

fn sprint_instance(gui: &Monitor<'_>) -> monitor::Instance {
    gui.view().windows.into_iter().find(|w| w.label.starts_with("Sprint.exe")).unwrap().id
}

fn competing_targets<'a>(hub: &'a Hub, events: &Rc<Cell<u32>>) -> (Vec<Target>, Vec<(u32, Client<'a>)>) {
    let mut peers = Vec::new();
    // Distinct sub-microsecond phases make a batch from another target detectable.
    let mut registered = Vec::new();
    for pid in 901..=904 {
        let count = events.clone();
        let other = hub.launch(pid, OWNER, move || {
            let count = count.clone();
            (0u64..).map(move |n| {
                count.set(count.get() + 1);
                (Duration::from_nanos(n * 1_000_000 + u64::from(pid)), Change::Displayed(1))
            })
        });
        registered.push(other);
        if pid == 904 {
            assert!(matches!(hub.subscribe(OWNER, other), Err(Error::Capacity)));
        } else {
            peers.push((pid, hub.subscribe(OWNER, other).unwrap()));
        }
    }
    (registered, peers)
}

fn drain_slow_reader(slow: &mut Client<'_>) {
    for page in 0..QUEUE_LIMIT / BATCH_LIMIT {
        let batch = slow.read().unwrap();
        assert_eq!(batch.missed, if page == 0 { 904 } else { 0 });
        assert_eq!(batch.intervals.len(), 256);
    }
    assert!(slow.read().unwrap().intervals.is_empty());
}

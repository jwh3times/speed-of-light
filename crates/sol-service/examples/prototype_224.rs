//! Throwaway #224. Real Service and simulated GPU. No ETW, pipes, host service or vendor backend.
//! cargo run --offline --locked -p sol-service --example prototype_224
use anyhow::{Context, Result, bail, ensure};
use sol_core::compat::CompatMatrix;
use sol_core::profile::Profile;
use sol_core::sim::{SimConfig, SimulatedGpu};
use sol_core::tuner::SafetyPolicy;
use sol_ipc::{DeviceStatus, FanModeView, Request, Response};
use sol_service::{Service, ServiceOptions};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, TrySendError, sync_channel};
use std::thread;
use std::time::Duration;

const SECOND: Duration = Duration::from_secs(1);
const LIMIT: Duration = Duration::from_secs(10);
const CAPACITY: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Case {
    Disabled,
    Stall,
    Exit,
    Burst,
    Disconnect,
    Collision,
}

#[derive(Debug, PartialEq)]
enum Phase {
    Idle,
    Starting,
    Active,
    Closing,
    Blocked,
}

#[derive(Debug)]
enum Command {
    Start,
    Stop,
    Frames(usize),
    Exit,
}

enum Notice {
    Started,
    Gap,
    Cleared,
    Occupied,
}

struct Capture {
    phase: Phase,
    generation: u32,
    interval_us: Option<u32>,
    commands: SyncSender<Command>,
    notices: Receiver<Notice>,
    frames: Receiver<(u32, u32)>,
}

impl Capture {
    fn request(&mut self) -> bool {
        if self.phase != Phase::Idle {
            return false;
        }
        if self.commands.try_send(Command::Start).is_err() {
            self.block();
            return false;
        }
        self.phase = Phase::Starting;
        true
    }

    fn disconnect(&mut self) -> Result<()> {
        ensure!(self.phase == Phase::Active);
        self.interval_us = None;
        self.phase = Phase::Closing;
        self.commands.try_send(Command::Stop)?;
        Ok(())
    }

    fn block(&mut self) {
        self.interval_us = None;
        self.phase = Phase::Blocked;
    }

    // The control loop never waits for a frame, command acknowledgement or worker exit.
    fn poll(&mut self) {
        let mut gap = false;
        match self.notices.try_recv() {
            Ok(Notice::Started) if self.phase == Phase::Starting => {
                self.generation += 1;
                self.phase = Phase::Active;
            }
            Ok(Notice::Cleared) if self.phase == Phase::Closing => self.phase = Phase::Idle,
            Ok(Notice::Gap) => {
                self.interval_us = None;
                gap = true;
            }
            Ok(_) | Err(TryRecvError::Disconnected) => self.block(),
            Err(TryRecvError::Empty) => {}
        }
        for _ in 0..CAPACITY {
            let Ok((generation, interval)) = self.frames.try_recv() else { break };
            if !gap && self.phase == Phase::Active && generation == self.generation {
                self.interval_us = Some(interval);
            }
        }
    }
}

#[derive(Default, Debug)]
struct Counts {
    starts: u32,
    stops: u32,
    dropped: usize,
}

// Only the scripted controller can change its simulated capture. The handshakes
// let the scenario driver place faults exactly between ticks, outside the service.
fn scenario(case: Case) -> Result<Vec<DeviceStatus>> {
    let dir = tempfile::tempdir()?;
    let gpu = SimulatedGpu::new(SimConfig::default());
    gpu.set_load(1.0);
    let opts = ServiceOptions {
        state_dir: dir.path().to_owned(),
        policy: SafetyPolicy { allow_unverified: true, ..SafetyPolicy::default() },
        startup_profile: None,
        stability_window: Duration::from_secs(3600),
        config_rejected: None,
    };
    let mut svc = Service::with_devices(vec![Box::new(gpu.clone())], opts, CompatMatrix::default())
        .with_conflict_detector(Vec::new);
    let profile = Profile::from_toml(
        r#"schema = 1
name = "prototype"
[fan]
mode = "curve"
points = [[40, 30], [60, 50], [75, 100]]
"#,
    )?;
    let Response::Applied { reports } =
        svc.handle(Request::ApplyProfile { profile, allow_unverified: false })
    else {
        bail!("profile refused")
    };
    ensure!(reports.len() == 1 && reports[0].all_applied());

    if case == Case::Disabled {
        let baseline = monitor(&mut svc, &gpu, || Ok(()))?;
        svc.shutdown();
        return Ok(baseline);
    }

    let (commands, inbox) = sync_channel(1);
    let (events, notices) = sync_channel(2);
    let (samples, frames) = sync_channel(CAPACITY);
    let (done, ready) = sync_channel(1);
    let (release, paused) = sync_channel(1);
    let mut capture =
        Capture { phase: Phase::Idle, generation: 0, interval_us: None, commands, notices, frames };
    let worker = thread::spawn(move || -> Result<Counts> {
        let mut counts = Counts::default();
        let mut owned = false;
        while let Ok(command) = inbox.recv_timeout(LIMIT) {
            match command {
                Command::Start => {
                    ensure!(!owned);
                    counts.starts += 1;
                    // Another tool wins the exclusive start after an absence check.
                    if case == Case::Collision && counts.starts == 2 {
                        events.try_send(Notice::Occupied)?;
                    } else {
                        owned = true;
                        events.try_send(Notice::Started)?;
                    }
                }
                Command::Stop => {
                    ensure!(owned);
                    counts.stops += 1;
                    if case == Case::Stall {
                        done.send(())?;
                        paused.recv_timeout(LIMIT)?;
                        samples.try_send((counts.starts, 99_999))?;
                    }
                    owned = false;
                    // This script confirms completion AND observes absence.
                    events.try_send(Notice::Cleared)?;
                }
                Command::Frames(n) => {
                    ensure!(owned);
                    let before = counts.dropped;
                    for _ in 0..n {
                        match samples.try_send((counts.starts, 16_667)) {
                            Err(TrySendError::Full(_)) => counts.dropped += 1,
                            Err(e) => return Err(e.into()),
                            Ok(()) => {}
                        }
                    }
                    if counts.dropped != before {
                        events.try_send(Notice::Gap)?;
                    }
                }
                Command::Exit => {
                    drop(events);
                    return Ok(counts);
                }
            }
            done.send(())?;
        }
        Ok(counts)
    });

    ensure!(capture.request());
    ready.recv_timeout(LIMIT)?;
    capture.poll();
    capture.commands.try_send(Command::Frames(1))?;
    ready.recv_timeout(LIMIT)?;
    capture.poll();
    ensure!(capture.interval_us == Some(16_667));
    capture.commands.try_send(Command::Frames(if case == Case::Burst { 10_000 } else { 1 }))?;
    ready.recv_timeout(LIMIT)?;
    match case {
        Case::Disabled | Case::Burst => {}
        Case::Exit => {
            capture.commands.try_send(Command::Exit)?;
            // Wait for the controller to vanish with a frame still queued.
            ensure!(matches!(
                ready.recv_timeout(LIMIT),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
            ));
        }
        Case::Stall | Case::Disconnect | Case::Collision => {
            capture.disconnect()?;
            ensure!(!capture.request() && capture.interval_us.is_none());
            ready.recv_timeout(LIMIT)?;
            if case == Case::Stall {
                // Advance the scripted deadline while stop remains inside the worker.
                capture.block();
            }
        }
    }
    capture.poll();
    ensure!(capture.interval_us.is_none());
    if matches!(case, Case::Disconnect | Case::Collision) {
        ensure!(capture.phase == Phase::Idle && capture.request());
        ready.recv_timeout(LIMIT)?;
        capture.poll();
    }
    let expected = match case {
        Case::Disabled => Phase::Idle,
        Case::Burst | Case::Disconnect => Phase::Active,
        _ => Phase::Blocked,
    };
    ensure!(capture.phase == expected);
    let history = monitor(&mut svc, &gpu, || {
        capture.poll();
        ensure!(capture.phase == expected && capture.interval_us.is_none());
        ensure!(!capture.request());
        Ok(())
    })?;

    if case == Case::Stall {
        // The driver releases the stalled operation only after service shutdown.
        svc.shutdown();
        ensure!(gpu.fans_on_firmware());
        release.send(())?;
        ready.recv_timeout(LIMIT)?;
        capture.poll();
        ensure!(capture.phase == Phase::Blocked && capture.interval_us.is_none() && !capture.request());
    }
    if capture.phase == Phase::Active {
        capture.commands.try_send(Command::Frames(1))?;
        ready.recv_timeout(LIMIT)?;
        capture.poll();
        ensure!(capture.interval_us == Some(16_667));
        capture.disconnect()?;
        ready.recv_timeout(LIMIT)?;
        capture.poll();
        ensure!(capture.phase == Phase::Idle);
    }
    if case != Case::Stall {
        svc.shutdown();
        ensure!(gpu.fans_on_firmware());
    }
    drop(capture);
    let counts = worker.join().map_err(|_| anyhow::anyhow!("controller panicked"))??;
    let totals = match case {
        Case::Disabled => bail!("baseline should never start a worker"),
        Case::Exit => (1, 0, 0),
        Case::Stall => (1, 1, 0),
        Case::Burst => (1, 1, 10_000 - CAPACITY),
        Case::Disconnect => (2, 2, 0),
        Case::Collision => (2, 1, 0),
    };
    ensure!((counts.starts, counts.stops, counts.dropped) == totals);
    println!("{case:?}: {expected:?} during 120 ticks, {counts:?} including teardown");
    Ok(history)
}

fn monitor(
    svc: &mut Service,
    gpu: &SimulatedGpu,
    mut poll: impl FnMut() -> Result<()>,
) -> Result<Vec<DeviceStatus>> {
    let mut history = Vec::new();
    for tick in 1..=120 {
        if tick == 118 {
            gpu.with_faults(|f| f.temp_sensor_fails = true);
        }
        gpu.step(SECOND);
        svc.tick(SECOND);
        poll()?;
        let Response::Status { mut devices, .. } = svc.handle(Request::Status) else {
            bail!("status failed")
        };
        let device = devices.pop().context("missing device")?;
        let telemetry = device.telemetry.as_ref().context("missing telemetry")?;
        ensure!(telemetry.gpu_utilization.is_some() && telemetry.gpu_temp.is_some() == (tick < 118));
        if tick == 117 {
            ensure!(matches!(device.fan_mode, FanModeView::Curve { last_duty: Some(_) }));
            ensure!(!gpu.fans_on_firmware());
        }
        history.push(device);
    }
    ensure!(gpu.fans_on_firmware() && history[119].fan_mode == FanModeView::Firmware);
    Ok(history)
}

fn main() -> Result<()> {
    let baseline = scenario(Case::Disabled)?;
    for (i, status) in baseline.iter().enumerate() {
        if i == 0 || baseline[i - 1].fan_mode != status.fan_mode {
            let temp = status.telemetry.as_ref().and_then(|t| t.gpu_temp);
            println!("Tick {}: {temp:?}, {:?}", i + 1, status.fan_mode);
        }
    }
    let changes = baseline[..117].windows(2).filter(|p| p[0].fan_mode != p[1].fan_mode).count();
    ensure!(changes > 0);
    println!(
        "Fan setting changed {changes} times before sensor loss. Final mode {:?}",
        baseline[119].fan_mode
    );
    for case in [Case::Stall, Case::Exit, Case::Burst, Case::Disconnect, Case::Collision] {
        let actual = scenario(case)?;
        ensure!(actual == baseline, "device status diverged during {case:?}");
    }
    println!("All five scenarios matched every device status with capture disabled.");
    Ok(())
}

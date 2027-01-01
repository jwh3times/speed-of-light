//! Wall-clock companion to scripts/measure-frames.ps1. No host, vendor or ETW.
use anyhow::{Result, bail, ensure};
use sol_core::compat::CompatMatrix;
use sol_core::profile::Profile;
use sol_core::sim::{SimConfig, SimulatedGpu};
use sol_core::tuner::SafetyPolicy;
use sol_ipc::{FanModeView, Request, Response};
use sol_service::{Service, ServiceOptions};
use std::time::{Duration, Instant};

fn main() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let gpu = SimulatedGpu::new(SimConfig::default());
    gpu.set_load(1.0);
    let opts = ServiceOptions {
        state_dir: dir.path().to_owned(),
        policy: SafetyPolicy { allow_unverified: true, ..SafetyPolicy::default() },
        startup_profile: None,
        stability_window: Duration::from_secs(3600),
        policy_inputs: sol_service::config::ConfigOrigin::Installed.into(),
    };
    let mut service = Service::with_devices(vec![Box::new(gpu.clone())], opts, CompatMatrix::default())
        .with_conflict_detector(Vec::new);
    let profile = Profile::from_toml(
        r#"schema = 1
name = "deadline trial"
[fan]
mode = "curve"
points = [[40, 30], [60, 50], [75, 100]]
"#,
    )?;
    let Response::Applied { reports } =
        service.handle(Request::ApplyProfile { profile, allow_unverified: false })
    else {
        bail!("profile refused")
    };
    ensure!(reports.len() == 1 && reports[0].all_applied());

    // Fixed releases. A job must finish before the next release, even after a late wake.
    let period = Duration::from_millis(250);
    let mut release = Instant::now();
    let mut last = release;
    let mut worst = Duration::ZERO;
    let mut misses = 0;
    // The comparison peer has a 14 s lifetime, including both reader starts.
    const TICKS: u32 = 72;
    for _ in 0..TICKS {
        release += period;
        std::thread::sleep(release.saturating_duration_since(Instant::now()));
        let now = Instant::now();
        let dt = now - last;
        last = now;
        gpu.step(dt);
        service.tick(dt);
        let Response::Status { devices, .. } = service.handle(Request::Status) else {
            bail!("status unavailable")
        };
        ensure!(matches!(devices[0].fan_mode, FanModeView::Curve { last_duty: Some(_) }));
        ensure!(!gpu.fans_on_firmware());
        let elapsed = release.elapsed();
        worst = worst.max(elapsed);
        if elapsed >= period {
            misses += 1;
        }
    }
    service.shutdown();
    ensure!(gpu.fans_on_firmware());
    println!("{TICKS} {misses} {}", worst.as_micros());
    Ok(())
}

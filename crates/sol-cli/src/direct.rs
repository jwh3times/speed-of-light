//! Commands that open the hardware directly instead of going through the service, to read.
//! `probe` and `doctor` only read; `selftest`, which writes, is in its own module.

use crate::format;
use anyhow::Result;
use serde::Serialize;
use sol_core::compat::{CompatMatrix, Feature, Verdict};
use sol_core::device::{Capabilities, DeviceInfo, Telemetry, TuningState};
use sol_service::backends::{self, BackendStatus};
use sol_service::conflicts::{self, Conflict};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn probe(simulate: Option<u32>, json: bool) -> Result<()> {
    let opened = backends::open_all(simulate, 0.0);
    if json {
        #[derive(Serialize)]
        struct Dev {
            info: DeviceInfo,
            capabilities: Option<Capabilities>,
            telemetry: Option<Telemetry>,
        }
        #[derive(Serialize)]
        struct Out<'a> {
            backends: &'a [BackendStatus],
            devices: Vec<Dev>,
        }
        let devices = opened
            .devices
            .iter()
            .map(|d| Dev {
                info: d.info().clone(),
                capabilities: d.capabilities().ok(),
                telemetry: d.telemetry().ok(),
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&Out { backends: &opened.statuses, devices })?);
        return Ok(());
    }
    for s in &opened.statuses {
        println!("{:<12} {:<12} {}", s.backend, s.status.to_string(), s.detail);
    }
    for d in &opened.devices {
        println!();
        print!("{}", format::device_block(d.info(), d.capabilities().ok().as_ref()));
        match d.telemetry() {
            Ok(t) => println!("  {}", format::telemetry_line("now", &t)),
            Err(e) => println!("  telemetry error: {e}"),
        }
    }
    let found = conflicts::detect();
    if !found.is_empty() {
        println!();
        for c in found {
            let note = if c.blocks_writes() {
                "will conflict with tuning/fan writes"
            } else {
                "overlay only, no conflict"
            };
            println!("running: {} ({}) - {note}", c.tool, c.process);
        }
    }
    Ok(())
}

/// 64-bit FNV-1a. Stable across Rust versions, unlike `DefaultHasher`, so the same GPU hashes
/// the same in every report.
fn fnv1a(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

fn windows_version() -> Option<String> {
    let out = std::process::Command::new("cmd").args(["/C", "ver"]).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!text.is_empty()).then_some(text)
}

#[derive(Serialize)]
struct CompatRow {
    feature: Feature,
    verdict: Verdict,
}

#[derive(Serialize)]
struct DeviceReport {
    info: DeviceInfo,
    capabilities: Result<Capabilities, String>,
    telemetry: Result<Telemetry, String>,
    tuning_state: Result<TuningState, String>,
    compat: Vec<CompatRow>,
}

#[derive(Serialize)]
struct HardwareReport {
    report_schema: u32,
    tool_version: &'static str,
    generated_unix: u64,
    os: String,
    windows_version: Option<String>,
    backends: Vec<BackendStatus>,
    other_tools_running: Vec<Conflict>,
    devices: Vec<DeviceReport>,
}

/// A read-only hardware report for bug reports and the compatibility matrix. Device UUIDs are
/// replaced with a hash so a report doesn't fingerprint the machine.
pub fn doctor(simulate: Option<u32>, out: Option<std::path::PathBuf>) -> Result<()> {
    let opened = backends::open_all(simulate, 0.0);
    let matrix = CompatMatrix::builtin();
    let devices = opened
        .devices
        .iter()
        .map(|d| {
            let mut info = d.info().clone();
            let vendor_prefix = info.id.0.split(':').next().unwrap_or("gpu").to_string();
            info.id.0 = format!("{vendor_prefix}:{:016x}", fnv1a(&info.id.0));
            let compat = [Feature::Telemetry, Feature::PowerLimit, Feature::ClockOffset, Feature::FanControl]
                .into_iter()
                .map(|feature| CompatRow {
                    feature,
                    verdict: matrix.lookup(
                        info.vendor,
                        feature,
                        info.driver_version.as_deref(),
                        info.architecture.as_deref(),
                    ),
                })
                .collect();
            DeviceReport {
                info,
                capabilities: d.capabilities().map_err(|e| e.to_string()),
                telemetry: d.telemetry().map_err(|e| e.to_string()),
                tuning_state: d.tuning_state().map_err(|e| e.to_string()),
                compat,
            }
        })
        .collect();
    let report = HardwareReport {
        report_schema: 1,
        tool_version: env!("CARGO_PKG_VERSION"),
        generated_unix: SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0),
        os: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        windows_version: windows_version(),
        backends: opened.statuses,
        other_tools_running: conflicts::detect(),
        devices,
    };
    let text = serde_json::to_string_pretty(&report)?;
    match out {
        Some(path) => {
            std::fs::write(&path, &text)?;
            eprintln!("wrote {}", path.display());
        }
        None => println!("{text}"),
    }
    Ok(())
}

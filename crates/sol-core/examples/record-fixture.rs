//! Writes a recording fixture for the regression tests: `sol record`'s own capture (schema 1,
//! redacted, marked simulated) of a simulated GPU while a fault plays out. Run it by hand when a
//! fixture is added or deliberately rebuilt, then review the file before committing it:
//!
//! ```text
//! cargo run -p sol-core --example record-fixture -- <scenario> <out.json>
//! ```
//!
//! It never replaces a file. The recorder only reads, as it always does: where a scenario needs
//! a write (a power limit, a fan duty), the generator makes it on the GPU between two samples,
//! as another tool would, and the recording holds only what the reads showed afterwards. A test
//! that needs the write itself adds it as a synthetic response.

use sol_core::recording::{SIMULATED, TimedCapture};
use sol_core::sim::{SimBackend, SimConfig, SimulatedGpu};
use sol_core::{GpuDevice, Milliwatts, Percent};
use std::error::Error;
use std::fs::OpenOptions;
use std::time::Duration;

const INTERVAL: Duration = Duration::from_millis(250);
const LIMIT: usize = 64 * 1024;

/// What happens to the GPU before each sample, by the sample's number from 0.
struct Scenario {
    config: SimConfig,
    samples: usize,
    before: fn(&mut SimulatedGpu, usize),
}

fn scenario(name: &str) -> Option<Scenario> {
    Some(match name {
        // The driver accepts a 250 W power limit and keeps 320 W.
        "ignored-power-limit" => Scenario {
            config: SimConfig::default(),
            samples: 2,
            before: |gpu, n| {
                if n == 0 {
                    gpu.with_faults(|f| f.ignore_power_writes = true);
                }
                if n == 1 {
                    let _ = gpu.set_power_limit(Milliwatts(250_000));
                }
            },
        },
        // Fans told to run at 70 % report that target at once but take seconds to get there.
        "fan-spin-up" => Scenario {
            config: SimConfig { fan_ramp_per_sec: Some(10.0), ..SimConfig::default() },
            samples: 2,
            before: |gpu, n| {
                if n == 0 {
                    // The fans are spinning at the firmware's duty before anything is written.
                    gpu.step(Duration::ZERO);
                }
                if n == 1 {
                    let _ = gpu.set_fan_duty(Percent::clamped(70.0));
                    gpu.step(Duration::from_secs(1));
                }
            },
        },
        // The temperature sensor stops reporting after four readings, for three more.
        "temperature-sensor-lost" => Scenario {
            config: SimConfig::default(),
            samples: 7,
            before: |gpu, n| {
                if n == 4 {
                    gpu.with_faults(|f| f.temp_sensor_fails = true);
                }
            },
        },
        _ => return None,
    })
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [name, out] = args.as_slice() else {
        return Err("usage: record-fixture <scenario> <out.json>".into());
    };
    let Some(scenario) = scenario(name) else {
        return Err(format!(
            "no scenario {name:?}: ignored-power-limit, fan-spin-up, temperature-sensor-lost"
        )
        .into());
    };
    let mut gpu = SimulatedGpu::with_id(scenario.config, "sim:0");
    let mut file = OpenOptions::new().write(true).create_new(true).open(out)?;

    let mut capture = TimedCapture::default();
    let backend = SimBackend::new(vec![gpu.clone()]);
    capture.open(SIMULATED, || Ok(Box::new(backend)));
    let mut taken = 0;
    let stop = capture.write_segment(&mut file, LIMIT, || {
        if taken == scenario.samples {
            return false;
        }
        if taken > 0 {
            std::thread::sleep(INTERVAL);
        }
        (scenario.before)(&mut gpu, taken);
        taken += 1;
        true
    })?;
    eprintln!("wrote {out}: {taken} samples, {stop:?}");
    Ok(())
}

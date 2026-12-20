//! Writes a recording fixture for the regression tests: a schema-1 recording of a simulated GPU,
//! redacted and marked simulated by the same capture `sol record` uses, while a fault plays out.
//! Run it by hand when a fixture is added or rebuilt, then review the file before committing it:
//!
//! ```text
//! cargo run -p sol-core --example record-fixture -- <scenario> <out.json>
//! ```
//!
//! It never replaces a file: delete a fixture to rebuild it. The capture only reads, as
//! `sol record` does: where a scenario needs a write (a power limit, a fan duty), the generator
//! makes it on the GPU after a sample, as another tool would, and the recording holds only what
//! the reads showed afterwards. A test that needs the write adds it as a synthetic response.

use sol_core::recording::{Due, SIMULATED, Stop, TimedCapture};
use sol_core::sim::{SimBackend, SimConfig, SimulatedGpu};
use sol_core::{DeviceResult, GpuDevice, Milliwatts, Percent};
use std::error::Error;
use std::fs::OpenOptions;
use std::time::Duration;

/// Between samples, in wall-clock time and in the simulator's time alike.
const INTERVAL: Duration = Duration::from_millis(250);
/// A fixture is small: every scenario fits one segment of this size.
const FIXTURE_LIMIT: usize = 64 * 1024;

/// What happens to the GPU before each sample, by the sample's number from 0. Whatever happens
/// before sample `n` then has `INTERVAL` to take effect.
struct Scenario {
    config: SimConfig,
    samples: usize,
    before: fn(&mut SimulatedGpu, usize) -> DeviceResult<()>,
}

/// Each scenario by name, with what makes it.
type Named = (&'static str, fn() -> Scenario);

const SCENARIOS: &[Named] = &[
    // The driver accepts a 250 W power limit and keeps 320 W.
    ("ignored-power-limit", || Scenario {
        config: SimConfig::default(),
        samples: 2,
        before: |gpu, n| {
            gpu.with_faults(|f| f.ignore_power_writes = true);
            if n == 1 { gpu.set_power_limit(Milliwatts(250_000)) } else { Ok(()) }
        },
    }),
    // Fans told to run at 70 % report that target at once but take seconds to get there.
    ("fan-spin-up", || Scenario {
        config: SimConfig { fan_ramp_per_sec: Some(10.0), ..SimConfig::default() },
        samples: 2,
        before: |gpu, n| if n == 1 { gpu.set_fan_duty(Percent::clamped(70.0)) } else { Ok(()) },
    }),
    // The temperature sensor stops reporting after four readings, for three more.
    ("temperature-sensor-lost", || Scenario {
        config: SimConfig::default(),
        samples: 7,
        before: |gpu, n| {
            if n == 4 {
                gpu.with_faults(|f| f.temp_sensor_fails = true);
            }
            Ok(())
        },
    }),
];

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [name, out] = args.as_slice() else {
        return Err("usage: record-fixture <scenario> <out.json>".into());
    };
    let Some((_, scenario)) = SCENARIOS.iter().find(|(known, _)| known == name) else {
        let known: Vec<&str> = SCENARIOS.iter().map(|(known, _)| *known).collect();
        return Err(format!("no scenario {name:?}: {}", known.join(", ")).into());
    };
    let scenario = scenario();
    let mut gpu = SimulatedGpu::with_id(scenario.config, "sim:0");
    let mut file = OpenOptions::new().write(true).create_new(true).open(out)?;

    let mut capture = TimedCapture::default();
    let backend = SimBackend::new(vec![gpu.clone()]);
    capture.open(SIMULATED, || Ok(Box::new(backend)));
    let mut taken = 0;
    let mut failed = None;
    let stop = capture.write_segment(&mut file, FIXTURE_LIMIT, || {
        if taken == scenario.samples || failed.is_some() {
            return Due::Complete;
        }
        if let Err(e) = (scenario.before)(&mut gpu, taken) {
            failed = Some(e);
            return Due::Complete;
        }
        if taken > 0 {
            std::thread::sleep(INTERVAL);
        }
        // The first step starts the simulator's clock, and its fans at the firmware's duty.
        gpu.step(if taken == 0 { Duration::ZERO } else { INTERVAL });
        taken += 1;
        Due::Sample
    })?;
    if let Some(e) = failed {
        return Err(format!("{out} is incomplete: the scenario's write failed: {e}").into());
    }
    if stop != Stop::Complete || taken != scenario.samples {
        return Err(format!("{out} is incomplete: {taken} samples, {stop:?}").into());
    }
    eprintln!("wrote {out}: {taken} samples");
    Ok(())
}

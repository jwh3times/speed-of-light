//! Opening every vendor backend and reporting what was found. Shared by the service and the
//! CLI's direct (no-service) commands.

use sol_core::backend::{Backend, BackendError, GpuDevice};
use sol_core::sim::{SimBackend, SimConfig, SimulatedGpu};
pub use sol_ipc::{BackendState, BackendStatus};

#[derive(Debug, Default)]
pub struct Opened {
    pub devices: Vec<Box<dyn GpuDevice>>,
    pub statuses: Vec<BackendStatus>,
}

impl Opened {
    /// Trying again may find a GPU: some backend's runtime is installed but not ready yet, or
    /// failed unexpectedly. Only a missing or unusable runtime is given up on.
    pub fn worth_retrying(&self) -> bool {
        self.statuses.iter().any(|s| matches!(s.status, BackendState::NotReady | BackendState::Error))
    }

    /// Ask an opened backend (or the error opening it) for its GPUs, keep them, and report how
    /// it went. The service reads every backend through here, and so can a test's replayed one.
    pub fn add(&mut self, name: &str, backend: Result<Box<dyn Backend>, BackendError>) {
        let (status, detail, devices) = match backend.and_then(|mut b| b.devices()) {
            // A runtime that initialised but sees no GPU is treated as not ready: at boot the
            // driver can answer before it has enumerated the cards.
            Ok(devs) if devs.is_empty() => (BackendState::NotReady, "no devices yet".to_string(), 0),
            Ok(devs) => {
                let n = devs.len();
                self.devices.extend(devs);
                (BackendState::Ok, format!("{n} device(s)"), n)
            }
            Err(BackendError::NotPresent(d)) => (BackendState::NotPresent, d, 0),
            Err(BackendError::NotReady(d)) => (BackendState::NotReady, d, 0),
            Err(BackendError::Unavailable(d)) => (BackendState::Unavailable, d, 0),
            Err(BackendError::Init(d)) => (BackendState::Error, d, 0),
        };
        self.statuses.push(BackendStatus { backend: name.to_string(), status, detail, devices });
    }
}

/// `n` simulated GPUs at `load` (0..1), on wall-clock time. With `ignore_writes`, they take
/// power-limit and clock-offset writes but keep their values: every such write is Not enforced.
pub fn simulated(n: u32, load: f32, ignore_writes: bool) -> Vec<SimulatedGpu> {
    (0..n.max(1))
        .map(|i| {
            let cfg = SimConfig { name: format!("Simulated GPU {i}"), ..SimConfig::default() };
            let gpu = SimulatedGpu::with_id(cfg, &format!("sim:{i}")).real_time();
            gpu.set_load(load);
            gpu.with_faults(|f| {
                f.ignore_power_writes = ignore_writes;
                f.ignore_offset_writes = ignore_writes;
            });
            gpu
        })
        .collect()
}

/// Open real hardware backends, or `simulate` simulated GPUs instead.
pub fn open_all(simulate: Option<u32>, sim_load: f32) -> Opened {
    open_with(simulate, sim_load, false)
}

/// [`open_all`], with simulated GPUs that ignore power and offset writes when `sim_ignore_writes`.
pub fn open_with(simulate: Option<u32>, sim_load: f32, sim_ignore_writes: bool) -> Opened {
    let mut out = Opened::default();
    if let Some(n) = simulate {
        let gpus = simulated(n, sim_load, sim_ignore_writes);
        out.add("simulated", Ok(Box::new(SimBackend::new(gpus))));
        return out;
    }
    for (name, open) in HARDWARE {
        out.add(name, open());
    }
    out
}

/// Shared with the recorder so it can time opening a runtime separately from enumeration.
pub type OpenBackend = fn() -> Result<Box<dyn Backend>, BackendError>;
pub const HARDWARE: &[(&str, OpenBackend)] = &[
    ("nvidia-nvml", || Ok(Box::new(sol_nvidia::NvidiaBackend::open()?))),
    ("amd-adlx", sol_amd::open),
    ("intel-igcl", sol_intel::open),
];

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use sol_core::sim::SimulatedGpu;

    fn status_of(result: Result<Box<dyn Backend>, BackendError>) -> (BackendState, Opened) {
        let mut out = Opened::default();
        out.add("test", result);
        (out.statuses[0].status, out)
    }

    #[test]
    fn a_driver_that_is_still_loading_is_not_ready_and_worth_retrying() {
        let (state, out) = status_of(Err(BackendError::NotReady("driver not loaded".into())));
        assert_eq!(state, BackendState::NotReady);
        assert!(out.worth_retrying());
    }

    #[test]
    fn a_runtime_that_sees_no_gpu_yet_is_not_ready() {
        let (state, out) = status_of(Ok(Box::new(SimBackend::new(Vec::new()))));
        assert_eq!(state, BackendState::NotReady);
        assert!(out.worth_retrying());
    }

    #[test]
    fn a_missing_runtime_is_not_retried() {
        let (state, out) = status_of(Err(BackendError::NotPresent("no nvml.dll".into())));
        assert_eq!(state, BackendState::NotPresent);
        assert!(!out.worth_retrying());
    }

    #[test]
    fn simulated_gpus_that_ignore_writes_keep_their_power_limit_and_offsets() {
        use sol_core::device::ClockDomain;
        use sol_core::units::{MhzOffset, Milliwatts};
        let mut gpu = simulated(1, 0.0, true).remove(0);
        let before = gpu.tuning_state().unwrap();
        gpu.set_power_limit(Milliwatts(250_000)).unwrap();
        gpu.set_clock_offset(ClockDomain::Core, MhzOffset(100)).unwrap();
        assert_eq!(gpu.tuning_state().unwrap(), before);

        let mut honest = simulated(1, 0.0, false).remove(0);
        honest.set_clock_offset(ClockDomain::Core, MhzOffset(100)).unwrap();
        assert_eq!(honest.tuning_state().unwrap().core_offset, Some(MhzOffset(100)));
    }

    #[test]
    fn found_devices_are_ok() {
        let gpu = SimulatedGpu::new(SimConfig::default());
        let (state, out) = status_of(Ok(Box::new(SimBackend::new(vec![gpu]))));
        assert_eq!(state, BackendState::Ok);
        assert_eq!(out.devices.len(), 1);
    }
}

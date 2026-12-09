//! What both GUI-core test files share: the real `Service` on simulated GPUs, and a connector that
//! reaches it over in-memory duplex streams served by `sol-ipc`'s `serve_connection` (the pipe's
//! framing, with no pipe). No hardware.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use sol_core::backend::GpuDevice;
use sol_core::compat::CompatMatrix;
use sol_core::sim::{SimConfig, SimulatedGpu};
use sol_core::tuner::SafetyPolicy;
use sol_gui::{Connector, GuiCore, Unreachable};
use sol_ipc::framing::{Handler, serve_connection};
use sol_service::{Service, ServiceOptions};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::DuplexStream;
use tokio::task::JoinHandle;

pub const SEC: Duration = Duration::from_secs(1);

/// The service's options in these tests: unverified writes allowed, unless a test says otherwise,
/// and a stability window long enough that the crash guard never disarms by itself.
pub fn options(dir: &Path) -> ServiceOptions {
    ServiceOptions {
        state_dir: dir.to_path_buf(),
        policy: SafetyPolicy { allow_unverified: true, ..SafetyPolicy::default() },
        startup_profile: None,
        stability_window: Duration::from_secs(3600),
        config_rejected: None,
    }
}

/// The service a GUI talks to, and the simulated GPUs it owns.
pub struct Running {
    pub service: Arc<Mutex<Service>>,
    pub gpus: Vec<SimulatedGpu>,
}

impl Running {
    pub fn with(service: Service, gpus: Vec<SimulatedGpu>) -> Self {
        Running { service: Arc::new(Mutex::new(service)), gpus }
    }

    /// `gpus` simulated GPUs, `sim:0` upwards, under [`options`].
    pub fn new(dir: &Path, gpus: usize) -> Self {
        Running::with_policy(dir, gpus, options(dir).policy, CompatMatrix::default())
    }

    /// `gpus` simulated GPUs, `sim:0` upwards, under `policy` and `matrix`.
    pub fn with_policy(dir: &Path, gpus: usize, policy: SafetyPolicy, matrix: CompatMatrix) -> Self {
        let gpus: Vec<_> = (0..gpus).map(|i| sim(&format!("sim:{i}"))).collect();
        let devices = gpus.iter().map(|g| Box::new(g.clone()) as Box<dyn GpuDevice>).collect();
        let opts = ServiceOptions { policy, ..options(dir) };
        Running::with(Service::with_devices(devices, opts, matrix), gpus)
    }

    /// Advance the simulation and the service together.
    pub fn run(&self, secs: u32) {
        for _ in 0..secs {
            for g in &self.gpus {
                g.step(SEC);
            }
            self.service.lock().unwrap().tick(SEC);
        }
    }

    pub fn handler(&self) -> Handler {
        let svc = Arc::clone(&self.service);
        Arc::new(move |req| svc.lock().unwrap().handle(req))
    }
}

/// Reaches a handler over a fresh duplex stream per connection, the way the pipe gives each
/// client its own instance. It can be taken down, which ends every open connection.
#[derive(Clone)]
pub struct Duplex {
    handler: Handler,
    down: Arc<Mutex<Option<Unreachable>>>,
    connections: Arc<Mutex<Vec<JoinHandle<std::io::Result<()>>>>>,
}

impl Duplex {
    pub fn to(handler: Handler) -> Self {
        Duplex { handler, down: Arc::default(), connections: Arc::default() }
    }

    /// Nothing answers any more, for `why`: every open connection ends and new ones fail.
    pub fn take_down(&self, why: Unreachable) {
        *self.down.lock().unwrap() = Some(why);
        for c in self.connections.lock().unwrap().drain(..) {
            c.abort();
        }
    }

    pub fn bring_up(&self) {
        *self.down.lock().unwrap() = None;
    }
}

impl Connector for Duplex {
    type Stream = DuplexStream;

    async fn connect(&self) -> Result<DuplexStream, Unreachable> {
        if let Some(why) = self.down.lock().unwrap().clone() {
            return Err(why);
        }
        let (client, server) = tokio::io::duplex(256 * 1024);
        let served = tokio::spawn(serve_connection(server, Arc::clone(&self.handler)));
        self.connections.lock().unwrap().push(served);
        Ok(client)
    }
}

/// A GUI core connected to `running`, keeping its profiles in `profiles`, and the link to take
/// the service down with.
pub fn gui_with_profiles(running: &Running, profiles: &Path) -> (GuiCore<Duplex>, Duplex) {
    let link = Duplex::to(running.handler());
    (GuiCore::new(link.clone(), profiles.to_path_buf()), link)
}

pub fn sim(id: &str) -> SimulatedGpu {
    SimulatedGpu::with_id(SimConfig::default(), id)
}

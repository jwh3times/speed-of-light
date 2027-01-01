//! What the GUI-core test files share: the real `Service` on simulated GPUs, a connector that
//! reaches it over in-memory duplex streams served by `sol-ipc`'s `serve_connection` (the pipe's
//! framing, with no pipe), and a fake per-OS module. No hardware.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use sol_core::backend::GpuDevice;
use sol_core::compat::CompatMatrix;
use sol_core::sim::{SimConfig, SimulatedGpu};
use sol_core::tuner::SafetyPolicy;
use sol_gui::{Connector, GuiCore, NotRun, Platform, Unreachable};
use sol_ipc::framing::{Handler, serve_connection};
use sol_service::{Service, ServiceOptions};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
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
        policy_inputs: sol_service::config::ConfigOrigin::Installed.into(),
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
/// the service down with. Its per-OS module is a [`FakePlatform`] nobody looks at.
pub fn gui_with_profiles(running: &Running, profiles: &Path) -> (GuiCore<Duplex>, Duplex) {
    gui_with_platform(running, profiles, Arc::new(FakePlatform::default()))
}

/// As [`gui_with_profiles`], with a per-OS module the test can look at.
pub fn gui_with_platform(
    running: &Running,
    profiles: &Path,
    platform: Arc<FakePlatform>,
) -> (GuiCore<Duplex>, Duplex) {
    let link = Duplex::to(running.handler());
    (GuiCore::new(link.clone(), profiles.to_path_buf(), platform), link)
}

/// Where the fake says the installed service binary is.
pub const INSTALLED_SERVICE: &str = r"C:\Program Files\SpeedOfLight\sol-service.exe";
/// Where the fake says the service binary shipped beside the GUI is.
pub const BUNDLED_SERVICE: &str = r"D:\Downloads\speed-of-light\sol-service.exe";

/// One elevated command the GUI asked the per-OS module to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    pub program: PathBuf,
    pub args: Vec<String>,
}

/// A per-OS module that runs nothing: it records each elevated command and answers with the
/// outcomes a test queued (exit code 0 when none is queued), and keeps the autostart entry in
/// memory, off to begin with. Its process list and installed startup profile are what a test
/// puts there.
#[derive(Debug, Default)]
pub struct FakePlatform {
    ran: Mutex<Vec<Ran>>,
    outcomes: Mutex<VecDeque<Result<i32, NotRun>>>,
    autostart: Mutex<bool>,
    processes: Mutex<Vec<String>>,
    startup_copy: Mutex<Option<String>>,
}

impl FakePlatform {
    /// `exe` starts running.
    pub fn launch(&self, exe: &str) {
        self.processes.lock().unwrap().push(exe.into());
    }

    /// Every process running `exe` exits.
    pub fn exit(&self, exe: &str) {
        self.processes.lock().unwrap().retain(|p| p != exe);
    }

    /// The installed service's stored startup profile reads as `text`.
    pub fn set_startup_copy(&self, text: Option<&str>) {
        *self.startup_copy.lock().unwrap() = text.map(Into::into);
    }

    pub fn ran(&self) -> Vec<Ran> {
        self.ran.lock().unwrap().clone()
    }

    /// The next elevated command ends this way.
    pub fn will(&self, outcome: Result<i32, NotRun>) {
        self.outcomes.lock().unwrap().push_back(outcome);
    }

    pub fn autostart_on(&self) -> bool {
        *self.autostart.lock().unwrap()
    }
}

impl Platform for FakePlatform {
    fn run_elevated(&self, program: &Path, args: &[String]) -> Result<i32, NotRun> {
        self.ran.lock().unwrap().push(Ran { program: program.to_path_buf(), args: args.to_vec() });
        self.outcomes.lock().unwrap().pop_front().unwrap_or(Ok(0))
    }

    fn autostart(&self) -> Result<bool, String> {
        Ok(self.autostart_on())
    }

    fn set_autostart(&self, on: bool) -> Result<(), String> {
        *self.autostart.lock().unwrap() = on;
        Ok(())
    }

    fn manual_command(&self, program: &Path, args: &[String]) -> String {
        format!("run `{} {}` as an administrator", program.display(), args.join(" "))
    }

    fn profile_folder(&self) -> Result<PathBuf, String> {
        Err("the tests give the core its profile folder themselves".into())
    }

    fn installed_service(&self) -> PathBuf {
        PathBuf::from(INSTALLED_SERVICE)
    }

    fn bundled_service(&self) -> Result<PathBuf, String> {
        Ok(PathBuf::from(BUNDLED_SERVICE))
    }

    fn running_executables(&self) -> Result<Vec<String>, String> {
        // Windows' system processes are always there.
        let mut all = vec!["System".to_string(), "explorer.exe".to_string()];
        all.extend(self.processes.lock().unwrap().iter().cloned());
        Ok(all)
    }

    fn installed_startup_profile(&self) -> Result<Option<String>, String> {
        Ok(self.startup_copy.lock().unwrap().clone())
    }
}

pub fn sim(id: &str) -> SimulatedGpu {
    SimulatedGpu::with_id(SimConfig::default(), id)
}

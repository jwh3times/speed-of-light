//! Run with cargo run -p sol-service --example frame_sim.
//! Virtual time, no host, no hardware and no production frame protocol.
mod client;
mod simulation;

fn main() -> anyhow::Result<()> {
    let mut service = simulation::Simulation::new()?;
    anyhow::ensure!(matches!(service.status(),sol_ipc::Response::Status{devices,..} if devices.is_empty()));
    client::demo(&mut service, &mut std::io::stdout().lock())?;
    Ok(())
}

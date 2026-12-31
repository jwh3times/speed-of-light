//! Run with cargo run -p sol-service --example frame_sim.
//! Virtual time, no host, no hardware and no production frame protocol.
mod client;
mod simulation;

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    let mut service = simulation::Simulation::new()?;
    anyhow::ensure!(matches!(service.status(),sol_ipc::Response::Status{devices,..} if devices.is_empty()));
    client::demo(&mut service, &mut std::io::stdout().lock())?;
    client::recovery_demo(&mut std::io::stdout().lock())?;
    shared_demo().await.map_err(|e| anyhow::anyhow!("simulation failed {e:?}"))
}

async fn shared_demo() -> Result<(), simulation::feeds::Error> {
    use simulation::{
        Change::Displayed,
        feeds::{Hub, Identity},
    };
    use std::time::Duration;
    let hub = Hub::default();
    let owner = Some(Identity { user: 1, session: 1 });
    let target = hub.launch(42, owner, || (0..).map(|n| (Duration::from_millis(n * 100), Displayed(1))));
    let mut locked = hub.subscribe(owner, target)?;
    let mut automatic = hub.subscribe(owner, target)?;
    hub.advance();
    println!("[simulated] automatic {:?}", automatic.read()?);
    automatic.pause(true)?;
    hub.advance();
    println!("[simulated] locked {}", String::from_utf8_lossy(&locked.read_line().await?));
    automatic.pause(false)?;
    hub.advance();
    println!("[simulated] resumed {:?}", automatic.read()?);
    locked.cancel();
    drop(automatic);
    hub.shutdown();
    Ok(())
}

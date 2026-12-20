//! Ctrl+C and Ctrl+Break for commands that must finish what they're doing before they stop.

use anyhow::{Context, Result};

/// Call `pressed` at each Ctrl+C or Ctrl+Break, which no longer end the process, until it
/// returns `false`. On Windows, listening starts before this returns, so a key pressed after it
/// is never missed; elsewhere it starts once the listener first runs. Closing the console or
/// ending the process still stops it at once.
pub fn on_stop_keys(mut pressed: impl FnMut() -> bool + Send + 'static) -> Result<()> {
    #[cfg(windows)]
    {
        use tokio::signal::windows::{ctrl_break, ctrl_c};
        let (mut c, mut b) =
            (ctrl_c().context("listening for Ctrl+C")?, ctrl_break().context("listening for Ctrl+Break")?);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = c.recv() => {}
                    _ = b.recv() => {}
                }
                if !pressed() {
                    break;
                }
            }
        });
    }
    #[cfg(not(windows))]
    tokio::spawn(async move { while tokio::signal::ctrl_c().await.is_ok() && pressed() {} });
    Ok(())
}

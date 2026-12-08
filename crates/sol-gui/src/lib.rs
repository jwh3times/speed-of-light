//! The GUI core: everything the tray client decides, with no window and no transport of its own.
//!
//! [`GuiCore`] owns the connection to the service (a `sol-ipc` [`Client`](sol_ipc::framing::Client)
//! over whatever stream a [`Connector`] opens), the 1 Hz `Status` poll and the latest snapshot,
//! and turns them into a [`View`] for the window and the tray. The Tauri commands in `main.rs` only
//! call it, and the frontend only presents what it returns: there are no rules in JavaScript
//! (ADR 0005). It is tested against the real `Service` on simulated GPUs over in-memory streams
//! (`tests/core.rs`).
//!
//! The GUI is a client like any other (ADR 0004): it reaches the service only through the
//! documented protocol, never runs a service of its own and never touches hardware.

mod connection;
mod core;
#[cfg(windows)]
pub mod pipe;
mod view;

pub use connection::{Connector, Unreachable};
pub use core::GuiCore;
pub use view::{
    BackendView, DeviceView, GuardView, NOT_AVAILABLE, Reading, ServiceView, StartupProfileView,
    StartupState, View,
};

/// How often the GUI asks for `Status`: from start to quit, window open or not. It feeds the
/// dashboard and the tray tooltip; nothing is streamed.
pub const POLL_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);

/// The GUI's version, the same as the release it shipped in.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

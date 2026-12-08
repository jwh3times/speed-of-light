//! How the GUI reaches the service, and what it tells the user when it can't.

use serde::Serialize;
use sol_service::registration::{DISPLAY_NAME, SERVICE_NAME};
use std::future::Future;
use tokio::io::{AsyncRead, AsyncWrite};

/// Opens a stream to the service. The named pipe on Windows ([`crate::pipe`]); an in-memory
/// stream in tests. When nothing answers, it says why in the terms the user can act on.
pub trait Connector: Send + Sync {
    type Stream: AsyncRead + AsyncWrite + Send + Unpin + 'static;

    fn connect(&self) -> impl Future<Output = Result<Self::Stream, Unreachable>> + Send;
}

/// Why the GUI can't use the service. While it holds, the GUI shows it with its fix and disables
/// every control.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Unreachable {
    /// The service isn't installed.
    NotInstalled,
    /// Installed, but stopped.
    Stopped,
    /// Installed and starting.
    Starting,
    /// Installed and stopping.
    Stopping,
    /// Running, but not answering on its pipe.
    NotAnswering { detail: String },
    /// Nothing serves a development pipe (`--pipe`): no console session runs on it.
    NoConsoleSession { pipe: String },
    /// The service speaks another protocol version than the GUI's (`PROTOCOL_VERSION`): they come
    /// from different releases. `service_said` is its reply to the handshake, as it sent it.
    ProtocolMismatch { service_said: String },
    /// Anything else, in the words of whatever failed.
    Other { detail: String },
}

impl Unreachable {
    /// What is wrong, in one sentence.
    pub fn title(&self) -> String {
        match self {
            Unreachable::NotInstalled => format!("The {DISPLAY_NAME} service isn't installed."),
            Unreachable::Stopped => format!("The {DISPLAY_NAME} service is installed but stopped."),
            Unreachable::Starting => format!("The {DISPLAY_NAME} service is starting."),
            Unreachable::Stopping => format!("The {DISPLAY_NAME} service is stopping."),
            Unreachable::NotAnswering { .. } => {
                format!("The {DISPLAY_NAME} service is running but isn't answering.")
            }
            Unreachable::NoConsoleSession { pipe } => format!("Nothing is serving {pipe}."),
            Unreachable::ProtocolMismatch { .. } => {
                "The service and this GUI come from different releases.".into()
            }
            Unreachable::Other { .. } => format!("Can't reach the {DISPLAY_NAME} service."),
        }
    }

    /// The exact fix, as text the user can follow or copy.
    pub fn fix(&self) -> String {
        const ELEVATED: &str = "from a terminal opened with \"Run as administrator\"";
        match self {
            Unreachable::NotInstalled => format!(
                "Install it: in the folder you unzipped, run `.\\sol-service.exe install` {ELEVATED}."
            ),
            Unreachable::Stopped => format!(
                "Start it: run `sc start {SERVICE_NAME}` {ELEVATED}, or start \"{DISPLAY_NAME}\" in the Services app."
            ),
            Unreachable::Starting => "Wait a few seconds: the GUI connects by itself.".into(),
            Unreachable::Stopping => {
                format!("Wait for it to stop, then start it again: run `sc start {SERVICE_NAME}` {ELEVATED}.")
            }
            Unreachable::NotAnswering { detail } => format!(
                "Restart it: run `sc stop {SERVICE_NAME}`, then `sc start {SERVICE_NAME}`, {ELEVATED}. ({detail})"
            ),
            Unreachable::NoConsoleSession { pipe } => {
                format!(
                    "Start a console session on it: `sol-service run --pipe {pipe}`, with `--simulate 2` for simulated GPUs."
                )
            }
            Unreachable::ProtocolMismatch { service_said } => format!(
                "Install the service from the same release as this GUI: in this release's folder, run `.\\sol-service.exe install` {ELEVATED}. (The service said: {service_said}.)"
            ),
            Unreachable::Other { detail } => {
                format!("Check that \"{DISPLAY_NAME}\" is running in the Services app. ({detail})")
            }
        }
    }
}

//! The Windows connector: the service's named pipe, and the Service Control Manager to say why it
//! doesn't answer.

use crate::connection::{Connector, Unreachable};
use sol_service::winsvc::{InstalledState, installed_state};
use tokio::net::windows::named_pipe::NamedPipeClient;

/// Reaches the service on a named pipe: the installed service's by default, or a console
/// session's (`--pipe`).
#[derive(Debug, Clone)]
pub struct PipeConnector {
    pipe: String,
}

impl PipeConnector {
    pub fn new(pipe: impl Into<String>) -> Self {
        PipeConnector { pipe: pipe.into() }
    }
}

impl Connector for PipeConnector {
    type Stream = NamedPipeClient;

    async fn connect(&self) -> Result<NamedPipeClient, Unreachable> {
        sol_ipc::pipe::open(&self.pipe).await.map_err(|e| {
            if e.kind() != std::io::ErrorKind::NotFound {
                return Unreachable::Other { detail: e.to_string() };
            }
            // Nothing serves the pipe. Only the default one is the installed service's; a
            // custom one is a console session's.
            if self.pipe != sol_ipc::PIPE_NAME {
                return Unreachable::NoConsoleSession { pipe: self.pipe.clone() };
            }
            match installed_state() {
                InstalledState::NotInstalled => Unreachable::NotInstalled,
                InstalledState::Stopped => Unreachable::Stopped,
                InstalledState::Starting => Unreachable::Starting,
                InstalledState::Stopping => Unreachable::Stopping,
                // Not the raw "cannot find the file" error, which reads like a missing file (#39).
                InstalledState::Running => {
                    Unreachable::NotAnswering { detail: format!("nothing serves {}", self.pipe) }
                }
                InstalledState::Unknown(why) => {
                    Unreachable::Other { detail: format!("couldn't ask Windows about the service: {why}") }
                }
            }
        })
    }
}

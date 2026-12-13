//! The Windows connector: the service's named pipe, and the Service Control Manager to say why it
//! doesn't answer.

use crate::connection::{Connector, Unreachable};
use sol_ipc::identity::PipeKind;
use sol_ipc::pipe::OpenError;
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
        sol_ipc::pipe::open(&self.pipe).await.map_err(|e| unreachable(&self.pipe, e, installed_state))
    }
}

/// Why `pipe` couldn't be used, in the user's terms. `installed` asks Windows about the service,
/// only when nothing serves its pipe.
fn unreachable(pipe: &str, e: OpenError, installed: impl FnOnce() -> InstalledState) -> Unreachable {
    let e = match e {
        OpenError::Io(e) => e,
        // Refused before anything was sent; nothing it says is shown.
        OpenError::Impostor(i) => return Unreachable::from(i),
        // Something answers, so none of the service's states explains it: say what happened.
        e @ OpenError::Unverified { .. } => return Unreachable::Other { detail: e.to_string() },
    };
    if e.kind() != std::io::ErrorKind::NotFound {
        return Unreachable::Other { detail: e.to_string() };
    }
    // Nothing serves the pipe. Only the default one is the installed service's; a custom one is a
    // console session's.
    if PipeKind::of(pipe) == PipeKind::Custom {
        return Unreachable::NoConsoleSession { pipe: pipe.to_string() };
    }
    match installed() {
        InstalledState::NotInstalled => Unreachable::NotInstalled,
        InstalledState::Stopped => Unreachable::Stopped,
        InstalledState::Starting => Unreachable::Starting,
        InstalledState::Stopping => Unreachable::Stopping,
        // Not the raw "cannot find the file" error, which reads like a missing file (#39).
        InstalledState::Running => Unreachable::NotAnswering { detail: format!("nothing serves {pipe}") },
        InstalledState::Unknown(why) => {
            Unreachable::Other { detail: format!("couldn't ask Windows about the service: {why}") }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::panic)]

    use super::*;
    use sol_ipc::identity::{Impostor, PipeKind};

    #[test]
    fn a_refused_server_is_shown_as_an_impostor_without_asking_windows_about_the_service() {
        let impostor = Impostor {
            pipe: sol_ipc::PIPE_NAME.into(),
            kind: PipeKind::Default,
            pid: Some(4321),
            account: r"DESKTOP\sam".into(),
        };
        let why = unreachable(sol_ipc::PIPE_NAME, OpenError::Impostor(impostor), || {
            panic!("the service's state is not why an impostor holds its pipe")
        });
        assert_eq!(
            why,
            Unreachable::Impostor {
                pipe: sol_ipc::PIPE_NAME.into(),
                pid: Some(4321),
                account: r"DESKTOP\sam".into()
            }
        );
    }

    #[test]
    fn a_server_that_couldnt_be_checked_is_shown_in_its_own_words_without_asking_windows_about_the_service() {
        let e = OpenError::Unverified {
            pipe: sol_ipc::PIPE_NAME.into(),
            source: std::io::Error::from_raw_os_error(5),
        };
        let why = unreachable(sol_ipc::PIPE_NAME, e, || {
            panic!("something answers, so the service's state doesn't explain it")
        });
        match why {
            Unreachable::Other { detail } => assert!(
                detail.starts_with(
                    r"couldn't check who serves \\.\pipe\speed-of-light, so nothing was sent to it: "
                ),
                "{detail}"
            ),
            other => panic!("expected the reason in its own words, got {other:?}"),
        }
    }

    #[test]
    fn nothing_on_the_default_pipe_is_explained_by_the_services_state() {
        let not_found = OpenError::Io(std::io::Error::from_raw_os_error(2));
        assert_eq!(
            unreachable(sol_ipc::PIPE_NAME, not_found, || InstalledState::Stopped),
            Unreachable::Stopped
        );
    }
}

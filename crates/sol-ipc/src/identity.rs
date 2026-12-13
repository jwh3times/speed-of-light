//! Who may serve the pipe (ADR 0006): the rule a client applies before it sends anything.
//!
//! A client reads the owner of the pipe it opened. On the default pipe the service is genuine only
//! if SYSTEM or Administrators owns it, which no non-administrator can arrange. A custom pipe (a
//! console session) may also be owned by the client's own user, who gains nothing by it. Anything
//! else is an **impostor**, and the client refuses it.

use crate::PIPE_NAME;

/// LocalSystem.
pub const SYSTEM_SID: &str = "S-1-5-18";
/// BUILTIN\Administrators.
pub const ADMINISTRATORS_SID: &str = "S-1-5-32-544";

/// Which pipe a client opened: the installed service's, or a console session's (`--pipe`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PipeKind {
    /// [`PIPE_NAME`], the installed service's pipe.
    Default,
    /// Any other name: a console session.
    Custom,
}

impl PipeKind {
    pub fn of(pipe: &str) -> PipeKind {
        if pipe == PIPE_NAME { PipeKind::Default } else { PipeKind::Custom }
    }
}

/// Whether a pipe owned by `owner` may be trusted by a client running as `client_user` (both SID
/// strings, `S-1-…`).
pub fn is_genuine(owner: &str, client_user: &str, kind: PipeKind) -> bool {
    owner == SYSTEM_SID || owner == ADMINISTRATORS_SID || (kind == PipeKind::Custom && owner == client_user)
}

/// A pipe the client refused: whoever serves it isn't trusted to be the service. The client sent
/// nothing to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Impostor {
    pub pipe: String,
    pub kind: PipeKind,
    /// The process serving the pipe, when Windows said.
    pub pid: Option<u32>,
    /// The account that owns the pipe (`DOMAIN\name`), or its SID when it has no name.
    pub account: String,
}

impl std::fmt::Display for Impostor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let process = match self.pid {
            Some(pid) => format!("the process serving it (PID {pid})"),
            None => "the process serving it".into(),
        };
        let trusted = match self.kind {
            PipeKind::Default => "SYSTEM or an administrator",
            PipeKind::Custom => "SYSTEM, an administrator or you",
        };
        write!(
            f,
            "refused {}: {process} runs as {}, not as {trusted}, so it isn't Speed of Light's service. Nothing was sent.",
            self.pipe, self.account
        )
    }
}

impl std::error::Error for Impostor {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_impostor_on_the_default_pipe_is_named_with_its_pid_and_account() {
        let impostor = Impostor {
            pipe: r"\\.\pipe\speed-of-light".into(),
            kind: PipeKind::Default,
            pid: Some(1234),
            account: r"DESKTOP\sam".into(),
        };
        assert_eq!(
            impostor.to_string(),
            r"refused \\.\pipe\speed-of-light: the process serving it (PID 1234) runs as DESKTOP\sam, not as SYSTEM or an administrator, so it isn't Speed of Light's service. Nothing was sent."
        );
    }

    #[test]
    fn an_impostor_on_a_custom_pipe_counts_the_client_among_who_may_serve_it() {
        let impostor = Impostor {
            pipe: r"\\.\pipe\sol-dev".into(),
            kind: PipeKind::Custom,
            pid: None,
            account: "S-1-5-21-1-2-3-1002".into(),
        };
        assert_eq!(
            impostor.to_string(),
            r"refused \\.\pipe\sol-dev: the process serving it runs as S-1-5-21-1-2-3-1002, not as SYSTEM, an administrator or you, so it isn't Speed of Light's service. Nothing was sent."
        );
    }

    const ME: &str = "S-1-5-21-1111111111-2222222222-3333333333-1001";
    const SOMEONE_ELSE: &str = "S-1-5-21-1111111111-2222222222-3333333333-1002";
    const LOCAL_SERVICE: &str = "S-1-5-19";
    const NETWORK_SERVICE: &str = "S-1-5-20";

    #[test]
    fn the_default_pipe_trusts_only_system_and_administrators() {
        assert!(is_genuine("S-1-5-18", ME, PipeKind::Default));
        assert!(is_genuine("S-1-5-32-544", ME, PipeKind::Default));

        // The client's own account could be any process the user runs, malware included.
        assert!(!is_genuine(ME, ME, PipeKind::Default));
        assert!(!is_genuine(SOMEONE_ELSE, ME, PipeKind::Default));
        // Low-privilege service accounts, though they run at System integrity.
        assert!(!is_genuine(LOCAL_SERVICE, ME, PipeKind::Default));
        assert!(!is_genuine(NETWORK_SERVICE, ME, PipeKind::Default));
    }

    #[test]
    fn a_custom_pipe_also_trusts_the_clients_own_user() {
        assert!(is_genuine("S-1-5-18", ME, PipeKind::Custom));
        assert!(is_genuine("S-1-5-32-544", ME, PipeKind::Custom));
        assert!(is_genuine(ME, ME, PipeKind::Custom));

        assert!(!is_genuine(SOMEONE_ELSE, ME, PipeKind::Custom));
        assert!(!is_genuine(LOCAL_SERVICE, ME, PipeKind::Custom));
        assert!(!is_genuine(NETWORK_SERVICE, ME, PipeKind::Custom));
    }

    #[test]
    fn only_the_default_name_is_the_default_pipe() {
        assert_eq!(PipeKind::of(r"\\.\pipe\speed-of-light"), PipeKind::Default);
        assert_eq!(PipeKind::of(r"\\.\pipe\sol-dev"), PipeKind::Custom);
        assert_eq!(PipeKind::of(r"\\.\pipe\speed-of-light-2"), PipeKind::Custom);
    }
}

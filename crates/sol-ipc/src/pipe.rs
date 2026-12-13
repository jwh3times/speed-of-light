//! Named-pipe transport (Windows).
//!
//! Access control: the pipe's DACL grants full access to SYSTEM and Administrators, and
//! read/write to *interactive* users, so the unelevated GUI or CLI of the person at the
//! keyboard can drive the elevated service. Network logons and services running as other
//! accounts can't connect, and remote clients are rejected outright.
//!
//! Server identity: before a client sends anything, [`open`] reads who owns the pipe and refuses an
//! impostor ([`crate::identity`], ADR 0006). It opens the pipe for identification only, so a server
//! can't act as the client. See SECURITY.md for the threat model and ADR 0006 for this check.

use crate::framing::{Client, Handler, serve_connection};
use crate::identity::{Impostor, PipeKind, is_genuine};
use std::ffi::c_void;
use std::io;
use std::os::windows::io::AsRawHandle;
use std::time::Duration;
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions};
use tokio::sync::watch;
use windows_sys::Win32::Foundation::{ERROR_PIPE_BUSY, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;

/// D:P = protected DACL. SY = LocalSystem, BA = Builtin Administrators, IU = Interactive Users.
const PIPE_DACL: &str = "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;IU)";

/// The pipe's security descriptor. A server that can own it as Administrators (elevated, or
/// SYSTEM) says so explicitly: left to the default, a local policy can make an elevated
/// administrator's objects their own, and clients would refuse the pipe (ADR 0006). Any other
/// server keeps the default owner, its own account, which only a custom pipe's clients accept.
fn server_sddl(owned_by_administrators: bool) -> String {
    if owned_by_administrators { format!("O:BA{PIPE_DACL}") } else { PIPE_DACL.to_string() }
}

fn create_server(name: &str, first: bool) -> io::Result<NamedPipeServer> {
    create_server_with(name, first, &server_sddl(win::owns_as_administrators()))
}

fn create_server_with(name: &str, first: bool, sddl: &str) -> io::Result<NamedPipeServer> {
    let sddl: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: `sddl` is NUL-terminated UTF-16 and `sd` is a valid out-pointer.
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd,
        bInheritHandle: 0,
    };
    // SAFETY: `sa` points at a valid SECURITY_ATTRIBUTES whose descriptor outlives this call.
    let result = unsafe {
        ServerOptions::new()
            // Fail if someone else already owns this name, rather than serving next to a squatter.
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(name, &mut sa as *mut SECURITY_ATTRIBUTES as *mut c_void)
    };
    // SAFETY: `sd` was allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
    unsafe { LocalFree(sd) };
    result
}

/// Accept connections until `shutdown` flips to `true`.
pub async fn serve(name: &str, handler: Handler, mut shutdown: watch::Receiver<bool>) -> io::Result<()> {
    let mut server = create_server(name, true)?;
    loop {
        tokio::select! {
            r = server.connect() => r?,
            _ = shutdown.changed() => return Ok(()),
        }
        let connected = std::mem::replace(&mut server, create_server(name, false)?);
        let h = handler.clone();
        tokio::spawn(async move {
            if let Err(e) = serve_connection(connected, h).await {
                tracing::debug!(error = %e, "client connection ended with an error");
            }
        });
    }
}

/// Why a client couldn't open the pipe.
#[derive(Debug)]
pub enum OpenError {
    /// Opening it failed: nothing serves it (`NotFound`), every instance stayed busy, or access was
    /// denied.
    Io(io::Error),
    /// It opened, but who serves it couldn't be checked, so it isn't trusted. Nothing was sent.
    Unverified { pipe: String, source: io::Error },
    /// Something serves it that isn't trusted to be the service. Nothing was sent to it.
    Impostor(Impostor),
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OpenError::Io(e) => e.fmt(f),
            OpenError::Unverified { pipe, source } => {
                write!(f, "couldn't check who serves {pipe}, so nothing was sent to it: {source}")
            }
            OpenError::Impostor(i) => i.fmt(f),
        }
    }
}

impl std::error::Error for OpenError {}

impl From<io::Error> for OpenError {
    fn from(e: io::Error) -> Self {
        OpenError::Io(e)
    }
}

/// Connect to the service, waiting briefly if every pipe instance is busy. Refuses an impostor
/// before anything is sent.
pub async fn connect(name: &str) -> Result<Client<NamedPipeClient>, OpenError> {
    open(name).await.map(Client::new)
}

/// Open the pipe, waiting briefly if every instance is busy, and refuse an impostor before anything
/// is sent: the stream [`connect`] wraps, for a client that builds its own [`Client`].
pub async fn open(name: &str) -> Result<NamedPipeClient, OpenError> {
    open_as(name, PipeKind::of(name)).await
}

/// [`open`], judging the pipe as `kind` whatever its name: tests can't use the default name.
async fn open_as(name: &str, kind: PipeKind) -> Result<NamedPipeClient, OpenError> {
    let client = open_stream(name).await?;
    check_server(&client, name, kind)?;
    Ok(client)
}

/// Is whoever serves `client` trusted to be the service? Read through the client's own handle, the
/// one the session then uses, so nothing can swap the server between the check and the use.
fn check_server(client: &NamedPipeClient, name: &str, kind: PipeKind) -> Result<(), OpenError> {
    let handle = client.as_raw_handle();
    let unverified = |source| OpenError::Unverified { pipe: name.to_string(), source };
    let owner = win::pipe_owner(handle).map_err(unverified)?;
    if is_genuine(&owner.sid, &win::current_user_sid().map_err(unverified)?, kind) {
        return Ok(());
    }
    Err(OpenError::Impostor(Impostor {
        pipe: name.to_string(),
        kind,
        pid: win::server_pid(handle),
        account: owner.account,
    }))
}

async fn open_stream(name: &str) -> io::Result<NamedPipeClient> {
    let mut waited = Duration::ZERO;
    loop {
        // Identification only: the server may learn who the client is, never act as it. An elevated
        // client must not lend its rights to whatever serves the pipe. Tokio's default today, but
        // set here so an upgrade can't change it.
        match ClientOptions::new().security_qos_flags(SECURITY_IDENTIFICATION).open(name) {
            Ok(c) => return Ok(c),
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) && waited < Duration::from_secs(2) => {
                tokio::time::sleep(Duration::from_millis(50)).await;
                waited += Duration::from_millis(50);
            }
            Err(e) => return Err(e),
        }
    }
}

mod win {
    use std::ffi::c_void;
    use std::io;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSidToSidW, GetSecurityInfo, SE_KERNEL_OBJECT,
    };
    use windows_sys::Win32::Security::{
        CheckTokenMembership, GetTokenInformation, LookupAccountSidW, OWNER_SECURITY_INFORMATION,
        PSECURITY_DESCRIPTOR, PSID, TOKEN_QUERY, TOKEN_USER, TokenUser,
    };
    use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    /// Frees a buffer the system allocated with `LocalAlloc` when dropped.
    struct LocalBox(*mut c_void);
    impl Drop for LocalBox {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: every `LocalBox` wraps a pointer the system allocated for us with
                // LocalAlloc (security descriptors, SIDs, SID strings), freed exactly once here.
                unsafe { LocalFree(self.0) };
            }
        }
    }

    /// Closes a handle we opened when dropped.
    struct Owned(HANDLE);
    impl Drop for Owned {
        fn drop(&mut self) {
            // SAFETY: every `Owned` wraps a handle we opened and close exactly once here.
            unsafe { CloseHandle(self.0) };
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn sid_string(sid: PSID) -> io::Result<String> {
        let mut s: *mut u16 = std::ptr::null_mut();
        // SAFETY: `sid` is a valid SID that outlives this call; `s` is a valid out-pointer, freed
        // by the `LocalBox`.
        if unsafe { ConvertSidToStringSidW(sid, &mut s) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let _free = LocalBox(s.cast());
        // SAFETY: the system returned a NUL-terminated UTF-16 string at `s`.
        let len = (0..).take_while(|&i| unsafe { *s.add(i) } != 0).count();
        // SAFETY: `len` u16s before the NUL were just read from the same buffer.
        Ok(String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(s, len) }))
    }

    /// The SID of the account this process runs as.
    pub(super) fn current_user_sid() -> io::Result<String> {
        let mut token: HANDLE = std::ptr::null_mut();
        // SAFETY: GetCurrentProcess returns a pseudo-handle; `token` is a valid out-pointer.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = Owned(token);
        let mut len = 0u32;
        // SAFETY: a size query: no buffer, `len` a valid out-pointer. It fails with
        // ERROR_INSUFFICIENT_BUFFER and sets `len`, which the next call checks.
        unsafe { GetTokenInformation(token.0, TokenUser, std::ptr::null_mut(), 0, &mut len) };
        // u64s, so the buffer is aligned for TOKEN_USER.
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        // SAFETY: `buf` holds at least `len` bytes, and `len` is a valid out-pointer.
        if unsafe { GetTokenInformation(token.0, TokenUser, buf.as_mut_ptr().cast(), len, &mut len) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the call filled `buf`, aligned for it, with a TOKEN_USER whose SID points into
        // `buf`, which outlives the read.
        let user = unsafe { buf.as_ptr().cast::<TOKEN_USER>().read() };
        sid_string(user.User.Sid)
    }

    /// Who owns a kernel object: its SID, and its account name for people (`DOMAIN\name`, or the
    /// SID again when it has none).
    pub(super) struct Owner {
        pub sid: String,
        pub account: String,
    }

    /// The owner of the pipe behind `handle`. A client may read it: the pipe's DACL grants
    /// interactive users generic read, which includes read-control.
    pub(super) fn pipe_owner(handle: HANDLE) -> io::Result<Owner> {
        let mut owner: PSID = std::ptr::null_mut();
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: `handle` is an open pipe handle; `owner` and `sd` are valid out-pointers, and
        // `owner` points into `sd`, which the `LocalBox` frees after we're done with it.
        let err = unsafe {
            GetSecurityInfo(
                handle,
                SE_KERNEL_OBJECT,
                OWNER_SECURITY_INFORMATION,
                &mut owner,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut sd,
            )
        };
        if err != 0 {
            return Err(io::Error::from_raw_os_error(err as i32));
        }
        let _free = LocalBox(sd);
        if owner.is_null() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "the pipe has no owner"));
        }
        let sid = sid_string(owner)?;
        let account = account_name(owner).unwrap_or_else(|| sid.clone());
        Ok(Owner { sid, account })
    }

    fn account_name(sid: PSID) -> Option<String> {
        let mut name = [0u16; 256];
        let mut name_len = name.len() as u32;
        let mut domain = [0u16; 256];
        let mut domain_len = domain.len() as u32;
        let mut sid_use = 0;
        // SAFETY: `sid` is valid; each buffer's length is passed with it, and every out-pointer is
        // valid. On success the lengths exclude the NUL.
        let ok = unsafe {
            LookupAccountSidW(
                std::ptr::null(),
                sid,
                name.as_mut_ptr(),
                &mut name_len,
                domain.as_mut_ptr(),
                &mut domain_len,
                &mut sid_use,
            )
        };
        if ok == 0 {
            return None;
        }
        let name = String::from_utf16_lossy(name.get(..name_len as usize)?);
        let domain = String::from_utf16_lossy(domain.get(..domain_len as usize)?);
        Some(if domain.is_empty() { name } else { format!(r"{domain}\{name}") })
    }

    /// The process serving the pipe behind `handle`, when Windows says.
    pub(super) fn server_pid(handle: HANDLE) -> Option<u32> {
        let mut pid = 0u32;
        // SAFETY: `handle` is an open pipe client handle and `pid` a valid out-pointer.
        (unsafe { GetNamedPipeServerProcessId(handle, &mut pid) } != 0).then_some(pid)
    }

    /// How far the server behind `server` may act as its connected client: it impersonates the
    /// client, reads the level from its thread's token, and reverts. The server must have read from
    /// the pipe first.
    #[cfg(test)]
    pub(super) fn client_impersonation_level(
        server: HANDLE,
    ) -> io::Result<windows_sys::Win32::Security::SECURITY_IMPERSONATION_LEVEL> {
        use windows_sys::Win32::Security::{RevertToSelf, TokenImpersonationLevel};
        use windows_sys::Win32::System::Pipes::ImpersonateNamedPipeClient;
        use windows_sys::Win32::System::Threading::{GetCurrentThread, OpenThreadToken};

        // SAFETY: `server` is a connected pipe server handle that has read from its client.
        if unsafe { ImpersonateNamedPipeClient(server) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut token: HANDLE = std::ptr::null_mut();
        // SAFETY: GetCurrentThread returns a pseudo-handle; `token` is a valid out-pointer. Opened
        // as self, since an identification-level token can't open itself.
        let opened = unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut token) };
        let error = io::Error::last_os_error();
        // SAFETY: undoes the impersonation above on this same thread.
        unsafe { RevertToSelf() };
        if opened == 0 {
            return Err(error);
        }
        let token = Owned(token);
        let mut level = 0;
        let mut len = 0u32;
        // SAFETY: `level` is a SECURITY_IMPERSONATION_LEVEL, the size passed; `len` is valid.
        let ok = unsafe {
            GetTokenInformation(
                token.0,
                TokenImpersonationLevel,
                (&mut level as *mut i32).cast(),
                std::mem::size_of::<i32>() as u32,
                &mut len,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(level)
    }

    /// Whether this process runs elevated, as Windows' own elevation flag says: the tests' independent
    /// check on [`owns_as_administrators`].
    #[cfg(test)]
    pub(super) fn is_elevated() -> bool {
        use windows_sys::Win32::Security::{TOKEN_ELEVATION, TokenElevation};
        let mut token: HANDLE = std::ptr::null_mut();
        // SAFETY: GetCurrentProcess returns a pseudo-handle; `token` is a valid out-pointer.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return false;
        }
        let token = Owned(token);
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut len = 0u32;
        // SAFETY: `elevation` is a TOKEN_ELEVATION, the size passed; `len` is a valid out-pointer.
        let ok = unsafe {
            GetTokenInformation(
                token.0,
                TokenElevation,
                (&mut elevation as *mut TOKEN_ELEVATION).cast(),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut len,
            )
        };
        ok != 0 && elevation.TokenIsElevated != 0
    }

    /// Whether this process can own objects as Administrators: true elevated and as SYSTEM, false
    /// for a standard user and for an administrator's filtered (unelevated) token.
    pub(super) fn owns_as_administrators() -> bool {
        let name = wide(crate::identity::ADMINISTRATORS_SID);
        let mut sid: PSID = std::ptr::null_mut();
        // SAFETY: `name` is NUL-terminated; `sid` is a valid out-pointer, freed by the `LocalBox`.
        if unsafe { ConvertStringSidToSidW(name.as_ptr(), &mut sid) } == 0 {
            return false;
        }
        let _free = LocalBox(sid);
        let mut member = 0;
        // SAFETY: a null token means this thread's own; `sid` is valid and `member` a valid
        // out-pointer. Membership counts only enabled groups, so a filtered token says no.
        unsafe { CheckTokenMembership(std::ptr::null_mut(), sid, &mut member) != 0 && member != 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{PROTOCOL_VERSION, Request, Response};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn an_elevated_server_owns_its_pipe_as_administrators_and_keeps_the_same_dacl() {
        assert_eq!(server_sddl(true), "O:BAD:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;IU)");
        assert_eq!(server_sddl(false), "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;IU)");
    }

    /// A server owned by this test's own account, whether or not the test runs elevated (CI does):
    /// an elevated server would otherwise own its pipe as Administrators.
    fn served_by_me(name: &str, requests: &Arc<AtomicUsize>) -> tokio::task::JoinHandle<io::Result<()>> {
        let me = win::current_user_sid().unwrap();
        let server = create_server_with(name, true, &format!("O:{me}{PIPE_DACL}")).unwrap();
        let requests = requests.clone();
        let handler: Handler = Arc::new(move |req| {
            requests.fetch_add(1, Ordering::SeqCst);
            match req {
                Request::Hello { protocol } => Response::Hello { protocol, service_version: "t".into() },
                _ => Response::Ok { message: String::new() },
            }
        });
        tokio::spawn(async move {
            server.connect().await?;
            serve_connection(server, handler).await
        })
    }

    #[tokio::test]
    async fn a_pipe_the_client_owns_is_refused_as_the_default_pipe_and_nothing_reaches_it() {
        let name = format!(r"\\.\pipe\speed-of-light-test-impostor-{}", std::process::id());
        let requests = Arc::new(AtomicUsize::new(0));
        let served = served_by_me(&name, &requests);

        match open_as(&name, PipeKind::Default).await {
            Err(OpenError::Impostor(impostor)) => {
                assert_eq!(impostor.pipe, name);
                assert_eq!(impostor.kind, PipeKind::Default);
                assert_eq!(impostor.pid, Some(std::process::id()));
                let me = format!(
                    r"{}\{}",
                    std::env::var("USERDOMAIN").unwrap(),
                    std::env::var("USERNAME").unwrap()
                );
                assert!(impostor.account.eq_ignore_ascii_case(&me), "{} is not {me}", impostor.account);
            }
            other => panic!("expected an impostor, got {other:?}"),
        }

        // The client hung up without a byte: the connection ends with nothing handled.
        let _ = served.await.unwrap();
        assert_eq!(requests.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_pipe_the_client_owns_is_trusted_as_a_custom_pipe() {
        let name = format!(r"\\.\pipe\speed-of-light-test-mine-{}", std::process::id());
        let requests = Arc::new(AtomicUsize::new(0));
        let served = served_by_me(&name, &requests);

        let mut client = Client::new(open_as(&name, PipeKind::Custom).await.unwrap());
        let r = client.call(&Request::Hello { protocol: PROTOCOL_VERSION }).await.unwrap();
        assert!(matches!(r, Response::Hello { .. }));
        drop(client);
        served.await.unwrap().unwrap();
        assert_eq!(requests.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_server_owns_its_pipe_as_administrators_exactly_when_it_runs_elevated() {
        let name = format!(r"\\.\pipe\speed-of-light-test-owner-{}", std::process::id());
        let _server = create_server(&name, true).unwrap();
        let client = open_stream(&name).await.unwrap();

        let owner = win::pipe_owner(client.as_raw_handle()).unwrap();
        // Elevated as in CI, or unelevated as on a developer's machine: the test holds either way.
        let expected = if win::is_elevated() {
            crate::identity::ADMINISTRATORS_SID.into()
        } else {
            win::current_user_sid().unwrap()
        };
        assert_eq!(owner.sid, expected);
    }

    #[tokio::test]
    async fn a_server_can_identify_its_client_but_never_act_as_it() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use windows_sys::Win32::Security::SecurityIdentification;

        let name = format!(r"\\.\pipe\speed-of-light-test-qos-{}", std::process::id());
        let mut server = create_server(&name, true).unwrap();
        let mut client = open(&name).await.unwrap();
        server.connect().await.unwrap();
        // A server can impersonate its client only once it has read from the pipe.
        client.write_all(b"x").await.unwrap();
        server.read_exact(&mut [0u8; 1]).await.unwrap();

        let level = win::client_impersonation_level(server.as_raw_handle()).unwrap();
        assert_eq!(level, SecurityIdentification);
    }

    #[tokio::test]
    async fn round_trip_over_a_real_pipe_and_refuses_a_second_server() {
        let name = format!(r"\\.\pipe\speed-of-light-test-{}", std::process::id());
        let handler: Handler = Arc::new(|req| match req {
            Request::Hello { protocol } => Response::Hello { protocol, service_version: "t".into() },
            _ => Response::Ok { message: String::new() },
        });
        let (tx, rx) = watch::channel(false);
        let server = tokio::spawn({
            let name = name.clone();
            async move { serve(&name, handler, rx).await }
        });
        // Wait for the server to create the pipe.
        let mut client = loop {
            match connect(&name).await {
                Ok(c) => break c,
                Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        };
        let r = client.call(&Request::Hello { protocol: PROTOCOL_VERSION }).await.unwrap();
        assert!(matches!(r, Response::Hello { .. }));

        // A second "first instance" on the same name must fail: no squatting.
        assert!(create_server(&name, true).is_err());

        // Several clients can be connected at once.
        let mut second = connect(&name).await.unwrap();
        assert!(matches!(second.call(&Request::Status).await.unwrap(), Response::Ok { .. }));

        tx.send(true).unwrap();
        server.await.unwrap().unwrap();
    }
}

//! The Windows per-OS module: UAC for the elevated commands, the per-user `Run` key for
//! autostart, `%APPDATA%` for the profile folder, Windows command lines, and for the app rules a
//! process snapshot and the installed startup profile's copy.

use crate::platform::{NotRun, Platform};
use sol_service::registration::{EXE_NAME, STARTUP_PROFILE_FILE, install_dir, state_dir};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Where Windows starts a user's programs at login, for that user only.
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// The GUI's value under [`RUN_KEY`].
const RUN_VALUE: &str = "SpeedOfLight";
/// What autostart passes the GUI: start in the tray, with no window.
pub const BACKGROUND_FLAG: &str = "--background";
/// How long an elevated command may run before the GUI stops waiting for it. `install` waits up to
/// 30 s for the service to start; nothing it runs should come near this.
const ELEVATED_WAIT: Duration = Duration::from_secs(5 * 60);

#[derive(Debug, Clone, Default)]
pub struct WindowsPlatform;

/// `s` as NUL-terminated UTF-16, for a Win32 call.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wide_path(p: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    p.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
}

fn win32_error(code: u32) -> String {
    std::io::Error::from_raw_os_error(code as i32).to_string()
}

impl WindowsPlatform {
    /// What the `Run` value holds: this executable, started in the background.
    fn autostart_command() -> Result<String, String> {
        let exe = std::env::current_exe().map_err(|e| format!("Can't find sol-gui.exe: {e}"))?;
        Ok(command_line(&[exe.to_string_lossy().into_owned(), BACKGROUND_FLAG.into()]))
    }

    /// What the `Run` value holds, or `None` when there is none.
    fn autostart_value() -> Result<Option<String>, String> {
        use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
        use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
        let (key, value) = (wide(RUN_KEY), wide(RUN_VALUE));
        let read = |data: *mut u16, size: &mut u32| {
            // SAFETY: the key and value names are NUL-terminated UTF-16 that outlive the call.
            // `data` is null, when it only reports the size into `size`, or points to `size`
            // writable bytes.
            unsafe {
                RegGetValueW(
                    HKEY_CURRENT_USER,
                    key.as_ptr(),
                    value.as_ptr(),
                    RRF_RT_REG_SZ,
                    std::ptr::null_mut(),
                    data.cast(),
                    size,
                )
            }
        };
        let mut size = 0u32;
        match read(std::ptr::null_mut(), &mut size) {
            ERROR_SUCCESS => {}
            ERROR_FILE_NOT_FOUND => return Ok(None),
            other => return Err(format!("Can't read whether it starts at login: {}", win32_error(other))),
        }
        let mut data = vec![0u16; (size as usize).div_ceil(2)];
        let mut size =
            u32::try_from(data.len() * 2).map_err(|_| "Its entry is too long to read.".to_string())?;
        match read(data.as_mut_ptr(), &mut size) {
            ERROR_SUCCESS => {}
            ERROR_FILE_NOT_FOUND => return Ok(None),
            other => return Err(format!("Can't read whether it starts at login: {}", win32_error(other))),
        }
        let text = String::from_utf16_lossy(&data);
        Ok(Some(text.trim_end_matches('\0').to_string()))
    }
}

impl Platform for WindowsPlatform {
    fn run_elevated(&self, program: &Path, args: &[String]) -> Result<i32, NotRun> {
        use windows_sys::Win32::Foundation::{
            CloseHandle, ERROR_CANCELLED, GetLastError, WAIT_OBJECT_0, WAIT_TIMEOUT,
        };
        use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
        use windows_sys::Win32::UI::Shell::{
            SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
            ShellExecuteExW,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

        let (verb, file, params) = (wide("runas"), wide_path(program), wide(&command_line(args)));
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
            lpVerb: verb.as_ptr(),
            lpFile: file.as_ptr(),
            lpParameters: params.as_ptr(),
            // A console command: its window would only flash.
            nShow: SW_HIDE,
            ..Default::default()
        };
        // SAFETY: `info` is a SHELLEXECUTEINFOW whose size is in cbSize, and its strings are
        // NUL-terminated UTF-16 that outlive the call.
        if unsafe { ShellExecuteExW(&mut info) } == 0 {
            // SAFETY: no other call since the one that failed.
            let error = unsafe { GetLastError() };
            return Err(if error == ERROR_CANCELLED {
                NotRun::Declined
            } else {
                NotRun::Failed(win32_error(error))
            });
        }
        let process = info.hProcess;
        if process.is_null() {
            return Err(NotRun::Failed("Windows started no process to wait for".into()));
        }
        let mut code = 0u32;
        let wait_ms = u32::try_from(ELEVATED_WAIT.as_millis()).unwrap_or(u32::MAX);
        // SAFETY: `process` is the handle SEE_MASK_NOCLOSEPROCESS gave us; it is waited on, read
        // and closed once, here.
        let (waited, read) = unsafe {
            let waited = WaitForSingleObject(process, wait_ms);
            let read = GetExitCodeProcess(process, &mut code);
            CloseHandle(process);
            (waited, read)
        };
        if waited == WAIT_TIMEOUT {
            // So a command that hangs doesn't hold every later prompt up.
            return Err(NotRun::Failed(format!(
                "it was still running after {} minutes, so the GUI stopped waiting for it",
                ELEVATED_WAIT.as_secs() / 60
            )));
        }
        if waited != WAIT_OBJECT_0 || read == 0 {
            return Err(NotRun::Failed("couldn't read how it ended".into()));
        }
        // An exit code is a u32 on Windows; a process's main returning -1 reads as u32::MAX.
        Ok(code as i32)
    }

    /// On only when the entry starts this copy of the GUI: one left by a copy that moved or was
    /// deleted starts nothing, and says so.
    fn autostart(&self) -> Result<bool, String> {
        let Some(entry) = Self::autostart_value()? else { return Ok(false) };
        if entry.eq_ignore_ascii_case(&Self::autostart_command()?) {
            return Ok(true);
        }
        Err(format!(
            "At login, Windows starts {entry}, not this copy of the GUI. Turn this on to start this one instead."
        ))
    }

    fn manual_command(&self, program: &Path, args: &[String]) -> String {
        let mut all = vec![program.to_string_lossy().into_owned()];
        all.extend(args.iter().cloned());
        format!("run `{}` from a terminal opened with \"Run as administrator\"", command_line(&all))
    }

    fn set_autostart(&self, on: bool) -> Result<(), String> {
        use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
        use windows_sys::Win32::System::Registry::{
            HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegSetKeyValueW,
        };
        let (key, value) = (wide(RUN_KEY), wide(RUN_VALUE));
        let status = if on {
            let data = wide(&Self::autostart_command()?);
            let bytes = u32::try_from(data.len() * 2)
                .map_err(|_| "the path to sol-gui.exe is too long".to_string())?;
            // SAFETY: the names are NUL-terminated UTF-16; `data` is `bytes` bytes of
            // NUL-terminated UTF-16, as REG_SZ requires, and outlives the call.
            unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    key.as_ptr(),
                    value.as_ptr(),
                    REG_SZ,
                    data.as_ptr().cast(),
                    bytes,
                )
            }
        } else {
            // SAFETY: the names are NUL-terminated UTF-16 that outlive the call.
            match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr()) } {
                // Already off.
                ERROR_FILE_NOT_FOUND => ERROR_SUCCESS,
                other => other,
            }
        };
        match status {
            ERROR_SUCCESS => Ok(()),
            other => Err(format!("Windows wouldn't change it: {}", win32_error(other))),
        }
    }

    fn profile_folder(&self) -> Result<PathBuf, String> {
        let appdata = std::env::var_os("APPDATA")
            .ok_or("APPDATA isn't set, so the GUI can't find your profile folder.")?;
        Ok(PathBuf::from(appdata).join("SpeedOfLight").join("profiles"))
    }

    fn installed_service(&self) -> PathBuf {
        let program_files = std::env::var_os("ProgramFiles")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
        install_dir(&program_files).join(EXE_NAME)
    }

    fn bundled_service(&self) -> Result<PathBuf, String> {
        let exe = std::env::current_exe().map_err(|e| format!("Can't find sol-gui.exe: {e}"))?;
        let beside = exe.with_file_name(EXE_NAME);
        if !beside.is_file() {
            return Err(format!(
                "There's no {EXE_NAME} beside the GUI, in {}: install the service from the folder you unzipped the release into.",
                exe.parent().map_or_else(String::new, |d| d.display().to_string())
            ));
        }
        Ok(beside)
    }

    fn running_executables(&self) -> Result<Vec<String>, String> {
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
        };
        // SAFETY: no pointers in; the snapshot handle is closed below.
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(format!("Windows wouldn't list the processes: {}", std::io::Error::last_os_error()));
        }
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut names = Vec::new();
        // SAFETY: `snapshot` is a valid process snapshot, and `entry` a PROCESSENTRY32W whose dwSize
        // is set, as both calls require; each fills `entry` in place.
        let mut more = unsafe { Process32FirstW(snapshot, &mut entry) } != 0;
        while more {
            let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            names.push(String::from_utf16_lossy(&entry.szExeFile[..len]));
            // SAFETY: as above.
            more = unsafe { Process32NextW(snapshot, &mut entry) } != 0;
        }
        // SAFETY: `snapshot` came from CreateToolhelp32Snapshot and is closed once.
        unsafe { CloseHandle(snapshot) };
        Ok(names)
    }

    fn installed_startup_profile(&self) -> Result<Option<String>, String> {
        let program_data = std::env::var_os("ProgramData")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
        let path = state_dir(&program_data).join(STARTUP_PROFILE_FILE);
        match std::fs::read_to_string(&path) {
            Ok(text) => Ok(Some(text)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("Can't read {}: {e}", path.display())),
        }
    }
}

/// `args` as one Windows command line, each argument quoted so that the program's parser
/// (`CommandLineToArgvW`, and Rust's) reads back exactly the arguments given: a profile folder
/// under a user name with a space in it stays one argument.
pub fn command_line(args: &[String]) -> String {
    args.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ")
}

fn quote(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '\u{b}', '"']) {
        return arg.to_string();
    }
    let mut out = String::from('"');
    let mut backslashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                // Each backslash before a quote is doubled, and the quote itself escaped.
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    // Backslashes before the closing quote are doubled, so it stays a closing quote.
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(args: &[&str]) -> String {
        command_line(&args.iter().map(|a| (*a).to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_failed_command_is_given_back_as_the_user_would_type_it_as_an_administrator() {
        let program = Path::new(r"C:\Program Files\SpeedOfLight\sol-service.exe");
        let args = ["set-startup-profile".to_string(), r"C:\Users\A User\quiet.toml".to_string()];

        assert_eq!(
            WindowsPlatform.manual_command(program, &args),
            r#"run `"C:\Program Files\SpeedOfLight\sol-service.exe" set-startup-profile "C:\Users\A User\quiet.toml"` from a terminal opened with "Run as administrator""#
        );
    }

    #[test]
    fn plain_arguments_are_left_as_they_are() {
        assert_eq!(line(&["set-startup-profile", "--clear"]), "set-startup-profile --clear");
    }

    #[test]
    fn an_argument_with_a_space_is_quoted_as_one() {
        assert_eq!(
            line(&[
                "set-startup-profile",
                r"C:\Users\Ann Lee\AppData\Roaming\SpeedOfLight\profiles\quiet.toml"
            ]),
            r#"set-startup-profile "C:\Users\Ann Lee\AppData\Roaming\SpeedOfLight\profiles\quiet.toml""#
        );
    }

    #[test]
    fn quotes_and_the_backslashes_before_them_are_escaped() {
        assert_eq!(line(&[r#"a "b""#]), r#""a \"b\"""#);
        assert_eq!(line(&[r"C:\a b\"]), r#""C:\a b\\""#);
        assert_eq!(line(&[r#"x\"y"#]), r#""x\\\"y""#);
        assert_eq!(line(&[""]), r#""""#);
    }
}

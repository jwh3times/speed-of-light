//! The per-OS module: what differs between operating systems, behind one trait, so the GUI core
//! stays portable and its tests can stand a fake in. Only Windows has an implementation for now
//! ([`crate::windows::WindowsPlatform`]); Linux arrives with #60.

use std::path::{Path, PathBuf};

/// What the GUI needs from the operating system.
pub trait Platform: Send + Sync {
    /// Run `program` with `args` as an administrator, asking the user first (UAC on Windows), and
    /// wait for it to end. `Ok` holds its exit code. It blocks: the core calls it off the async
    /// runtime's threads, and never while it holds anything the poll needs.
    fn run_elevated(&self, program: &Path, args: &[String]) -> Result<i32, NotRun>;

    /// How the user can run `program` with `args` as an administrator themselves, to see what it
    /// says: a sentence after "To see why, ", with the command in backticks.
    fn manual_command(&self, program: &Path, args: &[String]) -> String;

    /// Whether the GUI starts when the user logs in. It never does unless they turned it on. An
    /// error is a sentence the window shows beside the toggle.
    fn autostart(&self) -> Result<bool, String>;

    /// Turn starting at login on or off, for this user only.
    fn set_autostart(&self, on: bool) -> Result<(), String>;

    /// The user's profile folder (`%APPDATA%\SpeedOfLight\profiles\` on Windows).
    fn profile_folder(&self) -> Result<PathBuf, String>;

    /// The installed service's binary, which *Use at startup* and *Clear* run. It is the
    /// administrator-only copy `install` makes, never one the user could have replaced.
    fn installed_service(&self) -> PathBuf;

    /// The service binary shipped beside the GUI, which *Install the service* runs.
    fn bundled_service(&self) -> Result<PathBuf, String>;

    /// The executable file name of every running process, such as `game.exe`, for the app rules
    /// (#19). It needs no rights: a standard account sees every process's name.
    fn running_executables(&self) -> Result<Vec<String>, String>;

    /// The text of the installed service's startup profile: its administrator-owned copy, which
    /// users may read. `None` when none is stored. The GUI applies it again when a switch ends
    /// and the startup profile was in effect before it.
    fn installed_startup_profile(&self) -> Result<Option<String>, String>;
}

/// Why an elevated command didn't run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotRun {
    /// The user said no to the administrator prompt.
    Declined,
    /// It couldn't be started, in the words of whatever failed.
    Failed(String),
}

//! Staging the installed service's startup profile (ADR 0002): checking a profile file, then
//! storing it in the administrator-only state folder, or clearing it. `install` and
//! `set-startup-profile` both stage it this way, so both run the same checks and leave the same
//! folder behind.

use crate::registration::STARTUP_PROFILE_FILE;
use crate::trust;
use anyhow::{Context, Result};
use sol_core::profile::Profile;
use std::path::Path;

/// What to make the startup profile: the profile in a file, or none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change<'a> {
    Set(&'a Path),
    Clear,
}

impl<'a> Change<'a> {
    /// The change a command line names: a file sets it, no file clears it. That is
    /// `install --startup-profile <file>` or `install` alone, and `set-startup-profile <file>` or
    /// `set-startup-profile --clear` (whose parser takes exactly one of the two).
    pub fn from_file(file: Option<&'a Path>) -> Self {
        file.map_or(Change::Clear, Change::Set)
    }
}

/// A change that passed the checks, ready to store. A file is checked when this is made, before
/// anything changes, so a bad one never reaches the state folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Staging {
    text: Option<String>,
}

/// What [`Staging::store`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stored {
    /// The profile is the startup profile now.
    Set,
    /// A startup profile was there, and isn't now.
    Cleared,
    /// There was none to clear.
    NoneToClear,
}

/// Check `change`: a file must read, parse and validate as a profile, as `install` has always
/// required. Policy caps bind later, when the service applies it.
pub fn check(change: Change<'_>) -> Result<Staging> {
    let text = match change {
        Change::Clear => None,
        Change::Set(file) => {
            let text =
                std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
            Profile::from_toml(&text).with_context(|| format!("checking {}", file.display()))?;
            Some(text)
        }
    };
    Ok(Staging { text })
}

/// Check `change`, then store it in `state`: what `set-startup-profile` does. A change that
/// fails the checks leaves `state` as it was. `install` calls the two halves itself, because it
/// checks before it stops the service and stores after.
pub fn stage(state: &Path, change: Change<'_>, take_back: bool) -> Result<Stored> {
    check(change)?.store(state, take_back)
}

impl Staging {
    /// Store the checked change as `state`'s startup profile, then lock `state` and everything in
    /// it down to administrators, as `install` leaves it.
    ///
    /// `take_back` is for an elevated caller, as `install` and `set-startup-profile` are: before
    /// anything is written, it takes the folder back from whoever created it (a standard user
    /// may have, and planted a file or an ACL that shuts administrators out), and the lock-downs
    /// make Administrators the owner. Without it, which only an unelevated test does, the one
    /// lock-down comes after the write: an unelevated process can't write into the folder once
    /// it is locked.
    pub fn store(&self, state: &Path, take_back: bool) -> Result<Stored> {
        std::fs::create_dir_all(state).with_context(|| format!("creating {}", state.display()))?;
        if take_back {
            lock_down(state, true)?;
        }
        let path = state.join(STARTUP_PROFILE_FILE);
        let stored = match &self.text {
            Some(text) => {
                std::fs::write(&path, text).with_context(|| format!("writing {}", path.display()))?;
                Stored::Set
            }
            None => match std::fs::remove_file(&path) {
                Ok(()) => Stored::Cleared,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Stored::NoneToClear,
                Err(e) => return Err(e).with_context(|| format!("removing {}", path.display())),
            },
        };
        // Then (again), so the new file is administrator-only like the rest.
        lock_down(state, take_back)?;
        Ok(stored)
    }
}

fn lock_down(state: &Path, take_ownership: bool) -> Result<()> {
    trust::harden_dir(state, take_ownership).with_context(|| format!("locking down {}", state.display()))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use std::path::PathBuf;

    const GOOD: &str = "schema = 1\nname = \"quiet\"\n\n[power]\npercent = 90\n";

    /// A state folder and, beside it, a folder for the files an administrator stages from.
    struct Folders {
        _dir: tempfile::TempDir,
        state: PathBuf,
        source: PathBuf,
    }

    fn folders() -> Folders {
        let dir = tempfile::tempdir().unwrap();
        let (state, source) = (dir.path().join("SpeedOfLight"), dir.path().join("source"));
        std::fs::create_dir(&state).unwrap();
        std::fs::create_dir(&source).unwrap();
        Folders { _dir: dir, state, source }
    }

    impl Folders {
        fn source_file(&self, name: &str, text: &str) -> PathBuf {
            let path = self.source.join(name);
            std::fs::write(&path, text).unwrap();
            path
        }

        fn stored(&self) -> Option<String> {
            std::fs::read_to_string(self.state.join(STARTUP_PROFILE_FILE)).ok()
        }
    }

    #[test]
    fn a_good_file_is_stored_where_only_administrators_can_change_it() {
        let f = folders();
        let file = f.source_file("quiet.toml", GOOD);

        let stored = check(Change::Set(&file)).unwrap().store(&f.state, false).unwrap();

        assert_eq!(stored, Stored::Set);
        assert_eq!(f.stored().as_deref(), Some(GOOD));
        let kept = f.state.join(STARTUP_PROFILE_FILE);
        for path in [&kept, &f.state] {
            assert!(trust::read_acl(path).unwrap().non_admin_writers().is_empty(), "{}", path.display());
        }
    }

    #[test]
    fn a_file_that_is_missing_or_isnt_a_valid_profile_changes_nothing_and_says_why() {
        let f = folders();
        std::fs::write(f.state.join(STARTUP_PROFILE_FILE), GOOD).unwrap();
        let missing = f.source.join("nowhere.toml");
        let unreadable = f.source.join("a-folder.toml");
        std::fs::create_dir(&unreadable).unwrap();
        // A typo in a key, and a value that parses but `validate` refuses.
        let unparsable = f.source_file("typo.toml", "schema = 1\nname = \"x\"\nfan_speed = 50\n");
        let invalid = f.source_file("too_much.toml", "schema = 1\nname = \"x\"\n\n[power]\npercent = 500\n");

        let cases = [
            (&missing, "reading"),
            (&unreadable, "reading"),
            (&unparsable, "checking"),
            (&invalid, "checking"),
        ];
        for (file, why) in cases {
            let err = format!("{:#}", stage(&f.state, Change::Set(file), false).unwrap_err());
            assert!(err.starts_with(&format!("{why} {}: ", file.display())), "{err}");
            assert_eq!(f.stored().as_deref(), Some(GOOD), "{}", file.display());
        }
        let err = format!("{:#}", stage(&f.state, Change::Set(&invalid), false).unwrap_err());
        assert!(err.contains("power.percent = 500 must be in (0, 200]"), "{err}");
    }

    #[test]
    fn clearing_removes_the_startup_profile_and_clearing_none_is_fine() {
        let f = folders();
        std::fs::write(f.state.join(STARTUP_PROFILE_FILE), GOOD).unwrap();
        let crash_guard = f.state.join("crash-guard.json");
        std::fs::write(&crash_guard, "{}").unwrap();

        assert_eq!(check(Change::Clear).unwrap().store(&f.state, false).unwrap(), Stored::Cleared);
        assert_eq!(f.stored(), None);
        assert!(crash_guard.exists(), "nothing else in the state folder goes");

        let again = folders();
        assert_eq!(check(Change::Clear).unwrap().store(&again.state, false).unwrap(), Stored::NoneToClear);
    }

    #[test]
    fn a_file_on_the_command_line_sets_the_profile_and_none_clears_it() {
        let file = Path::new("quiet.toml");
        assert_eq!(Change::from_file(Some(file)), Change::Set(file));
        assert_eq!(Change::from_file(None), Change::Clear);
    }
}

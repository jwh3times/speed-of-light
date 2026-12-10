//! The profile store: the user's own profiles, as ordinary TOML files in one folder
//! (`%APPDATA%\SpeedOfLight\profiles\` on Windows), in the schema `sol apply` reads (PRO-1).

use serde::Serialize;
use sol_core::profile::Profile;
use std::path::{Path, PathBuf};

/// One file in the profile folder.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProfileFile {
    /// The file's name in the folder, such as `quiet.toml`: what the window passes back to open it.
    pub file: String,
    /// The profile's name, when the file is a valid profile.
    pub name: Option<String>,
    /// Why it can't be opened, when it isn't.
    pub problem: Option<String>,
}

/// A profile read from its file.
#[derive(Debug, Clone)]
pub(crate) struct Loaded {
    pub profile: Profile,
    /// Whether the file's text is exactly what the GUI would write for it. When it isn't (comments,
    /// the user's own formatting), the first overwrite asks first.
    pub canonical: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct ProfileStore {
    dir: PathBuf,
}

impl ProfileStore {
    pub fn new(dir: PathBuf) -> Self {
        ProfileStore { dir }
    }

    /// Every `.toml` file in the folder, by file name. A folder that doesn't exist yet has none.
    pub fn list(&self) -> Vec<ProfileFile> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else { return Vec::new() };
        let mut files: Vec<ProfileFile> = entries
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|f| is_profile_file(f))
            .map(|file| match self.load(&file) {
                Ok(l) => ProfileFile { file, name: Some(l.profile.name), problem: None },
                Err(why) => ProfileFile { file, name: None, problem: Some(why) },
            })
            .collect();
        files.sort_by(|a, b| a.file.to_lowercase().cmp(&b.file.to_lowercase()));
        files
    }

    pub fn exists(&self, file: &str) -> bool {
        is_profile_file(file) && self.dir.join(file).is_file()
    }

    pub fn load(&self, file: &str) -> Result<Loaded, String> {
        let path = self.path(file)?;
        let text = std::fs::read_to_string(&path).map_err(|e| format!("Can't read {file}: {e}"))?;
        let profile = Profile::from_toml(&text).map_err(|e| format!("{file} isn't a valid profile: {e}"))?;
        let canonical = profile.to_toml().is_ok_and(|ours| ours == text.replace("\r\n", "\n"));
        Ok(Loaded { profile, canonical })
    }

    /// Whether the file holds text the GUI wouldn't write, which saving over it would lose: a
    /// valid profile with comments or its own formatting, or one that no longer reads as a
    /// profile at all, such as a file broken half-way through an edit. A missing file has none.
    pub fn hand_edited(&self, file: &str) -> bool {
        self.exists(file) && self.load(file).map_or(true, |l| !l.canonical)
    }

    /// Write `profile` as canonical TOML, making the folder if needed.
    pub fn write(&self, file: &str, profile: &Profile) -> Result<(), String> {
        let path = self.path(file)?;
        let text = profile.to_toml().map_err(|e| format!("Can't write {file}: {e}"))?;
        std::fs::create_dir_all(&self.dir)
            .map_err(|e| format!("Can't make the profile folder {}: {e}", self.dir.display()))?;
        std::fs::write(&path, text).map_err(|e| format!("Can't write {file}: {e}"))
    }

    pub fn remove(&self, file: &str) -> Result<(), String> {
        std::fs::remove_file(self.path(file)?).map_err(|e| format!("Can't delete {file}: {e}"))
    }

    /// Move `from` to `to`, both in the folder. A change of case alone works too, where the
    /// file system ignores case.
    pub fn rename(&self, from: &str, to: &str) -> Result<(), String> {
        std::fs::rename(self.path(from)?, self.path(to)?)
            .map_err(|e| format!("Can't rename {from} to {to}: {e}"))
    }

    /// Whether a file other than `except` in the folder holds a profile named `name`, or would
    /// be the file it is saved in (`file_for`). Case doesn't count: on Windows, `Quiet.toml` is
    /// `quiet.toml`.
    pub fn name_taken(&self, name: &str, except: Option<&str>) -> bool {
        let file = Self::file_for(name);
        let other = |f: &str| except.is_none_or(|e| !e.eq_ignore_ascii_case(f));
        (other(&file) && self.exists(&file))
            || self.list().iter().any(|f| {
                other(&f.file) && f.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(name.trim()))
            })
    }

    /// The file a new profile named `name` is saved in.
    pub fn file_for(name: &str) -> String {
        let stem: String = name
            .trim()
            .chars()
            .map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '-' } else { c })
            .collect();
        // Windows drops trailing dots and spaces from a file name.
        let stem = stem.trim_end_matches(['.', ' ']);
        format!("{}.toml", if stem.is_empty() { "profile" } else { stem })
    }

    /// A file next to `file` that doesn't exist yet: `quiet (copy).toml`, then `quiet (copy 2).toml`.
    pub fn copy_of(&self, file: &str) -> String {
        let stem = file.strip_suffix(".toml").unwrap_or(file);
        (1..)
            .map(|n| if n == 1 { format!("{stem} (copy).toml") } else { format!("{stem} (copy {n}).toml") })
            .find(|f| !self.dir.join(f).exists())
            .unwrap_or_else(|| format!("{stem} (copy).toml"))
    }

    /// Where `file` is, such as for an elevated `set-startup-profile` to read. Only a plain file
    /// name in the folder: never a path out of it.
    pub fn path(&self, file: &str) -> Result<PathBuf, String> {
        if !is_profile_file(file) || Path::new(file).components().count() != 1 || file.contains(['/', '\\']) {
            return Err(format!("{file:?} isn't a profile file in the profile folder."));
        }
        Ok(self.dir.join(file))
    }
}

fn is_profile_file(file: &str) -> bool {
    file.len() > ".toml".len() && file.to_lowercase().ends_with(".toml")
}

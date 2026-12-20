//! The identifier every segment of one capture carries, and no other capture's.

use std::{
    fmt,
    hash::{BuildHasher, RandomState},
};

/// `rec:` and 16 lowercase hex digits, drawn afresh for each capture. It ties a recording's
/// segments together and says nothing about the machine that made it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RecordingId(String);

impl RecordingId {
    /// A new identifier, for a capture that is starting.
    pub(super) fn new() -> Self {
        Self(format!("rec:{:016x}", RandomState::new().hash_one(())))
    }

    /// `text` as an identifier, when it is one `sol record` writes.
    pub fn parse(text: &str) -> Option<Self> {
        let hex = text.strip_prefix("rec:")?;
        super::capture::lower_hex(hex, 16).then(|| Self(text.to_owned()))
    }

    /// One a file carried that validation has already checked.
    pub(super) fn checked(text: String) -> Self {
        Self(text)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RecordingId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

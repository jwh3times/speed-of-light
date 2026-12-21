//! Reading a timed recording file. A file is untrusted input: it may be damaged, edited or
//! made by hand, so nothing reads it before it has been checked here.

use super::{
    RecordingId, Retention, SIMULATED,
    replay::{Operation, Script, ScriptError},
    v1::{self, Failure, Observation, RuntimeFailure},
};
use crate::{BackendError, Vendor};
use std::{fmt, ops::RangeInclusive, time::Duration};

mod check;
mod recover;
mod script;
mod selftest;
mod sequence;
mod summary;

use check::*;
pub use recover::{Recovered, Rest};
pub use script::BackendScript;
use script::*;
pub use selftest::{
    Full, SELFTEST_CALLS, SelftestEnd, SelftestRecorder, SelftestRecording, SelftestStop, SelftestSummary,
    WriteSummary, is_selftest,
};
pub use sequence::Link;
pub use sequence::Sequence;
use summary::*;
pub use summary::{BackendSummary, GpuSummary, Polls, ReadSummary, SlowCall, Summarizer, Summary};

/// The most a single recording segment may hold, in MiB and in bytes.
pub const SEGMENT_LIMIT_MIB: usize = 32;
pub const SEGMENT_LIMIT: usize = SEGMENT_LIMIT_MIB * 1024 * 1024;

/// Capture starts its clock as it opens the first backend, so the first call starts within
/// moments of zero. Later than this, the file may hold an absolute time.
const FIRST_CALL_WITHIN: Duration = Duration::from_secs(60);

/// Past this many, a damaged file's problems are counted rather than listed.
const MOST_PROBLEMS: usize = 20;

/// A timed recording that passed every check.
#[derive(Debug)]
pub struct Recording(v1::Timed);

/// Every check a segment must pass, past this many problems counted rather than listed.
fn all_problems(doc: &v1::Timed) -> Vec<String> {
    let mut problems = Vec::new();
    check_checksum(doc, &mut problems);
    check_segment(doc, &mut problems);
    check_references(doc, &mut problems);
    check_timings(doc, &mut problems);
    check_privacy(doc, &mut problems);
    capped(problems)
}

/// `problems`, past [`MOST_PROBLEMS`] counted rather than listed.
fn capped(mut problems: Vec<String>) -> Vec<String> {
    if problems.len() > MOST_PROBLEMS {
        let more = problems.len() - MOST_PROBLEMS;
        problems.truncate(MOST_PROBLEMS);
        problems.push(format!("and {more} more problems"));
    }
    problems
}

/// Why a file is not a recording this build can read. Each problem names where it is (a line
/// and column, a sample, a GPU) and never repeats text from the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invalid {
    pub problems: Vec<String>,
}

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.problems.join("\n"))
    }
}

impl std::error::Error for Invalid {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// Capture ran for as long as it was asked to.
    Complete,
    /// Capture was asked to stop early, as by Ctrl+C. What it recorded until then is kept.
    Interrupted,
    /// The next sample would have taken the segment past its limit, so it opens the next
    /// segment.
    Rotated,
    /// A sample didn't fit, and wouldn't have fitted an empty segment either, so capture
    /// stopped.
    SizeLimit,
    /// Capture stopped unexpectedly, before it finished this segment, and `sol recording recover`
    /// copied the complete samples it had written into a new file. The rest of the recording,
    /// and how it ended, are lost.
    Recovered,
}

impl From<v1::Stop> for Stop {
    fn from(stop: v1::Stop) -> Self {
        match stop {
            v1::Stop::Complete => Self::Complete,
            v1::Stop::Interrupted => Self::Interrupted,
            v1::Stop::Rotated => Self::Rotated,
            v1::Stop::SizeLimit => Self::SizeLimit,
            v1::Stop::Recovered => Self::Recovered,
        }
    }
}

/// Where a segment's discovery comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Context {
    /// Observed in this segment: it's segment 1.
    Observed,
    /// Copied from segment 1, so the segment can be read on its own. It isn't a fresh
    /// observation, and replay serves it only as context.
    Inherited,
}

impl From<v1::Context> for Context {
    fn from(context: v1::Context) -> Self {
        match context {
            v1::Context::Observed => Self::Observed,
            v1::Context::Inherited => Self::Inherited,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Simulated,
    Hardware,
}

/// Keep complete polls from checked segments in [`Sequence::order`], on the original timeline.
/// Like [`Summarizer`], this only needs one input segment at a time.
#[derive(Debug)]
pub struct Extractor {
    seconds: std::ops::Range<u64>,
    fixture: Option<v1::Timed>,
    last_segment: u32,
    sample_bytes: usize,
    refreshed: std::collections::BTreeMap<String, Observation<Result<v1::Limits, Failure>>>,
}

impl Extractor {
    pub fn new(seconds: std::ops::Range<u64>) -> Result<Self, Invalid> {
        check_range(&seconds)?;
        Ok(Self { seconds, fixture: None, last_segment: 0, sample_bytes: 0, refreshed: Default::default() })
    }

    pub fn add(&mut self, segment: Recording) -> Result<(), Invalid> {
        let mut doc = segment.0;
        if doc.selection.is_some() {
            return Err(Invalid {
                problems: vec!["extract from the original segments, not a selection".into()],
            });
        }
        for poll in doc.samples.iter().take_while(|p| selected(p, &(0..self.seconds.start))) {
            for card in poll.rediscoveries.iter().flat_map(|r| &r.refreshed) {
                let id = &card.info.value.id;
                if doc.backends.iter().flat_map(|b| &b.devices).any(|c| c.info.value.id == *id) {
                    self.refreshed.insert(id.clone(), card.capabilities.clone());
                }
            }
        }
        doc.samples.retain(|p| selected(p, &self.seconds));
        for poll in &doc.samples {
            self.sample_bytes += super::timed::sample_text(poll).map_err(encoding)?.len();
            if self.sample_bytes > SEGMENT_LIMIT {
                return Err(Invalid {
                    problems: vec!["selection exceeds one segment, choose a shorter interval".into()],
                });
            }
        }
        self.last_segment = doc.segment;
        if let Some(first) = &mut self.fixture {
            first.samples.append(&mut doc.samples);
            first.stop = doc.stop;
            first.retention = doc.retention;
            first.sha256 = doc.sha256;
        } else {
            self.fixture = Some(doc);
        }
        Ok(())
    }

    pub fn finish(self) -> Result<String, Invalid> {
        let mut doc = self.fixture.ok_or_else(|| Invalid { problems: vec!["no source segments".into()] })?;
        doc.context = v1::Context::Inherited;
        doc.selection = Some(v1::Selection {
            refreshed: self.refreshed,
            from_seconds: self.seconds.start,
            to_seconds: self.seconds.end,
            last_segment: self.last_segment,
            source_sha256: std::mem::take(&mut doc.sha256),
        });
        doc.sha256 = doc.checksum().map_err(encoding)?;
        let json = serde_json::to_string_pretty(&doc).map_err(encoding)?;
        Recording::from_json(json.as_bytes())?;
        Ok(json)
    }
}

fn encoding(e: serde_json::Error) -> Invalid {
    Invalid { problems: vec![e.to_string()] }
}

impl Recording {
    /// Check a timed recording as `sol record` writes it.
    pub fn from_json(bytes: &[u8]) -> Result<Self, Invalid> {
        let refuse = |problem: String| Err(Invalid { problems: vec![problem] });
        if bytes.len() > SEGMENT_LIMIT {
            return refuse(format!(
                "the file is {} bytes, over the {SEGMENT_LIMIT_MIB} MiB ({SEGMENT_LIMIT} bytes) limit for one \
                 segment",
                bytes.len()
            ));
        }
        if bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
            return refuse("the file isn't a JSON object, so it isn't a recording `sol record` wrote".into());
        }
        // Read the schema first, so a newer file is named as such rather than as unknown fields.
        #[derive(serde::Deserialize)]
        struct Probe {
            recording_schema: Option<serde::de::IgnoredAny>,
            sha256: Option<serde::de::IgnoredAny>,
            recording_id: Option<serde::de::IgnoredAny>,
        }
        #[derive(serde::Deserialize)]
        struct Schema {
            recording_schema: u64,
        }
        let (sealed, segmented) = match serde_json::from_slice::<Probe>(bytes) {
            Err(e) => return refuse(json_problem(&e)),
            Ok(Probe { recording_schema: None, .. }) => {
                return refuse(
                    "there's no `recording_schema` field, so this isn't a recording `sol record` wrote"
                        .into(),
                );
            }
            Ok(Probe { sha256, recording_id, .. }) => (sha256.is_some(), recording_id.is_some()),
        };
        match serde_json::from_slice::<Schema>(bytes) {
            Err(e) => return refuse(json_problem(&e)),
            Ok(Schema { recording_schema: s }) if s != u64::from(v1::SCHEMA) => {
                return refuse(format!(
                    "unsupported recording schema {s}: this build of sol reads schema {}",
                    v1::SCHEMA
                ));
            }
            Ok(_) => {}
        }
        if selftest::is_selftest(bytes) {
            return refuse(
                "this is a selftest recording, which `sol selftest --record` writes: check it on its own, not \
                 as a timed recording"
                    .into(),
            );
        }
        if !sealed {
            return refuse(
                "there's no `sha256` checksum, so sol v0.15 or v0.16 wrote it, before recordings were \
                 sealed: record it again with this version"
                    .into(),
            );
        }
        if !segmented {
            return refuse(
                "there's no `recording_id`, so sol v0.17 wrote it, before recordings were split into \
                 segments: record it again with this version"
                    .into(),
            );
        }
        if samples_are_bare_lists(bytes) {
            return refuse(
                "each sample is a bare list of readings, so sol v0.18 wrote it, before recordings \
                 held discovery run again after a GPU is lost: record it again with this version"
                    .into(),
            );
        }
        let doc: v1::Timed =
            serde_json::from_slice(bytes).map_err(|e| Invalid { problems: vec![json_problem(&e)] })?;
        let problems = all_problems(&doc);
        if problems.is_empty() { Ok(Self(doc)) } else { Err(Invalid { problems }) }
    }

    /// What this segment says about its place in its recording, for [`Sequence::order`].
    pub fn link(&self) -> Link {
        Link::of(&self.0)
    }

    pub fn summary(&self) -> Summary {
        let mut partial = Partial::new(&self.0);
        partial.add(&self.0);
        partial.finish()
    }

    /// Replay this segment: one script for each backend that discovered, so each can stand in
    /// for that backend. From segment 1 a script answers discovery, each GPU's capabilities and
    /// every sample. From a later segment, discovery and capabilities are inherited: they're
    /// answered as optional context, and the script requires only this segment's samples
    /// (`Script::select`).
    pub fn scripts(&self) -> Result<Vec<BackendScript>, ScriptError> {
        scripts(&self.0, &[])
    }
}

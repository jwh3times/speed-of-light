//! Segments checked together as one recording.

use super::*;
use sha2::{Digest, Sha256};

/// Segments of one recording, each checked as a [`Recording`], that follow one another with no
/// segment missing between them. It needn't start at segment 1 or reach the last segment:
/// [`Summary::whole`] says whether it does.
///
/// It holds every segment. To check a long run of segments holding one at a time, check their
/// links with [`Sequence::order`], then summarise the segments in that order with a
/// [`Summarizer`].
#[derive(Debug)]
pub struct Sequence {
    first: Recording,
    later: Vec<Recording>,
}

/// What a checked segment says about its place in its recording, without its samples: enough
/// to check it against the segments either side of it.
#[derive(Debug, Clone)]
pub struct Link {
    recording_id: String,
    segment: u32,
    selection: bool,
    previous_sha256: Option<String>,
    sha256: String,
    stop: v1::Stop,
    first_own_start: Option<u64>,
    last_end: u64,
    /// A digest of what discovery found, as written. One that can't be written matches
    /// nothing.
    discovery: Option<[u8; 32]>,
    retention: Option<v1::Retention>,
}

impl Link {
    pub(super) fn of(doc: &v1::Timed) -> Self {
        Self {
            recording_id: doc.recording_id.clone(),
            segment: doc.segment,
            selection: doc.selection.is_some(),
            previous_sha256: doc.previous_sha256.clone(),
            sha256: doc.sha256.clone(),
            stop: doc.stop,
            first_own_start: first_own_start(doc),
            last_end: last_end(doc),
            discovery: serde_json::to_vec(&doc.backends).ok().map(|json| Sha256::digest(json).into()),
            retention: doc.retention,
        }
    }

    pub fn segment(&self) -> u32 {
        self.segment
    }

    /// The segment's checksum, which tells it from any other segment.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }
}

impl Sequence {
    /// Check that segments, given in any order, are consecutive segments of one recording.
    /// Each comes with the name problems call it by, such as its path.
    pub fn new(segments: Vec<(String, Recording)>) -> Result<Self, Invalid> {
        let links: Vec<_> = segments.iter().map(|(name, r)| (name.clone(), r.link())).collect();
        let order = Self::order(&links)?;
        let mut segments: Vec<Option<Recording>> = segments.into_iter().map(|(_, r)| Some(r)).collect();
        let mut ordered = order.into_iter().filter_map(|i| segments.get_mut(i).and_then(Option::take));
        match ordered.next() {
            Some(first) => Ok(Self { first, later: ordered.collect() }),
            None => Err(Invalid { problems: vec!["there are no segments to check".into()] }),
        }
    }

    /// Check that segments, given in any order by their links, are consecutive segments of one
    /// recording, as [`Sequence::new`] does. Each comes with the name problems call it by.
    /// Returns where each was given, in segment order.
    pub fn order(links: &[(String, Link)]) -> Result<Vec<usize>, Invalid> {
        let mut problems = Vec::new();
        let Some((first_name, first)) = links.first() else {
            return Err(Invalid { problems: vec!["there are no segments to check".into()] });
        };
        if links.len() > 1 && links.iter().any(|(_, link)| link.selection) {
            return Err(Invalid {
                problems: vec!["a selection stands alone and cannot be linked to other segments".into()],
            });
        }
        for (name, link) in &links[1..] {
            if link.recording_id != first.recording_id {
                problems.push(format!("{name} is from a different recording than {first_name}"));
            } else if link.discovery.is_none() || link.discovery != first.discovery {
                problems.push(format!(
                    "{name} names the same recording as {first_name}, but not the same backends and GPUs"
                ));
            }
        }
        let mut order: Vec<usize> = (0..links.len()).collect();
        order.sort_by_key(|&i| links[i].1.segment);
        for pair in order.windows(2) {
            let [(a_name, a), (b_name, b)] = [&links[pair[0]], &links[pair[1]]];
            let (a_n, b_n) = (a.segment, b.segment);
            let named = |name: &str, n: u32| format!("{name} (segment {n})");
            if a_n == b_n {
                problems.push(format!("{a_name} and {b_name} are both segment {a_n}"));
                continue;
            }
            let (a_named, b_named) = (named(a_name, a_n), named(b_name, b_n));
            if b_n > a_n + 1 {
                let missing = if b_n == a_n + 2 {
                    format!("segment {} is", a_n + 1)
                } else {
                    format!("segments {} to {} are", a_n + 1, b_n - 1)
                };
                problems.push(format!("{missing} missing between {a_named} and {b_named}"));
                continue;
            }
            if a.stop != v1::Stop::Rotated {
                problems.push(format!("{a_named} ended without rotating, but {b_named} continues it"));
            }
            if b.previous_sha256.as_deref() != Some(a.sha256.as_str()) {
                problems.push(format!("{b_named} doesn't link to the checksum of {a_named}"));
            }
            if b.first_own_start.is_some_and(|start| start < a.last_end) {
                problems.push(format!("{b_named} starts before {a_named} ended"));
            }
            match (a.retention, b.retention) {
                (Some(x), Some(y)) if x.max_storage_bytes != y.max_storage_bytes => problems.push(format!(
                    "{b_named} has a storage budget of {} bytes, but {a_named} has {}",
                    y.max_storage_bytes, x.max_storage_bytes
                )),
                (Some(x), Some(y)) if y.discarded < x.discarded => {
                    problems.push(format!("{b_named} says fewer segments were discarded than {a_named} did"))
                }
                (Some(_), None) => {
                    problems.push(format!("{a_named} kept to a storage budget, but {b_named} doesn't"))
                }
                (None, Some(_)) => {
                    problems.push(format!("{b_named} keeps to a storage budget, but {a_named} didn't"))
                }
                _ => {}
            }
        }
        if problems.is_empty() { Ok(order) } else { Err(Invalid { problems }) }
    }

    pub fn summary(&self) -> Summary {
        let mut partial = Partial::new(&self.first.0);
        for segment in std::iter::once(&self.first).chain(&self.later) {
            partial.add(&segment.0);
        }
        partial.finish()
    }

    /// Replay the sequence across its segment boundaries, as [`Recording::scripts`] replays
    /// one segment: from segment 1 everything is answered, and from a later segment discovery
    /// is context and the script holds the samples from that segment on.
    pub fn scripts(&self) -> Result<Vec<BackendScript>, ScriptError> {
        let (first, later) = self.split();
        scripts(first, &later)
    }

    fn split(&self) -> (&v1::Timed, Vec<&v1::Timed>) {
        (&self.first.0, self.later.iter().map(|r| &r.0).collect())
    }
}

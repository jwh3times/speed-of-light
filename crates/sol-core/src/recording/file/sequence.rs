//! Segments checked together as one recording.

use super::*;

/// Segments of one recording, each checked as a [`Recording`], that follow one another with no
/// segment missing between them. It needn't start at segment 1 or reach the last segment:
/// [`Summary::whole`] says whether it does.
#[derive(Debug)]
pub struct Sequence {
    first: Recording,
    later: Vec<Recording>,
}

impl Sequence {
    /// Check that segments, given in any order, are consecutive segments of one recording.
    /// Each comes with the name problems call it by, such as its path.
    pub fn new(segments: Vec<(String, Recording)>) -> Result<Self, Invalid> {
        let mut problems = Vec::new();
        let Some((first_name, first)) = segments.first() else {
            return Err(Invalid { problems: vec!["there are no segments to check".into()] });
        };
        // What discovery found, compared as written. One that can't be written matches nothing.
        let same_discovery = |a: &v1::Timed, b: &v1::Timed| {
            matches!(
                (serde_json::to_string(&a.backends), serde_json::to_string(&b.backends)),
                (Ok(a), Ok(b)) if a == b
            )
        };
        for (name, segment) in &segments[1..] {
            if segment.0.recording_id != first.0.recording_id {
                problems.push(format!("{name} is from a different recording than {first_name}"));
            } else if !same_discovery(&segment.0, &first.0) {
                problems.push(format!(
                    "{name} names the same recording as {first_name}, but not the same backends and GPUs"
                ));
            }
        }
        let mut segments = segments;
        segments.sort_by_key(|(_, r)| r.0.segment);
        for pair in segments.windows(2) {
            let [(a_name, a), (b_name, b)] = pair else { continue };
            let (a_n, b_n) = (a.0.segment, b.0.segment);
            let named = |name: &str, n: u32| format!("{name} (segment {n})");
            if a_n == b_n {
                problems.push(format!("{a_name} and {b_name} are both segment {a_n}"));
                continue;
            }
            if b_n > a_n + 1 {
                let missing = if b_n == a_n + 2 {
                    format!("segment {} is", a_n + 1)
                } else {
                    format!("segments {} to {} are", a_n + 1, b_n - 1)
                };
                problems.push(format!(
                    "{missing} missing between {} and {}",
                    named(a_name, a_n),
                    named(b_name, b_n)
                ));
                continue;
            }
            if a.0.stop != v1::Stop::Rotated {
                problems.push(format!(
                    "{} ended without rotating, but {} continues it",
                    named(a_name, a_n),
                    named(b_name, b_n)
                ));
            }
            if b.0.previous_sha256.as_deref() != Some(a.0.sha256.as_str()) {
                problems.push(format!(
                    "{} doesn't link to the checksum of {}",
                    named(b_name, b_n),
                    named(a_name, a_n)
                ));
            }
            if first_own_start(&b.0).is_some_and(|start| start < last_end(&a.0)) {
                problems.push(format!("{} starts before {} ended", named(b_name, b_n), named(a_name, a_n)));
            }
            let (a_named, b_named) = (named(a_name, a_n), named(b_name, b_n));
            match (a.0.retention, b.0.retention) {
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
        let mut segments = segments.into_iter().map(|(_, r)| r);
        match (problems.is_empty(), segments.next()) {
            (true, Some(first)) => Ok(Self { first, later: segments.collect() }),
            _ => Err(Invalid { problems }),
        }
    }

    pub fn summary(&self) -> Summary {
        let (first, later) = self.split();
        summarize(first, &later)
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

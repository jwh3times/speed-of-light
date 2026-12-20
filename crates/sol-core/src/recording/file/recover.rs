//! Recovering an unfinished segment. `sol record` writes a segment's header, then one sample at
//! a time, flushing after each, so a capture that stops unexpectedly leaves a partial file: the
//! header and the samples written by then, the last perhaps cut short. Recovery copies the
//! complete samples that pass every check into a new segment, sealed with the stop `recovered`.

use super::{Invalid, Recording, SEGMENT_LIMIT, all_problems, json_problem};
use crate::recording::{
    timed::{FIRST_SEPARATOR, SAMPLES_OPEN, SEPARATOR, head, sample_text, trailer},
    v1,
};
use serde::de::IgnoredAny;

const SAMPLES: &[u8] = SAMPLES_OPEN.as_bytes();

/// A partial segment, recovered.
#[derive(Debug)]
pub struct Recovered {
    /// The recovered segment as it's written: same recording, segment number and link as the
    /// partial file, stop `recovered`, sealed with its checksum.
    pub json: String,
    /// The same segment, checked.
    pub recording: Recording,
    /// The complete samples it holds.
    pub samples: usize,
    /// What followed the last sample recovered.
    pub rest: Rest,
}

/// What a partial file held after the samples recovered from it, none of which is copied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rest {
    /// Nothing: capture stopped between samples.
    Nothing,
    /// Bytes that aren't a complete sample, as when capture stopped while writing one (or the
    /// system stopped before they reached the disk, leaving zeros).
    Torn { bytes: usize },
    /// Bytes that aren't a sample, where a sample cut short couldn't leave them: the file was
    /// damaged there, and nothing from there on is copied.
    Damaged { bytes: usize },
    /// A sample that fails the checks every segment must pass, and the bytes from it on.
    Refused { bytes: usize, problems: Vec<String> },
}

impl Recording {
    /// Recover the complete, checked samples of a partial segment `sol record` left behind.
    /// Refused when the header itself is cut short or fails its checks, and when the segment
    /// was finished after all: one that passes its checks needs no recovering, and one that
    /// fails them isn't sealed again.
    pub fn recover(bytes: &[u8]) -> Result<Recovered, Invalid> {
        let refuse = |problem: String| Err(Invalid { problems: vec![problem] });
        if bytes.len() > SEGMENT_LIMIT {
            return refuse(format!(
                "the file is {} bytes, over the {SEGMENT_LIMIT} byte limit for one segment",
                bytes.len()
            ));
        }
        let Some(end) = bytes.windows(SAMPLES.len()).position(|w| w == SAMPLES) else {
            return refuse(
                "the header isn't all there, so this isn't a partial segment `sol record` left, or it \
                 stopped before writing its header: there's nothing to recover"
                    .into(),
            );
        };
        // The header, closed as a segment with no samples, so it's read and checked as one.
        let mut header = bytes[..end].to_vec();
        header.extend_from_slice(br#","samples":[],"stop":"recovered","sha256":""}"#);
        let mut doc: v1::Timed = serde_json::from_slice(&header)
            .map_err(|e| Invalid { problems: vec![format!("the header, {}", json_problem(&e))] })?;
        if doc.recording_schema != v1::SCHEMA {
            return refuse(format!(
                "unsupported recording schema {}: this build of sol reads schema {}",
                doc.recording_schema,
                v1::SCHEMA
            ));
        }

        // Each complete sample, and where it ends.
        let mut at = end + SAMPLES.len();
        let mut ends = vec![at];
        loop {
            let mut next = skip_whitespace(bytes, at);
            if !doc.samples.is_empty() {
                if bytes.get(next) != Some(&b',') {
                    break;
                }
                next = skip_whitespace(bytes, next + 1);
            }
            let mut stream = serde_json::Deserializer::from_slice(&bytes[next..]).into_iter::<v1::Poll>();
            let Some(Ok(poll)) = stream.next() else { break };
            at = next + stream.byte_offset();
            doc.samples.push(poll);
            ends.push(at);
        }
        let after = match tail(bytes, at, doc.samples.is_empty()) {
            Tail::Finished => {
                return match Recording::from_json(bytes) {
                    Ok(_) => refuse(
                        "this segment was finished, so nothing in it was lost: check it with `sol \
                         recording validate`"
                            .into(),
                    ),
                    Err(invalid) => Err(Invalid {
                        problems: std::iter::once(
                            "this segment was finished, and fails the checks every recording must pass, \
                             so it isn't recovered: recovery is for segments capture didn't finish"
                                .to_owned(),
                        )
                        .chain(invalid.problems)
                        .collect(),
                    }),
                };
            }
            Tail::Nothing => Rest::Nothing,
            Tail::Torn => Rest::Torn { bytes: bytes.len() - at },
            Tail::Damaged => Rest::Damaged { bytes: bytes.len() - at },
        };

        // The most samples that pass every check. A sample's checks look only at it and the
        // samples before it, so any shorter run passes too.
        let total = doc.samples.len();
        let mut later = Vec::new();
        let (kept, rest) = match seal_first(&mut doc, total, &mut later) {
            None => (total, after),
            Some(_) => {
                let (mut good, mut bad) = (None, total);
                // The largest run that passes lies below `bad`; `good` is the largest known to.
                let mut low = 0;
                while low < bad {
                    let mid = low + (bad - low) / 2;
                    if seal_first(&mut doc, mid, &mut later).is_none() {
                        good = Some(mid);
                        low = mid + 1;
                    } else {
                        bad = mid;
                    }
                }
                let Some(good) = good else {
                    let problems = seal_first(&mut doc, 0, &mut later).unwrap_or_default();
                    return Err(Invalid { problems });
                };
                let problems = seal_first(&mut doc, good + 1, &mut later).unwrap_or_default();
                (good, Rest::Refused { bytes: bytes.len() - ends[good], problems })
            }
        };
        // Sealed with the samples kept, which are known to pass.
        let _passes = seal_first(&mut doc, kept, &mut later);
        doc.samples.truncate(kept);

        let json = text(&doc).map_err(|e| Invalid { problems: vec![format!("encoding it: {e}")] })?;
        let recording = Recording::from_json(json.as_bytes())?;
        Ok(Recovered { json, recording, samples: kept, rest })
    }
}

/// Seal `doc` holding only its first `n` samples, the rest set aside in `later` until the next
/// call, and return its problems, if it has any.
fn seal_first(doc: &mut v1::Timed, n: usize, later: &mut Vec<v1::Poll>) -> Option<Vec<String>> {
    doc.samples.append(later);
    *later = doc.samples.split_off(n.min(doc.samples.len()));
    doc.stop = v1::Stop::Recovered;
    doc.sha256 = v1::Checksum::new(&doc.header())
        .and_then(|mut checksum| {
            doc.samples.iter().try_for_each(|poll| checksum.sample(poll))?;
            checksum.finish(doc.stop)
        })
        .unwrap_or_default();
    let problems = all_problems(doc);
    (!problems.is_empty()).then_some(problems)
}

/// The segment as `sol record` lays one out.
fn text(doc: &v1::Timed) -> std::io::Result<String> {
    let mut json = head(&doc.header())?;
    let mut separator = FIRST_SEPARATOR;
    for poll in &doc.samples {
        json.push_str(separator);
        json.push_str(&sample_text(poll)?);
        separator = SEPARATOR;
    }
    json.push_str(&trailer(doc.stop, &doc.sha256)?);
    Ok(json)
}

/// What follows the last complete sample.
enum Tail {
    /// Nothing, or only spaces.
    Nothing,
    /// What capture leaves when it stops while writing: part of a sample or of the segment's
    /// ending, or zeros where the system hadn't written the file's last bytes.
    Torn,
    /// Something no stop leaves.
    Damaged,
    /// The segment's whole ending.
    Finished,
}

/// What follows the sample that ends at `at`; `first` when no sample comes before it.
fn tail(bytes: &[u8], at: usize, first: bool) -> Tail {
    let end = bytes.iter().rposition(|&b| b != 0).map_or(at, |last| (last + 1).max(at));
    let rest = &bytes[at..end];
    let mut next = skip_whitespace(rest, 0);
    let Some(&byte) = rest.get(next) else {
        return if end == bytes.len() { Tail::Nothing } else { Tail::Torn };
    };
    // JSON cut short is torn; anything else that doesn't parse is damaged.
    let cut = |json: &[u8]| match serde_json::from_slice::<IgnoredAny>(json) {
        Ok(_) => None,
        Err(e) if e.is_eof() => Some(Tail::Torn),
        Err(_) => Some(Tail::Damaged),
    };
    if byte == b']' {
        return cut(&bytes[..end]).unwrap_or(Tail::Finished);
    }
    if !first {
        if byte != b',' {
            return Tail::Damaged;
        }
        next = skip_whitespace(rest, next + 1);
        if next == rest.len() {
            return Tail::Torn;
        }
    }
    // A whole value here would have been read as a sample, had it been one.
    cut(&rest[next..]).unwrap_or(Tail::Damaged)
}

fn skip_whitespace(bytes: &[u8], mut at: usize) -> usize {
    while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
        at += 1;
    }
    at
}

//! The checks a recording file passes before anything reads it.

use super::*;

/// The first call a segment made itself: its discovery in segment 1, else its first sample.
pub(super) fn first_own_start(doc: &v1::Timed) -> Option<u64> {
    match doc.context {
        v1::Context::Observed => doc.backends.first().map(|b| b.initialization.start_ns),
        v1::Context::Inherited => doc.samples.first().and_then(poll_start),
    }
}

/// Whether the first sample is a bare list of readings, as sol v0.18 wrote samples. A file whose
/// samples can't be read even that far gets the full parse's account of why.
pub(super) fn samples_are_bare_lists(bytes: &[u8]) -> bool {
    #[derive(serde::Deserialize)]
    struct Samples {
        samples: Option<Vec<Shape>>,
    }
    /// What a sample is, without holding more than one at a time.
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum Shape {
        List(#[allow(dead_code)] Vec<serde::de::IgnoredAny>),
        Other(#[allow(dead_code)] serde::de::IgnoredAny),
    }
    let samples = serde_json::from_slice::<Samples>(bytes).ok().and_then(|s| s.samples);
    matches!(samples.as_deref(), Some([Shape::List(_), ..]))
}

/// When a poll's first call started: its first discovery run again, else its first reading.
pub(super) fn poll_start(poll: &v1::Poll) -> Option<u64> {
    let rediscovery = poll.rediscoveries.first().map(|r| r.discovery.start_ns);
    rediscovery.or_else(|| poll.readings.first().map(|r| r.telemetry.start_ns))
}

pub(super) fn check_range(seconds: &std::ops::Range<u64>) -> Result<(), Invalid> {
    if seconds.is_empty() {
        return Err(Invalid { problems: vec!["--from must be earlier than --to".into()] });
    }
    if seconds.end > u64::MAX / 1_000_000_000 + 1 {
        return Err(Invalid { problems: vec!["--to exceeds the recording timeline".into()] });
    }
    Ok(())
}

pub(super) fn selected(poll: &v1::Poll, seconds: &std::ops::Range<u64>) -> bool {
    poll_start(poll).is_some_and(|ns| seconds.contains(&(ns / 1_000_000_000)))
}

/// A segment says what it is: segment 1 alone observes discovery and links to nothing; each
/// later one inherits discovery and links to the one before.
pub(super) fn check_segment(doc: &v1::Timed, problems: &mut Vec<String>) {
    if RecordingId::parse(&doc.recording_id).is_none() {
        problems.push("the `recording_id` isn't a recording identifier `sol record` writes".into());
    }
    let n = doc.segment;
    if n == 0 {
        problems.push("segment 0: segments are numbered from 1".into());
        return;
    }
    let first = n == 1;
    if let Some(selection) = &doc.selection {
        let seconds = selection.from_seconds..selection.to_seconds;
        if let Err(invalid) = check_range(&seconds) {
            problems.extend(invalid.problems);
        }
        if selection.last_segment < n || !crate::recording::capture::lower_hex(&selection.source_sha256, 64) {
            problems.push("invalid selection source segment or checksum".into());
        }
        if doc.samples.is_empty() {
            problems.push("no samples in the selected interval".into());
        }
        if doc.samples.iter().any(|poll| !selected(poll, &seconds)) {
            problems.push("sample outside the selected interval".into());
        }
    }
    match (first, &doc.previous_sha256) {
        (true, Some(_)) => problems.push("segment 1 links to a segment before it".into()),
        (false, None) => problems.push(format!("segment {n} doesn't link to segment {}", n - 1)),
        _ => {}
    }
    match (first && doc.selection.is_none(), doc.context) {
        (true, v1::Context::Inherited) => problems
            .push("segment 1 marks its discovery inherited, but it's where discovery is observed".into()),
        (false, v1::Context::Observed) => problems.push(format!(
            "segment {n} marks its discovery observed, but only an original segment 1 observes it"
        )),
        _ => {}
    }
    if doc.previous_sha256.as_deref().is_some_and(|sha| !crate::recording::capture::lower_hex(sha, 64)) {
        problems
            .push("the `previous_sha256` field isn't a SHA-256 checksum (64 lowercase hex digits)".into());
    }
    if let Some(retention) = doc.retention {
        if retention.max_storage_bytes == 0 {
            problems
                .push("a storage budget of 0 bytes holds nothing, so `sol record` never keeps to one".into());
        }
        // Rolling retention discards completed segments, so only ones before this.
        let n = doc.selection.as_ref().map_or(n, |s| s.last_segment.max(n));
        if retention.discarded >= n {
            problems.push(format!(
                "segment {n} says {} of the oldest segments were discarded when it began, but only the {} \
                 before it could have been",
                retention.discarded,
                n - 1
            ));
        }
    }
}

/// A JSON or structure error, located by line and column. serde quotes the offending text (an
/// unknown field's name, a string of the wrong type); that text may be anything, so it's
/// withheld. What serde expected comes from the schema and stays.
pub(super) fn json_problem(e: &serde_json::Error) -> String {
    let message = e.to_string();
    let message = message.rfind(" at line ").map_or(message.as_str(), |i| &message[..i]);
    let named_by_schema = message.starts_with("missing field") || message.starts_with("duplicate field");
    let detail = match e.classify() {
        serde_json::error::Category::Data if !named_by_schema => {
            let (head, tail) = message.rfind(", expected").map_or((message, ""), |i| message.split_at(i));
            match head.find(['"', '`']) {
                Some(i) => format!("{}(withheld){tail}", &head[..i]),
                None => message.to_owned(),
            }
        }
        _ => message.to_owned(),
    };
    format!("line {}, column {}: {detail}", e.line(), e.column())
}

pub(super) fn check_checksum(doc: &v1::Timed, problems: &mut Vec<String>) {
    let sha = &doc.sha256;
    if !crate::recording::capture::lower_hex(sha, 64) {
        problems.push("the `sha256` field isn't a SHA-256 checksum (64 lowercase hex digits)".into());
        return;
    }
    let computed = doc.checksum();
    if computed.ok().as_ref() != Some(sha) {
        problems.push(
            "the content doesn't match its SHA-256 checksum: something changed it after `sol record` \
             wrote it"
                .into(),
        );
    }
}

/// How a problem names a backend: its label when it's one `sol record` writes, else its place.
pub(super) fn backend_label(index: usize, backend: &v1::Runtime) -> String {
    if crate::recording::BACKEND_LABELS.contains(&backend.name.as_str()) {
        backend.name.clone()
    } else {
        format!("backend {}", index + 1)
    }
}

/// Discovery agrees with the GPUs listed, and every sample reads each of them exactly once.
/// GPUs are numbered from 1 in discovery order, which is how problems and summaries name them.
pub(super) fn check_references(doc: &v1::Timed, problems: &mut Vec<String>) {
    if doc.backends.is_empty() {
        problems.push("the file lists no backends, but `sol record` lists every one it tries".into());
    }
    let mut ids: Vec<&str> = Vec::new();
    for (i, backend) in doc.backends.iter().enumerate() {
        let label = backend_label(i, backend);
        let listed = backend.devices.len();
        match (&backend.initialization.value, &backend.discovery) {
            (Ok(()), None) => problems.push(format!("{label} started but has no discovery")),
            (Err(_), Some(_)) => problems.push(format!("{label} failed to start but has a discovery")),
            (Ok(()), Some(Observation { value: Ok(found), .. })) if *found != listed => {
                problems.push(format!("{label} discovered {found} GPUs but lists {listed}"))
            }
            (_, Some(Observation { value: Err(_), .. })) | (Err(_), None) if listed > 0 => {
                problems.push(format!("{label} discovered nothing but lists {listed} GPUs"))
            }
            _ => {}
        }
        for card in &backend.devices {
            let id = card.info.value.id.as_str();
            let n = ids.len() + 1;
            if let Some(first) = ids.iter().position(|seen| *seen == id) {
                problems.push(format!("GPU {n} has the same identifier as GPU {}", first + 1));
            }
            ids.push(id);
        }
    }
    if let Some(selection) = &doc.selection {
        if selection.refreshed.keys().any(|id| !ids.contains(&id.as_str())) {
            problems.push("inherited capabilities refer to a GPU that wasn't sampled".into());
        }
    }
    // Each GPU with the backend that found it, as discovery finds more when it runs again.
    let mut found: Vec<(usize, &str)> = Vec::new();
    for (i, backend) in doc.backends.iter().enumerate() {
        found.extend(backend.devices.iter().map(|c| (i, c.info.value.id.as_str())));
    }
    for (k, frame) in doc.samples.iter().enumerate() {
        let k = k + 1;
        for retry in &frame.rediscoveries {
            check_rediscovery(doc, k, retry, &mut found, problems);
        }
        let mut reads = vec![0usize; ids.len()];
        for reading in &frame.readings {
            // The first GPU with this identifier; a duplicate identifier is reported above.
            match ids.iter().position(|id| *id == reading.id) {
                Some(n) => reads[n] += 1,
                None => problems.push(format!("sample {k} names a GPU that no backend discovered")),
            }
        }
        for (n, count) in reads.into_iter().enumerate() {
            match count {
                0 => problems.push(format!("sample {k} has no reading for GPU {}", n + 1)),
                1 => {}
                _ => problems.push(format!("sample {k} reads GPU {} more than once", n + 1)),
            }
        }
    }
}

/// The backend discovery ran again on, with its place: one that discovered when it opened.
pub(super) fn rediscovered<'a>(
    doc: &'a v1::Timed,
    retry: &v1::Rediscovery,
) -> Option<(usize, &'a v1::Runtime)> {
    let discovered = |b: &v1::Runtime| b.discovery.as_ref().is_some_and(|d| d.value.is_ok());
    doc.backends.iter().enumerate().find(|(_, b)| b.name == retry.backend && discovered(b))
}

/// How a problem names the backend discovery ran again on: as the file lists it, else by its
/// label when it's one `sol record` writes. `None` for a name that's neither.
pub(super) fn rediscovered_label(doc: &v1::Timed, retry: &v1::Rediscovery) -> Option<String> {
    match doc.backends.iter().enumerate().find(|(_, b)| b.name == retry.backend) {
        Some((i, backend)) => Some(backend_label(i, backend)),
        None => {
            crate::recording::BACKEND_LABELS.contains(&retry.backend.as_str()).then(|| retry.backend.clone())
        }
    }
}

/// Discovery run again lists only its own backend's GPUs and the ones it read again, each once,
/// and reads again only what it lists. `found` holds each GPU already found with its backend's
/// place, and gains the ones this run finds first.
pub(super) fn check_rediscovery<'a>(
    doc: &v1::Timed,
    k: usize,
    retry: &'a v1::Rediscovery,
    found: &mut Vec<(usize, &'a str)>,
    problems: &mut Vec<String>,
) {
    let Some((i, backend)) = rediscovered(doc, retry) else {
        problems.push(match rediscovered_label(doc, retry) {
            Some(label) => format!("sample {k} runs discovery again on {label}, which didn't discover"),
            None => format!("sample {k} runs discovery again on a backend the file doesn't list"),
        });
        return;
    };
    let label = backend_label(i, backend);
    let at = format!("sample {k}: discovery run again on {label}");
    let own: Vec<&str> = backend.devices.iter().map(|c| c.info.value.id.as_str()).collect();
    let read: Vec<&str> = retry.refreshed.iter().map(|c| c.info.value.id.as_str()).collect();
    let listed: Vec<&str> = match &retry.discovery.value {
        Ok(listed) => listed.iter().map(String::as_str).collect(),
        Err(_) => Vec::new(),
    };
    let twice = |ids: &[&str]| ids.iter().enumerate().any(|(j, id)| ids[..j].contains(id));
    if twice(&listed) {
        problems.push(format!("{at} lists a GPU twice"));
    }
    if twice(&read) {
        problems.push(format!("{at} reads a GPU again twice"));
    }
    if listed.iter().any(|id| !own.contains(id) && !read.contains(id)) {
        problems.push(format!("{at} lists a GPU that is neither one of its own nor read again"));
    }
    if read.iter().any(|id| !listed.contains(id)) {
        problems.push(format!("{at} reads a GPU it doesn't list"));
    }
    if found.iter().any(|&(j, id)| j != i && read.contains(&id)) {
        problems.push(format!("{at} reads again a GPU another backend found"));
    }
    for id in read {
        if !found.contains(&(i, id)) {
            found.push((i, id));
        }
    }
}

/// Only what redaction would have written: fixed backend labels, pseudonyms, and device text
/// that passes the same allowlists, or redaction's placeholder. The text itself is never quoted.
/// Simulated GPUs come only from the simulator, and a file never mixes it with hardware.
pub(super) fn check_privacy(doc: &v1::Timed, problems: &mut Vec<String>) {
    let simulated = |b: &v1::Runtime| b.name == SIMULATED;
    if doc.backends.iter().any(simulated) && !doc.backends.iter().all(simulated) {
        problems.push("the file mixes the simulator with hardware backends".into());
    }
    let mut n = 0;
    for (i, backend) in doc.backends.iter().enumerate() {
        let label = backend_label(i, backend);
        if !crate::recording::BACKEND_LABELS.contains(&backend.name.as_str()) {
            problems.push(format!("{label} isn't one `sol record` writes"));
        }
        for card in &backend.devices {
            n += 1;
            check_info(&format!("GPU {n}"), &card.info.value, Some((i, backend)), problems);
        }
    }
    for (k, poll) in doc.samples.iter().enumerate() {
        for retry in &poll.rediscoveries {
            for (j, card) in retry.refreshed.iter().enumerate() {
                let name = format!("sample {}, refreshed GPU {}", k + 1, j + 1);
                check_info(&name, &card.info.value, rediscovered(doc, retry), problems);
            }
        }
    }
}

/// One GPU's info, named `name`, as redaction would have written it for its backend, when that
/// is known.
pub(super) fn check_info(
    name: &str,
    info: &v1::Info,
    backend: Option<(usize, &v1::Runtime)>,
    problems: &mut Vec<String>,
) {
    use crate::recording::capture::{REDACTED, architecture, model_name, pseudonym, version};
    let allowed = |s: &str, ok: fn(&str) -> bool| s == REDACTED || ok(s);
    if !pseudonym(&info.id) {
        problems.push(format!("{name}'s identifier isn't a recording pseudonym"));
    }
    if !allowed(&info.name, model_name) {
        problems.push(format!("{name}'s name isn't a model name"));
    }
    if !info.architecture.as_deref().is_none_or(|s| allowed(s, architecture)) {
        problems.push(format!("{name}'s architecture isn't one sol knows"));
    }
    if !info.driver_version.as_deref().is_none_or(|s| allowed(s, version)) {
        problems.push(format!("{name}'s driver version isn't a version number"));
    }
    if !info.vbios_version.as_deref().is_none_or(|s| allowed(s, version)) {
        problems.push(format!("{name}'s VBIOS version isn't a version number"));
    }
    let Some((i, backend)) = backend else { return };
    let label = backend_label(i, backend);
    match (info.vendor == Vendor::Simulated, backend.name == SIMULATED) {
        (true, false) => problems.push(format!("{name} is simulated but {label} is a hardware backend")),
        (false, true) => problems.push(format!("{name} isn't simulated but {label} is the simulator")),
        _ => {}
    }
}

/// Every call starts after the one written before it ended: the recorder makes one call at a
/// time, so overlapping or reordered timings mean the file was edited or damaged.
pub(super) fn check_timings(doc: &v1::Timed, problems: &mut Vec<String>) {
    if let Some(first) = doc.backends.first() {
        let start = Duration::from_nanos(first.initialization.start_ns);
        if start > FIRST_CALL_WITHIN {
            problems.push(format!(
                "the first call starts {} s after capture began, which starts at zero: the file may \
                 hold an absolute time",
                start.as_secs()
            ));
        }
    }
    let mut last_end = 0u64;
    let mut step = |call: &dyn Fn() -> String, start: u64, duration: u64| {
        let Some(end) = start.checked_add(duration) else {
            problems.push(format!("{} ends past the largest time a recording can hold", call()));
            return;
        };
        if start < last_end {
            problems.push(format!("{} starts before the previous call ended", call()));
        }
        last_end = last_end.max(end);
    };
    let mut n = 0;
    for (i, backend) in doc.backends.iter().enumerate() {
        let label = backend_label(i, backend);
        let init = &backend.initialization;
        step(&|| format!("{label} initialization"), init.start_ns, init.duration_ns);
        if let Some(d) = &backend.discovery {
            step(&|| format!("{label} discovery"), d.start_ns, d.duration_ns);
        }
        for card in &backend.devices {
            n += 1;
            step(&|| format!("GPU {n} info"), card.info.start_ns, card.info.duration_ns);
            step(
                &|| format!("GPU {n} capabilities"),
                card.capabilities.start_ns,
                card.capabilities.duration_ns,
            );
        }
    }
    let ids: Vec<&str> =
        doc.backends.iter().flat_map(|b| &b.devices).map(|c| c.info.value.id.as_str()).collect();
    if let Some(selection) = &doc.selection {
        let mut refreshed: Vec<_> = selection.refreshed.values().collect();
        refreshed.sort_by_key(|caps| (caps.start_ns, caps.duration_ns));
        for caps in refreshed {
            step(&|| "inherited capabilities".into(), caps.start_ns, caps.duration_ns);
        }
    }
    for (k, frame) in doc.samples.iter().enumerate() {
        for retry in &frame.rediscoveries {
            let label = rediscovered_label(doc, retry).unwrap_or_else(|| "a backend".into());
            let d = &retry.discovery;
            step(&|| format!("sample {}, discovery run again on {label}", k + 1), d.start_ns, d.duration_ns);
            for (j, card) in retry.refreshed.iter().enumerate() {
                let at = |op: &str| format!("sample {}, refreshed GPU {} {op}", k + 1, j + 1);
                step(&|| at("info"), card.info.start_ns, card.info.duration_ns);
                step(&|| at("capabilities"), card.capabilities.start_ns, card.capabilities.duration_ns);
            }
        }
        for (j, reading) in frame.readings.iter().enumerate() {
            let gpu = match ids.iter().position(|id| *id == reading.id) {
                Some(n) => format!("GPU {}", n + 1),
                None => format!("reading {}", j + 1),
            };
            let at = |op: &str| format!("sample {}, {gpu} {op}", k + 1);
            let r = reading;
            step(&|| at("telemetry"), r.telemetry.start_ns, r.telemetry.duration_ns);
            step(&|| at("tuning state"), r.tuning_state.start_ns, r.tuning_state.duration_ns);
            step(&|| at("fan targets"), r.fan_targets.start_ns, r.fan_targets.duration_ns);
        }
    }
}

/// When the last call in the file ended.
pub(super) fn last_end(doc: &v1::Timed) -> u64 {
    let mut last = 0;
    for backend in &doc.backends {
        last = last.max(end_of(&backend.initialization));
        if let Some(d) = &backend.discovery {
            last = last.max(end_of(d));
        }
        for card in &backend.devices {
            last = last.max(end_of(&card.info)).max(end_of(&card.capabilities));
        }
    }
    for poll in &doc.samples {
        for retry in &poll.rediscoveries {
            last = last.max(end_of(&retry.discovery));
            for card in &retry.refreshed {
                last = last.max(end_of(&card.info)).max(end_of(&card.capabilities));
            }
        }
        for reading in &poll.readings {
            last = last.max(end_of(&reading.fan_targets));
        }
    }
    last
}

pub(super) fn end_of<T>(o: &Observation<T>) -> u64 {
    o.start_ns.saturating_add(o.duration_ns)
}

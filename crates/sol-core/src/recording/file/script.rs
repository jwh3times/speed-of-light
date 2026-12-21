//! A checked recording turned into replay scripts.

use super::*;

/// A [`Script`] that stands in for one of a recording's backends.
#[derive(Debug, Clone)]
pub struct BackendScript {
    /// The backend's label, from [`crate::recording::BACKEND_LABELS`].
    pub backend: String,
    pub script: Script,
}

/// Build one script per backend that discovered, from consecutive segments already checked.
pub(super) fn scripts(first: &v1::Timed, later: &[&v1::Timed]) -> Result<Vec<BackendScript>, ScriptError> {
    let observed = first.context == v1::Context::Observed;
    let at = Duration::from_nanos;
    let mut out = Vec::new();
    // Each GPU's pseudonym, with the script and the place in it that answers for it.
    let mut gpus = Vec::new();
    for backend in &first.backends {
        let Some(discovery) = &backend.discovery else { continue };
        let mut script = Script::default();
        let mut found = Vec::new();
        for card in &backend.devices {
            let gpu = script.add_device(card.info.value.clone().into())?;
            gpus.push((card.info.value.id.as_str(), out.len(), gpu));
            found.push(gpu);
        }
        let outcome = discovery.value.map(|_| found.clone()).map_err(BackendError::from);
        script.discover(at(discovery.start_ns), at(discovery.duration_ns), outcome)?;
        // Inherited, these come before the selection below, so they answer only as context.
        for (card, gpu) in backend.devices.iter().zip(&found) {
            let caps = first.capabilities(card);
            let value = caps.value.clone().map(Into::into).map_err(Into::into);
            script.observe(*gpu, at(caps.start_ns), at(caps.duration_ns), Operation::Capabilities(value))?;
        }
        if !observed {
            script.inherit_discovery();
        }
        out.push(BackendScript { backend: backend.name.clone(), script });
    }
    let mut first_sample = None;
    let docs = std::iter::once(first).chain(later.iter().copied());
    for poll in docs.flat_map(|doc| &doc.samples) {
        first_sample = first_sample.or_else(|| poll_start(poll));
        for retry in &poll.rediscoveries {
            // Validation names a backend that discovered, so it has a script.
            let Some(i) = out.iter().position(|b| b.backend == retry.backend) else { continue };
            let script = &mut out[i].script;
            // A GPU first listed here joins the script, so replay can hand it out.
            for card in &retry.refreshed {
                let id = card.info.value.id.as_str();
                if !gpus.iter().any(|&(known, b, _)| known == id && b == i) {
                    gpus.push((id, i, script.add_device(card.info.value.clone().into())?));
                }
            }
            let gpu =
                |id: &str| gpus.iter().find(|&&(known, b, _)| known == id && b == i).map(|&(_, _, gpu)| gpu);
            let d = &retry.discovery;
            let outcome = match &d.value {
                Ok(listed) => Ok(listed.iter().filter_map(|id| gpu(id)).collect()),
                Err(failure) => Err(BackendError::from(*failure)),
            };
            script.discover(at(d.start_ns), at(d.duration_ns), outcome)?;
            for card in &retry.refreshed {
                let Some(gpu) = gpu(&card.info.value.id) else { continue };
                let caps = &card.capabilities;
                let value = caps.value.clone().map(Into::into).map_err(Into::into);
                script.observe(
                    gpu,
                    at(caps.start_ns),
                    at(caps.duration_ns),
                    Operation::Capabilities(value),
                )?;
            }
        }
        for reading in &poll.readings {
            // Validation ties every reading to a discovered GPU.
            let Some(&(_, i, gpu)) = gpus.iter().find(|(id, ..)| *id == reading.id) else { continue };
            let script = &mut out[i].script;
            let (t, s, f) = (&reading.telemetry, &reading.tuning_state, &reading.fan_targets);
            let telemetry = Operation::Telemetry(t.value.clone().map(Into::into).map_err(Into::into));
            script.observe(gpu, at(t.start_ns), at(t.duration_ns), telemetry)?;
            let state = Operation::TuningState(s.value.clone().map(Into::into).map_err(Into::into));
            script.observe(gpu, at(s.start_ns), at(s.duration_ns), state)?;
            let targets = Operation::FanTargets(f.value.clone().map_err(Into::into));
            script.observe(gpu, at(f.start_ns), at(f.duration_ns), targets)?;
        }
    }
    if !observed {
        // Inherited discovery is context: answered, but neither required nor on the clock.
        let start = at(first_sample.unwrap_or_else(|| last_end(first)));
        for backend in &mut out {
            backend.script.select(start..Duration::MAX)?;
        }
    }
    Ok(out)
}

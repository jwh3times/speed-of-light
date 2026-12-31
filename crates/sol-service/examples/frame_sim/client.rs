use crate::simulation::{Change::*, Reading, Simulation, State};
use std::{
    io::{self, Write},
    time::Duration,
};

pub fn report(out: &mut impl Write, r: Reading) -> io::Result<()> {
    let Some(target) = r.target else { return writeln!(out, "[simulated] Disabled") };
    let state = match r.state {
        State::Failed(reason) => format!("Failed ({reason}) — Retry manually"),
        State::Unavailable(remedy) => format!("Unavailable ({remedy})"),
        State::Interrupted(reason) => format!("Interrupted ({reason})"),
        other => format!("{other:?}"),
    };
    let value = |n: Option<f64>| match n {
        None => "n/a".to_owned(),
        Some(v) if v > 0.0 && v < 0.01 => "<0.01".to_owned(),
        Some(v) => format!("{v:.2}"),
    };
    writeln!(
        out,
        "[simulated] {target} {} ms {state} | {} FPS | {} ms ({} intervals)",
        r.time.as_millis(),
        value(r.fps),
        value(r.mean_ms),
        r.intervals
    )
}

pub fn demo(service: &mut Simulation, out: &mut impl Write) -> io::Result<()> {
    report(out, service.read())?;
    let script = [
        (0, Displayed(1)),
        (4, Undisplayed),
        (8, Generated(1)),
        (12, Displayed(2)),
        (16, Displayed(1)),
        (1250, Healthy(1)),
        (1750, Displayed(1)),
        (1800, Primary(2)),
        (1820, Displayed(2)),
        (2100, Lost),
    ];
    service.start("Rally #1", 1, script.into_iter().map(|(ms, e)| (Duration::from_millis(ms), e)));
    let result = (0..9).try_for_each(|_| {
        service.advance();
        report(out, service.read())
    });
    service.stop();
    result?;
    report(out, service.read())
}

pub fn recovery_demo(out: &mut impl Write) -> anyhow::Result<()> {
    use crate::simulation::feeds::{Fault, Hub, Identity};
    let hub = Hub::default();
    let owner = Some(Identity { user: 1, session: 1 });
    let attempts = std::cell::Cell::new(0);
    let target =
        hub.supervise(42, owner, move || {
            attempts.set(attempts.get() + 1);
            match attempts.get() {
                1 => Ok(vec![(Duration::ZERO, CollectorExit)].into_iter()),
                2..=4 => Err(Fault::Transient("collector busy")),
                5 => Ok(vec![(Duration::ZERO, Displayed(1)), (Duration::from_millis(20), Displayed(1))]
                    .into_iter()),
                _ => Err(Fault::Permanent("restore collector access")),
            }
        });
    let mut client = hub.subscribe(owner, target).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let mut last = None;
    // One initial tick, 36 seconds of retries, one recovered tick and a restart.
    for _ in 0..151 {
        hub.advance();
        let batch = client.read().map_err(|e| anyhow::anyhow!("{e:?}"))?;
        let reading = Reading { target: Some("Rally #1"), ..batch.reading };
        if last == Some((reading.state, batch.retry_at)) {
            continue;
        }
        last = Some((reading.state, batch.retry_at));
        report(out, reading)?;
        if let Some(at) = batch.retry_at {
            writeln!(out, "[simulated] retry at {} ms", at.as_millis())?;
        }
        match reading.state {
            State::Failed(_) => {
                hub.identify(target, owner);
                client.retry().map_err(|e| anyhow::anyhow!("{e:?}"))?;
            }
            State::Active => hub.restart(),
            State::Unavailable(_) => break,
            _ => {}
        }
    }
    hub.exit(target);
    Ok(())
}

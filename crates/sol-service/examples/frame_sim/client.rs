use crate::simulation::{Change::*, Reading, Simulation, State};
use std::{
    io::{self, Write},
    time::Duration,
};

pub fn report(out: &mut impl Write, r: Reading) -> io::Result<()> {
    let Some(target) = r.target else { return writeln!(out, "[simulated] Disabled") };
    let state = match r.state {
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

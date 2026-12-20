//! Recording fixtures for the regression tests (#148), shared by sol-core's and sol-service's
//! `tests/regressions.rs`, which include this file by path. Each crate keeps its fixtures in its
//! own `tests/fixtures/recordings/`, beside the tests that replay them.

use sol_core::recording::replay::{Call, Gpu, Script};
use sol_core::recording::{Origin, Recording};
use std::path::Path;

/// A one-GPU fixture's script, checked as `sol recording validate` would check it.
pub fn fixture(dir: &Path, name: &str) -> (Script, Gpu) {
    let recording = Recording::from_json(&std::fs::read(dir.join(name)).unwrap()).unwrap();
    let mut scripts = recording.scripts().unwrap();
    assert_eq!(scripts.len(), 1, "{name} has one backend");
    let script = scripts.remove(0).script;
    let gpus = script.gpus();
    assert_eq!(gpus.len(), 1, "{name} has one GPU");
    (script, gpus[0])
}

/// Where each recorded `call` sits among the GPU's operations, in order.
pub fn positions(script: &Script, gpu: Gpu, call: Call) -> Vec<usize> {
    let observed = script.observed(gpu).unwrap();
    observed.iter().enumerate().filter(|(_, o)| o.value.call() == call).map(|(i, _)| i).collect()
}

/// Every fixture in `dir` is a valid recording with a README row that fills every column, gives
/// its schema, says `simulated` exactly when it is, and names a test in `tests` (the source of
/// the crate's `regressions.rs`) that loads it. Every row names a fixture that exists.
pub fn check_index(dir: &Path, tests: &str) {
    let readme = std::fs::read_to_string(dir.join("README.md")).unwrap();
    let mut listed = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let name = path.file_name().unwrap().to_str().unwrap();
        let summary = Recording::from_json(&std::fs::read(&path).unwrap()).unwrap().summary();
        let row = readme.lines().find(|l| l.starts_with(&format!("| `{name}` |")));
        let row = row.unwrap_or_else(|| panic!("{name} has no row in the fixtures README"));
        let cells: Vec<&str> = row.trim().trim_matches('|').split('|').map(str::trim).collect();
        let [_, source, schema, hardware, synthetic, protects, test] = cells[..] else {
            panic!("{name}: its README row doesn't have the seven columns: {row}");
        };
        let described = [
            ("Source", source),
            ("Hardware", hardware),
            ("Synthetic responses", synthetic),
            ("Protects", protects),
        ];
        for (column, cell) in described {
            assert!(!cell.is_empty(), "{name}: the README's {column} column is empty");
        }
        assert_eq!(schema, summary.schema.to_string(), "{name}: the README's schema column");
        let simulated = summary.origin == Origin::Simulated;
        assert_eq!(hardware == "simulated", simulated, "{name}: the README's hardware column");
        let test = test.trim_matches('`');
        let body = body(tests, test).unwrap_or_else(|| panic!("{name}: no test {test} in regressions.rs"));
        assert!(body.contains(&format!("fixture(\"{name}\")")), "{name}: {test} doesn't load it");
        listed += 1;
    }
    let rows = readme.lines().filter(|l| l.starts_with("| `") && l.contains(".json` |")).count();
    assert_eq!(rows, listed, "every README row names a fixture that exists");
    assert!(listed > 0);
}

/// The body of `fn name()` in `source`: up to the first closing brace in the first column.
fn body<'a>(source: &'a str, name: &str) -> Option<&'a str> {
    let start = source.find(&format!("fn {name}()"))?;
    let rest = &source[start..];
    Some(&rest[..rest.find("\n}").unwrap_or(rest.len())])
}

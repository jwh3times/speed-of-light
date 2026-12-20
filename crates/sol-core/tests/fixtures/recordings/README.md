# Recording fixtures

Small, reviewed, redacted recordings that `crates/sol-core/tests/regressions.rs` replays through
the tuner. How to add one, and what a fixture can and can't prove, is in
[Regression fixtures](../../../../../docs/testing.md#regression-fixtures).

Every fixture here is schema 1, made by `cargo run -p sol-core --example record-fixture --
<scenario> <out.json>`, which records a simulated GPU through the same capture `sol record`
uses. None is evidence about a driver, so none can support a compatibility-matrix entry. The
synthetic responses column uses the [glossary](../../../../../GLOSSARY.md#hardware-diagnostics)'s
term.

| Fixture | Source | Schema | Hardware | Synthetic responses | Protects | Test |
| --- | --- | --- | --- | --- | --- | --- |
| `ignored-power-limit.json` | #148, scenario `ignored-power-limit` | 1 | simulated | The accepted 250 W `set_power_limit` before the second sample | An accepted power limit the driver doesn't keep is reported Not enforced | `an_accepted_but_ignored_power_limit_is_reported_not_enforced` |
| `fan-spin-up.json` | #148 (#95), scenario `fan-spin-up` | 1 | simulated | The accepted 70 % `set_fan_duty` before the second sample | A fan write is Applied once the driver reports its target, though the fans still spin up | `a_fan_target_the_driver_reports_is_applied_while_the_fans_still_spin_up` |

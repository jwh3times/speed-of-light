# Recording fixtures

Small, reviewed, redacted recordings that `crates/sol-service/tests/regressions.rs` replays
through the service. How to add one, and what a fixture can and can't prove, is in
[Regression fixtures](../../../../../docs/testing.md#regression-fixtures).

Every fixture here is schema 1, made by `cargo run -p sol-core --example record-fixture --
<scenario> <out.json>`, which records a simulated GPU through the same capture `sol record`
uses. None is evidence about a driver, so none can support a compatibility-matrix entry. The
synthetic responses column uses the [glossary](../../../../../GLOSSARY.md#hardware-diagnostics)'s
term.

| Fixture | Source | Schema | Hardware | Synthetic responses | Protects | Test |
| --- | --- | --- | --- | --- | --- | --- |
| `temperature-sensor-lost.json` | #148, scenario `temperature-sensor-lost` | 1 | simulated | The startup takeover's `set_fans_auto`, the curve's 50 % `set_fan_duty`, and the handback's `set_fans_auto` | A fan curve hands the fans back to firmware on the third reading in a row with no temperature, and not before | `a_fan_curve_hands_the_fans_back_to_firmware_once_the_sensor_stays_silent` |

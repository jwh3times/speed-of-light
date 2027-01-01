# Distinguish unavailable policy caps from uncapped settings

When the service rejects its config, [ADR 0003](0003-a-bad-service-config-blocks-every-write.md)
allows only recovery operations, but three empty caps look identical to a valid policy with
no limits. For protocol v6, retain the `policy_caps` field and use `null` for the whole
object when the config was rejected. A `null` field inside an available object still
means that the service imposes no cap on that setting.

## Consequences

The sibling `write_policy` reports the startup snapshot even when no GPU is present.
Clients cannot infer the origin from the values. An installed or console-supplied file
can match the defaults exactly, and an explicit override can repeat a file setting.
Report both the origin and any explicit write-policy overrides. A one-time opt-in
never changes the service-wide rule for unverified writes.

All IPC reports of a rejected service config, including device notices and refused writes,
use safe explanations. The policy carries a stable cause (`untrusted`, `unreadable` or
`invalid`). Paths, configuration contents and raw errors belong in the service log.

A rejected config is a valid status result, so a successful status query still exits
with code 0. A missing required field, including an omitted nullable cap, is distinct
from an explicit `null`. Clients report missing or contradictory policy information as
an invalid response, prevent tuning and retain usable monitoring data where possible.

Older clients expect a caps object. Clients must check the protocol version before
making any further requests, including read-only polling, so a mismatch gives an
upgrade message before a client tries to interpret the policy.

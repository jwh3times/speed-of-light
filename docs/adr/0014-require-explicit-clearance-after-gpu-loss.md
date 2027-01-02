# Require explicit clearance after GPU loss

A driver reset can interrupt a write after only some settings have taken effect. Even
when the same GPU returns, its driver and capabilities may have changed, and the last
profile may have contributed to the loss. For #32, the service will persist a
[recovery hold](../../GLOSSARY.md#profiles-and-safety) against that GPU's stable identity
until the user explicitly clears it for that card.

## Consequences

Match the returning card by stable identity. A replacement in the same slot, even one
of the same model, inherits neither the original card's settings nor its hold or
clearance. Keep the missing card's hold.

Recovery restores monitoring. Before tuning can resume, the service must refresh the
card's capabilities and successfully return every fan to firmware control. A confirmed
fanless card needs no handback. While the card is missing, fan control is unknown.
Power and clocks may still differ from stock.

The hold blocks manual tuning, startup profiles and app rules across service restarts.
Returning a reachable GPU to stock or its fans to firmware remains available. Other
eligible GPUs can finish their operations. Report each result separately and leave
successful changes in place. If the service cannot read or trust the recovery records,
it must block tuning on every GPU because it cannot tell which cards were held.

Only a recovered card can be cleared. Each loss gets a new incident ID, which the
service checks alongside the GPU identity on clearance. This prevents a delayed request
from clearing a later hold, even across a restart. Protocol v7 requires matching
clients and service so both understand recovery status, incident IDs, clearance and
refusal reasons. Saved profiles keep their existing schema.

Clearing a hold permits manual tuning under the usual policy and leaves the fans under
firmware control. It makes no GPU writes. The startup profile can apply at the next
normal service start if all other checks pass.

Discard pending confirmations, interrupted app switches and restorations. The user
must explicitly re-enable affected rules. As with a
[lost reply](0013-never-replay-writes-after-reconnect.md), never replay an uncertain write.

The crash guard answers a separate question. Loss of any GPU during the shared stability
window interrupts the trial, so the guard stays tripped even after a graceful stop.
Manual tuning cannot overwrite that trip. Clearing the guard leaves every hold in place,
and clearing a hold leaves the guard alone.

## When persistence fails

Waiting until a GPU disappears to write the first safety record leaves a gap. If that
write fails and the service restarts, the startup profile could run before anyone sees
the warning. Establish a durable safety record before allowing tuning. If a hold cannot
be saved, block tuning across all GPUs, keep the warning visible and retry persistence.
Keep monitoring and safety operations available.

If an unfinished record survives a restart and the service cannot identify which GPU
was lost, hold every GPU covered by that record. This can require unnecessary clearance
after an interruption, but prevents automatic tuning of a potentially affected card.

Unreadable or untrusted records require offline repair by an administrator. Repair
rebuilds trusted records with a hold on every known GPU. Each card still has to
recover and be cleared individually.

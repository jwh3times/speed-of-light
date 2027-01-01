# Never replay a write after reconnecting

If a connection drops before the reply arrives, the service may already have applied
the write. Clients may retry reads automatically, but must report an unknown write
outcome, refresh status and require a new deliberate action before repeating the write.

## Consequences

A successful handshake establishes protocol compatibility. It cannot establish that
the same service instance, policy or GPU selection still applies. Discard pending write
confirmations on disconnect, service restart or policy change. Even an explicit recovery
request must not be silently replayed.

For [application switching](0007-the-gui-switches-profiles-for-applications.md), discard
stale switches and restorations, including those that would run at shutdown. Resume only
from a fresh, valid policy that permits tuning and after checking the crash guard.
Evaluate the applications running now. A lost reply alone must never trigger a repeat
of the uncertain write.

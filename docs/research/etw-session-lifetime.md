# ETW session ownership and completion on Windows

**Keep the component that starts capture alive to finish its own work.**
For [#224](https://github.com/jwh3times/speed-of-light/issues/224), the
[survivor simulation](../../crates/sol-service/prototype-224/NOTES.md#when-the-caller-or-owner-disappears)
assumed a backend could identify the exact capture and account for unfinished operations.
The documented APIs below provide neither an atomic identity check with a stop nor a
way for a successor to recover an earlier controller's lost result. Keep capture
unavailable when either fact is needed and cannot be established.

This review covers ordinary cross-process, real-time Event Tracing for Windows (ETW)
sessions on Windows 11. It excludes private loggers and the NT Kernel Logger.
The linked guest observations were earlier experiments on Windows Server 2025.
No live traces were run for this review.

## Starting and identifying a session

- [StartTraceW](https://learn.microsoft.com/en-us/windows/win32/api/evntrace/nf-evntrace-starttracew)
  starts the session on success. A running session with the same case-insensitive name
  or session GUID causes `ERROR_ALREADY_EXISTS`. Microsoft recommends a stable descriptive
  name and cleaning up one's own orphan. A collision alone cannot establish whose trace
  is running. Refuse capture on collision and leave the existing trace alone. Do not
  carry the disposable trials' random session names into a shipping design or create
  more sessions to bypass a collision.
- [WNODE_HEADER](https://learn.microsoft.com/en-us/windows/win32/etw/wnode-header)
  lets the controller supply a session GUID or have ETW generate one. The
  [controller guide](https://learn.microsoft.com/en-us/windows/win32/etw/configuring-and-starting-an-event-tracing-session)
  identifies the stop target by name or the handle returned at start.
  [ControlTraceW](https://learn.microsoft.com/en-us/windows/win32/api/evntrace/nf-evntrace-controltracew)
  lists `Wnode.Guid` among the input fields but specifies no atomic check that rejects
  a stop if the session has changed. A query leaves time for replacement before the stop.
- The [Windows SDK header](https://github.com/microsoft/win32metadata/blob/0a23c13af1db90043d98f5824f42802332ff113e/generation/WinSDK/RecompiledIdlHeaders/shared/evntrace.h#L295-L307)
  limits `CONTROLTRACE_ID` to the life of the session. A query by name also returns
  that ID in `Wnode.HistoricalContext`, so possessing it cannot prove who started the trace.
  The [stop contract](https://learn.microsoft.com/en-us/windows/win32/api/evntrace/nf-evntrace-controltracew#parameters)
  makes no promise that its numeric value will stay unused. In both
  [guest trials](../../crates/sol-service/prototype-224/NOTES.md#delayed-cleanup), querying
  the expired value returned the replacement's GUID. This was outside the documented
  lifetime. Neither trial sent a delayed stop or established how one would behave.

## Rights and lifetime

[ControlTraceW](https://learn.microsoft.com/en-us/windows/win32/api/evntrace/nf-evntrace-controltracew#return-value)
lists elevated administrators, Performance Log Users and services running as LocalSystem,
LocalService or NetworkService as controllers.
[EventAccessControl](https://learn.microsoft.com/en-us/windows/win32/api/evntcons/nf-evntcons-eventaccesscontrol)
also describes granting rights by GUID. Querying, controlling, consuming real-time events
and enabling providers are distinct permissions. Control rights alone cannot identify
the creator.

[StartTraceW](https://learn.microsoft.com/en-us/windows/win32/api/evntrace/nf-evntrace-starttracew#remarks)
lists explicit stop, reboot, I/O failure and the size limit for non-circular logs as
session endpoints. The [controller guide](https://learn.microsoft.com/en-us/windows/win32/etw/configuring-and-starting-an-event-tracing-session)
says a provider stays enabled if the controller exits without disabling it or stopping
the session. Losing the last reader can leave ETW
[buffering until the limit is reached](https://learn.microsoft.com/en-us/windows/win32/api/evntrace/ns-evntrace-event_trace_properties).
In the [controller crash comparison](../../crates/sol-service/prototype-224/NOTES.md#controller-crash),
the session survived the reader's exit and removal of the temporary service.

## What counts as completion

For [ControlTraceW with EVENT_TRACE_CONTROL_STOP](https://learn.microsoft.com/en-us/windows/win32/api/evntrace/nf-evntrace-controltracew#return-value),
interpret the result for the session the call actually targeted.

| Result | What it establishes |
| --- | --- |
| `ERROR_SUCCESS` | The session stopped and the handle is invalid. |
| `ERROR_MORE_DATA` | ETW already stopped the session. The output buffer was too small. |
| `ERROR_ACTIVE_CONNECTIONS` | A stop is already in progress. Completion remains unconfirmed. |
| `ERROR_WMI_INSTANCE_NOT_FOUND` | The specified session was absent at that check. |
| `ERROR_ACCESS_DENIED` | The caller lacked permission. The session state remains unknown. |

Retire the controller ID on a completed stop, including `ERROR_MORE_DATA`. Never
retry that stop to get better statistics. Keep capture unavailable while a
stop is in progress. A missing name at one instant cannot reserve it for the
next start. Treat a collision on that start as final for the request.

## Provider and reader completion

[EnableTraceEx2](https://learn.microsoft.com/en-us/windows/win32/api/evntrace/nf-evntrace-enabletraceex2)
has a separate wait for provider configuration. Zero timeout returns immediately.
A positive timeout waits for callbacks, and `ERROR_TIMEOUT` gives no cancellation guarantee.
The pinned [PresentMon 2.6.1 enable calls](https://github.com/GameTechDev/PresentMon/blob/95d0312ab564d89f4b98278a3501ba347259f6cb/PresentData/PresentMonTraceSession.cpp#L212-L230)
use zero. Do not count a successful return as evidence of a frame from the target.
Microsoft's [controller guide](https://learn.microsoft.com/en-us/windows/win32/etw/configuring-and-starting-an-event-tracing-session)
recommends disabling providers before stopping. The pinned
[console cleanup](https://github.com/GameTechDev/PresentMon/blob/95d0312ab564d89f4b98278a3501ba347259f6cb/PresentData/PresentMonTraceSession.cpp#L598-L623)
requests provider disablement, calls stop and closes the reader separately.
It clears the stored controller value without reporting the stop result from
that method. A normal console exit alone cannot supply that missing evidence.

The same guide warns that enabling a classic provider in a second session can
divert events from the first. A different session name alone cannot guarantee
another collector keeps receiving its events. Keep checking the other collector's
data and loss reports in coexistence trials.

On the reader side, [CloseTrace](https://learn.microsoft.com/en-us/windows/win32/api/evntrace/nf-evntrace-closetrace)
closes the processing handle from `OpenTrace`. With `ERROR_CTX_CLOSE_PENDING`, queued
events still drain. [ProcessTrace](https://learn.microsoft.com/en-us/windows/win32/api/evntrace/nf-evntrace-processtrace)
can return seconds after a session stops or because the reader cancelled processing.
Reader completion alone cannot confirm session shutdown.

## Consequence for recovery

A [signaled process](https://learn.microsoft.com/en-us/windows/win32/procthread/terminating-a-process)
establishes exit. Its children can continue running. A
[wait timeout](https://learn.microsoft.com/en-us/windows/win32/api/synchapi/nf-synchapi-waitforsingleobject)
does not establish exit. Neither [StartTraceW](https://learn.microsoft.com/en-us/windows/win32/api/evntrace/nf-evntrace-starttracew)
nor [ControlTraceW](https://learn.microsoft.com/en-us/windows/win32/api/evntrace/nf-evntrace-controltracew)
documents a way for a successor to retrieve a lost call result or prove that no earlier
request can still take effect. [QueryAllTracesW](https://learn.microsoft.com/en-us/windows/win32/api/evntrace/nf-evntrace-queryalltracesw)
reports visible sessions. Neither its statistics nor the documented
[trace information classes](https://learn.microsoft.com/en-us/windows/win32/api/evntrace/ne-evntrace-trace_query_info_class)
provide that history. The simulated outcome where a backend certifies that a queued
start was discarded therefore remains hypothetical.

- **Caller lost, controller alive.** Retire the old caller's request. Keep the actual
  operation and its result in the controller, independently of the caller's
  [cancelled wait](https://learn.microsoft.com/en-us/dotnet/api/system.threading.tasks.task.waitasync?view=net-10.0).
  Require its completion, fresh evidence of absence and a new request before
  attempting an exclusive start. Keep the wait off the fan loop, as required
  by [#224](https://github.com/jwh3times/speed-of-light/issues/224)'s
  [parent specification](https://github.com/jwh3times/speed-of-light/issues/24).
- **Controller silent or lost.** If the result is unknown, leave the session alone.
  Do not adopt a trace, retry a stop or start a replacement based on a process exit,
  an empty query, a name or a saved ID. Report capture unavailable with no samples.
  The reviewed contracts do not justify automatic recovery in this case.

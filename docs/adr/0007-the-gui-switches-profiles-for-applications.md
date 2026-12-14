# The GUI, not the service, switches profiles for applications

App rules (#19) are carried out by the tray GUI, not the service. The GUI runs unelevated in the
user's session. It polls the process list, and when an application with an app rule starts, it
sends the same `ApplyProfile` request a click on *Apply* sends. When the application exits, it
sends the profile that was in effect before. The rules live with the user's profiles in their own
folder. Every switch still goes through the service, which checks policy caps, the compatibility
matrix and the crash guard, so the GUI gains no write the user couldn't already make by hand. The
cost: nothing switches while the tray isn't running.

## Considered options

- **The service watches and switches.** Switching would also work with the tray closed, and the
  service could use ETW process events instead of polling. But ADR 0002 says the service trusts
  only administrator-owned state. The rules and every profile they name would need
  administrator-owned copies, as the startup profile has, along with new requests to manage them
  (a protocol bump) and an administrator prompt for every rule change. The trust model would
  have to stretch to cover state the user changes often, and most of the benefit goes to users
  who close the tray.
- **ETW or WMI process-start events in the GUI.** The kernel process provider and
  `Win32_ProcessStartTrace` both need an administrator. A process snapshot every 2 seconds needs
  no rights and also sees exits.

## Consequences

- Quitting the tray switches back first. A GUI that is killed leaves the application's profile
  applied, the same as a profile the user applied by hand.
- A manual apply or reset by any client ends the current switch, and the application's exit then
  changes nothing, so the GUI doesn't undo a choice the user made. The GUI can only tell a change
  by hand from a service restart while it stays connected, so a reconnect checks from scratch: if
  a matched application still runs then, its profile is applied again.
- Going back to the startup profile means sending it again, and the service keeps its own copy,
  which the user's file of the same name may no longer match. So the GUI reads that copy,
  `startup-profile.toml` in the service's state folder, which Users may read. This is the one
  file of the service's the GUI reads, an exception to ADR 0004's "only through the documented
  protocol". It only reads it, and what it sends back is an ordinary `ApplyProfile`.

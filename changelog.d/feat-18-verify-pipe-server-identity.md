### Added

- `sol` and the GUI now check who serves the service's pipe before sending anything, even the
  handshake. On `\\.\pipe\speed-of-light` they trust only a pipe owned by SYSTEM or
  Administrators, which no standard user can create. A process that takes the name while the
  service is stopped, another user's process, or a low-privilege service account is refused as an
  impostor, and nothing is sent to it. `sol` exits with an error naming the impostor's process ID
  and account. The GUI shows *Something else is answering as the Speed of Light service*, with
  that process to end in Task Manager, offers no install, and connects by itself once the real
  service answers (ADR 0006, `docs/adr/0006-clients-trust-only-an-admin-owned-pipe.md`) (#18)
- Clients open the pipe for identification only, so whatever serves it can't act as the client,
  even an elevated `sol`. A service running elevated or as SYSTEM makes Administrators the owner
  of its pipe explicitly, so a local default-owner policy can't make it look like an impostor.

### Changed

- A console `sol-service run` started without elevation needs its own pipe: use
  `--pipe \\.\pipe\<name>` for the service and the same `--pipe` for `sol` and `sol-gui`. On the
  default pipe, clients refuse a server no administrator owns. A custom pipe also trusts a server
  running as your own account. The README's quick start now uses `--pipe \\.\pipe\sol-dev`.
- If a client can't read who owns the pipe, it refuses the pipe as unverified and says so, rather
  than reporting the service as unreachable.

# Security

## Reporting

Please report vulnerabilities privately through GitHub Security Advisories on this repository,
not in public issues.

## Threat model

`sol-service` runs elevated and can change GPU power, clocks and fans. What protects it:

- **Pipe DACL.** `\\.\pipe\speed-of-light` grants full access to SYSTEM and Administrators,
  and read/write to Interactive Users (the person at the keyboard, including unelevated). It
  doesn't admit network logons or other service accounts, and remote clients are rejected.
  Any program the interactive user runs can therefore change GPU settings within the safety
  policy. That's the same trust level as Afterburner, made explicit here. Once the service is
  installed, it accepts those requests from boot, for whoever is signed in; whether writing
  requests should need an administrator is open in #34.
- **Admin-only binary.** `sol-service install` registers the service as LocalSystem and points
  it at a copy of `sol-service.exe` in `%ProgramFiles%\SpeedOfLight`, never at the folder it was
  run from, so a standard user can't replace what the service runs.
- **Admin-owned state.** `install` and `sol-service set-startup-profile` (both elevated) make
  Administrators the owner of `%ProgramData%\SpeedOfLight` and give it a protected ACL (SYSTEM
  and Administrators full control, Users read, nothing inherited), even if a standard user
  created the folder first. The service reads its service config and its startup profile only
  from the copies kept there. A startup profile a non-administrator could change is skipped. A
  service config a non-administrator could change, or that can't be read or parsed, blocks every
  write except a return to stock (`sol reset`, `sol fan auto`) until it is fixed, so a tampered
  file can't lift the policy caps. See
  [ADR 0002](docs/adr/0002-service-trusts-only-admin-owned-state.md) and
  [ADR 0003](docs/adr/0003-a-bad-service-config-blocks-every-write.md).
- **Anti-squatting.** The service creates the pipe with `FILE_FLAG_FIRST_PIPE_INSTANCE`, so it
  refuses to start if another process already owns the name. That stops it from serving
  alongside an impostor.
- **Server identity.** Before a client sends anything, even its handshake, it reads the owner of
  the pipe it opened. On `\\.\pipe\speed-of-light` it goes on only if SYSTEM or Administrators
  owns the pipe, which no non-administrator can arrange. A custom `--pipe` (a console session)
  may also be owned by the client's own account. Anything else is an impostor: a non-admin
  process that took the name while the service was stopped, another user's process, or a
  low-privilege service account. The client refuses it, sends nothing, and names its PID and
  account. An elevated server owns its pipe as Administrators explicitly, whatever the local
  default-owner policy says. Clients open the pipe for identification only, so a server can't
  act as the client, even an elevated one. A process running as an administrator or as SYSTEM
  can pass the check, but such an attacker already controls the machine and is out of scope.
  An external client that opens the pipe itself must run the same check before sending
  anything. See [ADR 0006](docs/adr/0006-clients-trust-only-an-admin-owned-pipe.md).
- **Input limits.** Messages are capped at 1 MiB. Malformed JSON gets an error response.
  Profiles are strictly validated (unknown keys, ranges, schema version) before anything else
  happens. Every value is range-checked against the driver's reported limits.
- **No kernel driver.** Only vendor user-mode APIs (NVML). Nothing ring-0 ships with this
  project.
- **Hardware reports are redacted.** `sol doctor` replaces GPU UUIDs with a hash.

## Known gaps

- Release binaries aren't signed yet.

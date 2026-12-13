# Clients trust only an admin-owned pipe

Before a client sends anything, even `Hello`, it reads the owner of the pipe it opened, through its
own handle (#18). On the default pipe it goes on only if the owner is SYSTEM or Administrators. A
custom `--pipe` also accepts a pipe owned by the client's own user. Anything else is an impostor:
the client refuses it, sends nothing, and names the server's PID and account. A non-administrator
can't create an object owned by SYSTEM or Administrators, so a non-admin process that takes the
pipe name while the service is stopped can't pass. This is the same rule ADR 0002 applies to files:
trust only what administrators own.

## Considered options

- **Check the server process's token or image path** (`GetNamedPipeServerProcessId`, then
  `OpenProcessToken` or `QueryFullProcessImageNameW`), as the roadmap first proposed. An
  unelevated client can't open a LocalSystem service's process at all: `OpenProcess` with only
  `PROCESS_QUERY_LIMITED_INFORMATION` returns access denied. So the check would fail for the
  ordinary case, the unelevated GUI or `sol` talking to the installed service.
- **Check the server's integrity level.** LocalService and NetworkService run at System integrity,
  so a compromised low-privilege service would pass.
- **Warn and continue on a mismatch.** By the time the user reads the warning, the request has
  already reached the impostor.
- **An opt-out flag or environment variable for development.** Anything that can run as the user
  can set one. A custom pipe owned by the user's own account is accepted instead: a process
  running as that user gains nothing it doesn't already have.

## Consequences

- When the server is elevated or SYSTEM, it sets the pipe's owner to Administrators explicitly.
  The owner then doesn't depend on the local policy for objects created by administrators, which
  can make it the admin's own account.
- An unelevated `sol-service run --simulate` on the default pipe is refused by every client.
  Development and tests use a custom pipe.
- An attacker with administrator or SYSTEM rights is out of scope. They already control the
  machine and the service.
- External clients that open the pipe themselves must run the same check. `SECURITY.md` says so.

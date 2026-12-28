# Guard

These rules supplement the shared rules in `scripts/guard.mjs`. Each `##` heading is one
setting, defined in `.agents/skills/open-pr/settings/guard.md`.

Under `AGENTS.md` rule 5, obtain the user's permission before running any command listed
under **Ask commands**. This includes service installation, removal and startup profile
changes even with `--simulate`.

Claude Code prompts on `ask`. Codex skips untrusted hooks and lets an `ask` decision through
without prompting even when the hook is trusted. In Codex, ask the user directly and wait
for approval before calling the tool. During a delivery run, the guard turns `ask` into
`deny` for the session running it and its subagents.

## Deny commands

- `^npx (-y |--yes )?skills update\b` — it leaves `.claude/skills/` linked to its source instead of
  copied. Re-run the install commands in the `shared-skills` block of `AGENTS.md` instead.

## Ask commands

- `^(sol|cargo run\b.*\s--)( --?[\w-]+( [^-\s]\S*)?)* selftest\b.*\s--write\b` — it writes every
  control on a real GPU to produce matrix evidence. Ask first, and check no other tuning tool is
  running (`sol probe` lists them).
- `^(sol|cargo run\b.*\s--)( --?[\w-]+( [^-\s]\S*)?)* (apply|reset|fan)\b` — it changes clocks,
  power or fans on whichever GPUs the service manages, which are real ones unless the service was
  started with `--simulate`.
- `^(sol-service|cargo run\b.*\s--) run\b(?!.*\s--simulate\b)` — it starts the service against real
  GPUs, with the fan loop writing duties. Use `--simulate <N>` unless the user asked for real
  hardware.
- `^(sol-service|cargo run\b.*\s--) (install|uninstall)\b` — it registers or removes the
  `SpeedOfLight` Windows service, which starts at boot as LocalSystem and drives real GPUs unless
  installed with `--simulate`, and uninstalling a real install resets every GPU to stock. Ask
  first, even with `--simulate`.
- `^(sol-service|cargo run\b.*\s--) set-startup-profile\b` — it changes or removes the profile
  the installed service applies to its GPUs at every start, real ones unless it was installed
  with `--simulate`. Ask first.

## Protected paths

- `^report\.json$` — a hardware report captured with `sol doctor -o`, not regenerable without the
  machine it came from.

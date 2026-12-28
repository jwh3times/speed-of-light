# Development flow

The flow itself is `.agents/skills/open-pr/settings/dev-flow.md`, and `AGENTS.md` summarizes it.
This file holds what this repository adds.

## Hardware writes are never part of a phase

`AGENTS.md` rule 5 applies in every phase. Get the user's permission before running
`sol selftest --write`, `sol apply`, `sol reset`, `sol fan` or a real (non-`--simulate`) service.
The same applies to installing or uninstalling the service and changing its startup profile,
even with simulated GPUs or through the GUI.

In Codex, ask the user directly and wait for approval before invoking the tool. Codex
lets the [guard's](guard.md) `ask` decision through without prompting. Record any required
hardware run as a [human follow-up](human-follow-up.md).

## After the pull request opens

`/open-pr` stops once the PR is open. Merging and its follow-ups are in `docs/agents/merging.md`.

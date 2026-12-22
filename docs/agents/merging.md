# Merging

From an open pull request to a merged, released and packaged version. What CI runs is in
`open-pr.md`; this file holds the steps around a merge and what has gone wrong.

## Before merging

- **Bound every wait on checks.** A check can stay `pending` in `gh pr checks` (and `IN_PROGRESS` in
  `statusCheckRollup`) after its job finished, so `gh pr checks --watch` hangs. When the run reads
  `completed` and one check is still pending, read the job directly
  (`gh api repos/jwh3times/speed-of-light/actions/jobs/<id>`): merge when it has a `conclusion` of
  success and the PR's `mergeStateStatus` is `CLEAN`.
- **`BLOCKED` with every check green is usually a new CodeQL alert.** The `main` ruleset blocks a
  merge on any new alert (errors and warnings, or medium security severity and up), and neither
  `gh pr view` nor GraphQL says why. Query the PR's head ref, not its merge ref:
  `gh api "repos/jwh3times/speed-of-light/code-scanning/alerts?ref=refs/pull/<N>/head&state=open"`,
  and read the `CodeQL` check run's summary ("1 new alert…"). A job with no `permissions:` of its
  own, in a workflow with no top-level block, raises `actions/missing-workflow-permissions`; both
  workflows set one, so a new workflow needs it too.
- **A new alert is a stop for `land`.** Fixing it is a branch change, and dismissing it is the
  user's call. On PR #37, `rust/access-invalid-pointer` (high) blocked the merge with every
  required check green: it flagged three raw-pointer reads in `trust.rs`'s ACL walk, on pointers
  that Win32 out-parameters (`GetNamedSecurityInfoW`, `GetAce`) fill and that start as
  `null_mut()`. It cleared with no dismissal once each system-returned pointer became a `NonNull`
  before use, ACE fields were read with `read_unaligned` at offsets checked against the ACE's
  `AceSize`, and each SID was validated (`IsValidSid`, `GetLengthSid` within the entry).
- **An alert in a vendored library is dismissed, not patched.** On PR #89,
  `js/prototype-pollution-utility` (medium) on uPlot's own `assign()` helper in
  `crates/sol-gui/ui/vendor/uPlot.esm.js` blocked the merge with every check green. The file is
  kept as published and `scripts/check-vendored.mjs` checks its hash, so editing it is no remedy.
  The maintainer dismissed it as won't fix once every key of the options object `ui/history.js`
  passes to uPlot was checked to be fixed there (the core supplies only values). Re-vendoring a
  new uPlot can raise it again on new lines: check the keys again before asking for the dismissal.
- **No `CodeQL` check on the head at all also blocks**, as on a PR opened before CodeQL default
  setup was configured. Closing and reopening the PR does not start an analysis; a new commit does
  (`git commit --allow-empty`).
- **The `rust` job runs on `windows-latest`** and takes longer than the ubuntu jobs; a cold cache
  (a `Cargo.lock` change) adds a few minutes. It is the only job that builds the workspace.

## Merging several PRs

`main` requires branches up to date, and auto-merge is disabled for the repository (`--auto` is
refused). Once one PR merges, the next shows `BEHIND`: `gh pr update-branch <n>`, poll
`mergeStateStatus` until `CLEAN`, then `gh pr merge <n> --merge`.

- **PRs merge in any order.** No branch names a version or edits `CHANGELOG.md`: each writes at
  most its own `changelog.d/<branch-slug>.md` fragment
  ([ADR 0001](../adr/0001-stamp-changelog-on-tag.md)), and a merge that adds none (a Dependabot or
  shared-skills PR) gets its section from its PR title, so open PRs don't collide over the
  changelog.
- **Wait for the stamp before updating the next branch.** About a minute after each merge, the
  release workflow's `tag` job pushes a `chore(release): v<x.y.z> [skip ci]` commit that moves
  `main` again. Run `gh pr update-branch` after that, or the branch needs a second update and a
  second CI run.
- **A shared-skills PR's branch can be rewritten under you.** `chore/take-skills`, opened by
  `app/release-stamper`, belongs to the Consumers workflow in `jwh3times/skills`, which (its PR
  body says) rewrites the branch from this repository's `main` whenever a run has something to
  sync. On PR #103, within a minute of `gh pr update-branch 103`, the head became a fresh
  single-parent commit on the current `main` that took a newer `jwh3times/skills` commit (24
  files instead of 18), and the update-branch merge was gone. A rewrite can carry new content, so
  a moved head there needs the user's approval again before the merge, as for any other PR.

## After the merge

**Find the release run by commit.** Select the `Release` run whose `headSha` is the merge commit
(`gh run list --workflow release.yml --json databaseId,headSha,status,conclusion`); right after a
merge, `--limit 1` can return the previous one. Its `tag` job stamps the merge's section into
`CHANGELOG.md`, deletes its fragment, pushes the stamp commit as the release App's bot, tags the
merge commit and creates the GitHub Release. Confirm with `git tag --points-at <merge commit>`: the
tag is on the merge, not on `main`'s new tip. A run whose stamp found `main` moved ends green with a
notice and skips `package`; the next merge's run releases and packages both.

**Then the `package` job** builds each released tag on Windows from the tag itself and uploads
`speed-of-light-v<x.y.z>-windows-x64.zip` and `SHA256SUMS.txt` to its Release. Confirm with
`gh release view v<x.y.z> --json assets --jq '.assets[].name'`. Its "The binaries report the tag"
step fails when `sol --version`, `sol-service --version` or `sol-gui --version` does not print the
tag's version, which means the version stamping (`scripts/check-cargo-version.mjs --set`) did not
reach the build. A failed `package` job leaves the Release without its zip: re-run that job;
`--clobber` replaces any partial upload.

**A 401 at "Create release App token" is a stale key.** The release App (`release-stamper`) is
shared with other repositories, so deleting one of its private keys in the App's settings breaks
every repository whose `RELEASE_APP_PRIVATE_KEY` still holds it: the `tag` job's first step fails
with `A JSON web token could not be decoded`, and nothing is stamped, tagged or packaged. On
2026-12-18 this held up v0.17.0. The owner sets the secret, an environment secret of `release`
(`releases.md`), to the App's current key; then re-run the failed job. The stamp starts from
`main`'s tip, so the re-run releases every merge still untagged.

**Tags are permanent.** The `Version tags` ruleset blocks updating or deleting any `refs/tags/v*`
tag, with no bypass actor (`gh api repos/jwh3times/speed-of-light/rulesets/<id>`, the id from
`gh api repos/jwh3times/speed-of-light/rulesets`), so a mis-stamped tag can't be moved or deleted.

**The stamp commit runs no workflow.** Its `[skip ci]` keeps CI and `Release` off it, so its CodeQL
analysis is the only run it shows. The site deploy belongs to the merge's Release run.

## `CHANGELOG.md`

No branch writes its sections: the release workflow stamps each merge's section, and the changelog
check fails a branch that adds, removes or renumbers a section or adds entries to `Unreleased`.

## Release workflow

`release.yml`

## Deploys

- In `release.yml`, inspect **Deploy download site** on the merge's Release run. A green
  release alone does not confirm deployment. Read the job summary for the deployed tag
  or a stale release skip. The **Deploy static assets** log gives the workers.dev URL.
  Expect a skipped job when nothing was released or the newest package did not upload.
  On failure report the step and job URL. Once the cause is fixed, the maintainer can
  retry that job alone for the latest release with `gh run rerun --job JOB_ID` using the
  numeric job ID from the URL. Leave tagging and packaging alone.

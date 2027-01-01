# Releases

## Scheme

stamp-on-tag — `.github/workflows/release.yml` tags every merge to `main`
`v<major>.<minor>.<build>` with a GitHub Release, and its `package` job attaches the Windows x64
zip built from the tagged merge commit, with `SHA256SUMS.txt`. Each branch's entries live in its
own `changelog.d/<branch-slug>.md` fragment; the workflow stamps them into the merge's dated section
and tags the merge commit (`changelog.d/README.md`;
[ADR 0001](../adr/0001-stamp-changelog-on-tag.md)). `Unreleased` stays an empty placeholder.
`v0.0.0` marks the initial commit, which predates the scheme and has no section.

The release App's private key, `RELEASE_APP_PRIVATE_KEY`, is an environment secret of the
`release` environment, and the workflow's `tag` job declares `environment: release`. The
environment's deployment-branch policy admits only `main`, so a workflow on another branch cannot
read the key, as it could a repository secret. The environment, its policy and the secret are set
in repository settings, not in code.

## Download site

After the Windows package matrix finishes, the `site` job checks out the newest tag this run
published if its ZIP uploaded successfully, even if an older package failed. Only the newest
entry sets the [matrix output](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax#jobsjob_idoutputs).
The job downloads that release's `SHA256SUMS.txt`, stamps a temporary page, replaces
the preview in the runner checkout and runs the pinned Cloudflare CLI (`cf`). Passing
`site` to `deploy` builds only the static assets, without a Worker script or a separate
bundler. Keep `cloudflare.config.ts` free of imports so no local package install is needed.
Only pushes to main trigger Release. Site jobs queue separately and skip superseded tags
so a late build or retry cannot roll back a newer deployment.

For a local dry run, copy the pinned `npx` command from **Deploy static assets**, append
`--dry-run` and run it from the repository root (`npx --yes cf@1.4.0 deploy site --dry-run`).
Compare the assets under `.cloudflare/output/` with `site/`. Check that the Worker is
`speed-of-light`, its compatibility date is `2026-12-01`, `workersDev` is true and
`previewUrls` is false. After a release, verify the deployed tag and the address
`speed-of-light.jerryholland00.workers.dev` in the site job.

Configure the GitHub `site` environment to allow only the `main` branch before deployment.
Keep `CLOUDFLARE_API_TOKEN` (Workers Scripts edit on the chosen account) and
`CLOUDFLARE_ACCOUNT_ID` exclusively in that environment. Only the deploy step receives them.
The Web Analytics site token in the HTML is public and separate. A site failure leaves the
release intact. Check the site job itself and follow [the retry procedure](merging.md#deploys).

## Version file

`VERSION` — the bare `<major>.<minor>.<build>` release line. `Cargo.toml`'s
`[workspace.package].version` names the same line (`scripts/check-cargo-version.mjs`, run by CI's
`agents` job); the release build sets it to the tag's full version, so the binaries report it. It
starts at `0.1.0`. Merges never edit it: its build is a floor, so it stays `x.y.0` while each
merge's tag carries the build (`node scripts/next-version.mjs`). Only a new release line changes it,
through the Bump command.

## Bump command

`node scripts/check-cargo-version.mjs --set <version> && cargo update --workspace` — writes
`VERSION` and the Cargo workspace version, then refreshes the workspace crates' entries in
`Cargo.lock` (no other dependency moves). Running it twice with the same version changes nothing
the second time.

## Ask before bumping

when ambiguous

## Skipped tags

none

- **Ignore:** `v0.0.0`

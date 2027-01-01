# Contributing

## The most valuable contribution: hardware reports

You don't need to write code. If you have a GPU, see "Help verify your GPU" in the README.
Every report on a new card, driver or laptop extends the compatibility matrix for everyone.

## Code

1. Read [AGENTS.md](AGENTS.md). It lists the rules every change follows. The short version:
   - all writes go through `sol_core::tuner`;
   - backends stay thin;
   - missing sensors are `None`;
   - fans fail towards cooling;
   - tests never write to real hardware.
2. Run the same checks as CI's `rust` job.

   ```sh
   cargo fmt --all --check
   cargo clippy --workspace --all-targets --locked -- -D warnings
   cargo test --workspace --locked
   ```

   The formatting check leaves files unchanged. Run `cargo fmt --all` locally to fix formatting.

   CI's `agents` and `changelog` jobs check the repository scripts, docs and download page
   using the `node` commands in AGENTS.md. Run `node scripts/site.mjs check` after changing
   the page or its assets.
   Describe a user-visible change in a `changelog.d/` fragment, never in `CHANGELOG.md` itself
   ([changelog.d/README.md](changelog.d/README.md)).
3. A new safety behaviour needs a test that fails without it, and a row in
   [docs/safety.md](docs/safety.md).
4. A new backend implements `sol_core::GpuDevice`. Its tests run against fakes, plus an
   `#[ignore]`d read-only live probe.

## License of contributions

This project is licensed under [AGPL-3.0-only](LICENSE). By opening a pull request, you agree
that your contribution is licensed under the same terms (inbound = outbound). Sign off your
commits (`git commit -s`) to certify the [Developer Certificate of Origin](https://developercertificate.org/).

## Compatibility matrix changes

Each new entry needs evidence: a hardware-report issue link, or `sol selftest` output in the
PR. See [docs/compat-matrix.md](docs/compat-matrix.md).

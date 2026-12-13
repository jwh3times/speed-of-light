### Security

- The release App's private key, `RELEASE_APP_PRIVATE_KEY`, moves from a repository secret, which
  a workflow on any branch could read, to an environment secret of `release`, whose
  deployment-branch policy admits only `main`. The release workflow's `tag` job declares
  `environment: release` to read it; the workflow's header and `docs/agents/releases.md` say where
  the key lives and why

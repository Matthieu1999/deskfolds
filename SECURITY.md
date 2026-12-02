# Security

## Reporting a vulnerability

Please report it privately: on GitHub, open the **Security** tab of this
repository and click **Report a vulnerability**. Do not open a public issue.

Only the latest release is supported: a fix comes as a new version, which
Settings > About & advanced > **Check for updates** installs.

## How deskfolds is built and updated

- Releases are built and published by GitHub Actions
  (`.github/workflows/release.yml`) from a version tag on `main`, never from a
  personal PC. Each release publishes `deskfolds-Setup-<version>.exe` and its
  SHA-256.
- **Check for updates** only runs when clicked. It talks to github.com over
  https only, and starts a downloaded installer only if it matches the SHA-256
  published with it.
- The installer installs for the current user only, with no administrator
  rights.
- deskfolds loads Windows DLLs from System32 only, never from its own folder.
- Before each push, `.githooks/pre-push` runs clippy, the tests, a secret scan
  (gitleaks), `cargo audit` and the release build with its installer.
  Dependabot alerts watch the dependencies.

# Security

## Reporting a vulnerability

Please report it privately: on GitHub, open the **Security** tab of this
repository and click **Report a vulnerability**. Do not open a public issue.

Only the latest release is supported: a fix comes as a new version, which
Settings > About & advanced > **Check for updates** installs.

## How deskfolds is built and updated

- Releases are built by `scripts/release.ps1` on the maintainer's PC, from a
  `main` that matches GitHub, whose commit passed the pre-push checks. The
  script removes the PC's paths from `deskfolds.exe` and refuses an exe that
  still holds one, needs the Visual C++ runtime or could load DLLs from its
  own folder. It signs `deskfolds-Setup-<version>.exe` with the release key
  (ECDSA P-256), whose private half stays with the maintainer, and publishes
  it with its signature.
- **Check for updates** only runs when clicked. It talks to github.com over
  https only, and starts a downloaded installer only if it carries a valid
  signature from the release key built into deskfolds
  (`installer/release-key.pub`): a release changed on GitHub by anyone else
  is refused.
- The installer installs for the current user only, with no administrator
  rights.
- deskfolds loads Windows DLLs from System32 only, never from its own folder.
- Before each push, `.githooks/pre-push` runs clippy, the tests, a secret scan
  (gitleaks), `cargo audit` and the release build with its installer.
  Dependabot alerts watch the dependencies.

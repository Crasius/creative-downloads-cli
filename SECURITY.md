# Security policy

## Reporting a vulnerability

Please do not open a public issue for a security problem. Report it privately on GitHub
(Security, Report a vulnerability) or send it to `support@creative-downloads.com` with the subject
"cdl security". Name the affected version (`cdl --version`), the steps to reproduce and the impact
you expect. We answer within five working days and keep you informed until the fix ships.

## How cdl handles credentials

- `cdl` signs in with OAuth 2.0 (authorization code with PKCE, or the device authorization grant) as the
  public client `cli`. The client has no secret, so the repository and the binary hold none.
- The refresh token rests only in the operating system's credential store (Windows Credential Manager,
  the macOS Keychain, the Secret Service on Linux). Access tokens stay in memory.
- In CI, `CDL_REFRESH_TOKEN` or `CDL_TOKEN` supply the credential; `cdl` never writes them anywhere.
- Credentials never appear in logs, error messages or `--output json` results, except in two
  commands that exist to print one: `cdl auth token` prints the stored token, and
  `cdl token create` prints the new personal access token once. Treat their output as a secret.

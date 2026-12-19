# Authentication

`cdl` signs in with the Creative Downloads identity provider (OpenID Connect) as the public OAuth
client `cli`. The client has no secret.

## Interactive sign-in

```sh
cdl auth login            # opens the browser (authorization code with PKCE, loopback redirect)
cdl auth login --device   # prints a code to confirm on any device (device authorization grant)
cdl auth status           # shows the account, its roles and where the sign-in rests
cdl auth logout           # revokes the sign-in and removes it from the credential store
```

The refresh token rests in the operating system's credential store under the service name `cdl` and
the profile name: Windows Credential Manager, the macOS Keychain, or the Secret Service (GNOME Keyring,
KWallet) on Linux. Access tokens are kept in memory only.

## Pipelines

A pipeline has no browser and usually no credential store. Use one of these environment variables.
The first one that is set applies:

| Variable | Use |
|---|---|
| `CDL_TOKEN` | A personal access token (`cdl_pat_...`), the recommended way. `cdl` sends it as the bearer token and never refreshes or stores it. A ready OAuth access token also works (short-lived; for tests and one-off scripts). |
| `CDL_REFRESH_TOKEN` | An offline refresh token. `cdl` exchanges it for access tokens in memory and never stores it. |

### Personal access tokens

A personal access token acts as you, but only with its scopes, and it expires on a set date (1 to
366 days). Create, list and revoke tokens with your own sign-in:

```sh
cdl token create --name "GitLab release job" --scope creations:read --scope packages:publish
cdl token list
cdl token revoke <id> --yes
```

`cdl token create` prints the secret once. The server keeps only a hash of it. `--expires-in <days>`
sets the lifetime (90 days if you do not give it); `--expires-at <date>` sets the expiry date.

| Scope | Grants |
|---|---|
| `creations:read` | Read creations, variants, access settings, versions, files and statistics; includes `publisher:read` |
| `creations:write` | Change and delete creations, variants and access settings; includes `creations:read` |
| `packages:publish` | Upload builds and publish them as versions; includes `creations:read` |
| `communities:read` | Read communities and posts |
| `communities:write` | Change communities and write posts; includes `communities:read` |
| `publisher:read` | Read your publisher profile |
| `publisher:write` | Change your publisher profile; includes `publisher:read` |

A personal access token can never manage tokens, your account, billing or plans. The `cdl token`
commands therefore refuse to run when `CDL_TOKEN` holds a personal access token. `cdl auth status`
shows when a personal access token is in use, with its first 12 characters only.
`docs/ci.md` shows the scopes for a pipeline job.

### Offline refresh tokens

An offline refresh token carries all the rights of your account. Prefer a personal access token.
Create an offline refresh token once on your own machine and store it as a masked CI secret:

```sh
cdl auth login --offline
cdl auth token --refresh-token   # prints the offline refresh token; put it into the CI secret
```

An offline token stays valid while it is used at least every 30 days. `cdl auth logout` deletes the
token that the credential store holds for the profile and asks the identity provider to revoke it.
When the provider does not answer or does not revoke it, the command still signs out, says "the
token was deleted, not revoked" and prints `"revoked": false` with `--output json`; the token may then
stay valid. A later `cdl auth login` replaces the stored token without revoking the old one. To
revoke the token of a pipeline for sure, remove the offline access of the `cli` application in the
account console of the identity provider.

## Profiles

`production` and `local` are built in. Add another environment (the addresses are examples):

```sh
cdl config set staging --api-url https://api.example.test \
  --issuer https://auth.example.test/realms/CreativeDownloads
cdl --profile staging auth login
```

`CDL_PROFILE`, `CDL_API_URL`, `CDL_ISSUER` and `CDL_CLIENT_ID` override the profile for one call.
The API and issuer addresses must use `https`. Plain `http` is allowed only to `localhost` and
loopback addresses, for a local development stack.

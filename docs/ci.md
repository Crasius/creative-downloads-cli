# CI pipelines

A pipeline job publishes a build with `cdl publish` and can then announce the new version with
`cdl post apply`. This page shows the setup for GitLab CI and GitHub Actions.

## One-time setup

Use a personal access token. It acts as you, but only with the scopes that you give it, and it
expires on a date that you set.

1. On your own machine, sign in and create a token with the scopes that the job needs:

   ```sh
   cdl auth login
   cdl token create --name "GitLab release job" --expires-in 180 \
     --scope creations:read --scope packages:publish --scope communities:write
   ```

   `cdl` prints the secret (`cdl_pat_...`) once. Copy it now: nobody can show it again.

2. Store the secret as a masked, protected CI secret named `CDL_TOKEN`.
3. Store the IDs the job needs as CI variables, for example `CDL_CREATION`, `CDL_VARIANT` and
   `CDL_COMMUNITY`. `cdl creation list`, `cdl variant list <creation-id>` and `cdl community list`
   show them. `cdl creation list --shared-files` shows your shared files.

### Scopes for a pipeline job

| Job | Scopes |
|---|---|
| Publish a build (`cdl publish`) | `creations:read`, `packages:publish` |
| Read posts, the tiers and the collections of a community (`cdl post list`, `cdl post apply --dry-run`) | `communities:read` |
| Write posts and upload their media (`cdl post create`, `cdl post update`, `cdl post apply`) | `communities:write` |
| Publish a build and post about it (`cdl publish`, `cdl post apply`) | `creations:read`, `packages:publish`, `communities:write` |

`communities:write` includes the reads of `communities:read`. The media upload of a post (`POST
/media`) needs `communities:write` too.

Give a job only the scopes that it uses. A command outside the scopes fails with exit code 4. The
token loses a right when your account loses it, for example when you leave a publisher.

### Replace or revoke a token

- `cdl token list` shows your tokens with their prefix, scopes, expiry and last use.
- Before a token expires, create a new one and replace the CI secret.
- `cdl token revoke <id> --yes` stops a token at once. Some services can accept it for up to 60
  seconds more.

These commands need your own sign-in. [authentication.md](authentication.md#pipelines) explains
the scopes and the other credentials that a pipeline can use.

## How `cdl` behaves in a pipeline

- When `CI` is set to a value other than empty, `false` or `0`, `cdl` never asks a question and never opens a browser (the same as `--no-input`).
- Every delete, `cdl creation image remove`, `cdl access password remove`, `cdl token revoke` and
  `cdl creation publish` need `--yes`.
- With `-o json`, stdout holds one JSON document; status lines and errors go to stderr.
- The exit code tells the cause of a failure (`docs/exit-codes.md`). For example, 6 means that another
  publish still runs on the variant, or that a version with new files waits for Publish there.
  `--cancel-running` cancels a running publish, but it keeps a waiting version: publish or discard
  it in the Studio (`docs/creations.md`). 7 with the reason `max-file-size` or `storage-quota`
  means that the version exceeds a limit of your plan; the message names the file or the download.
- 6 with the reason `page-not-ready` means that the page draft of the creation fails the publish
  rules (for example an image without alt text), so the server did not make the version live.
  `cdl` cancels the plan. Fix the page in the page editor, then run the job again.
- A build with the same files as the live version makes no new version. The job succeeds with the
  state `unchanged`.
- A job that is killed during the upload leaves its plan open. On a fresh runner, the next publish to
  the variant then stops with exit code 6; pass `--cancel-running` to replace the open plan with a new
  one. To continue the plan instead, a run needs the same build and the record that the killed run
  left in its configuration folder: set `CDL_CONFIG_DIR` to a folder that outlives the job.

## GitLab CI

GitLab passes the masked CI variable `CDL_TOKEN` to the job as an environment variable.

```yaml
publish:
  stage: deploy
  image: alpine:3.22
  rules:
    - if: $CI_COMMIT_TAG
  variables:
    CDL_VERSION: "0.10.0"
  before_script:
    - apk add --no-cache curl
    - base="https://github.com/Crasius/creative-downloads-cli/releases/download/v$CDL_VERSION"
    - curl -fsSLO "$base/SHA256SUMS" && curl -fsSLO "$base/cdl-x86_64-unknown-linux-musl.tar.gz"
    - grep " cdl-x86_64-unknown-linux-musl.tar.gz\$" SHA256SUMS | sha256sum -c -
    - tar -xzf cdl-x86_64-unknown-linux-musl.tar.gz -C /usr/local/bin cdl
  script:
    - cdl -o json publish "$CDL_CREATION" --variant "$CDL_VARIANT" ./dist
        --notes-file CHANGELOG.md --cancel-running > publish.json
    - cdl -o json post apply "posts/release-$CI_COMMIT_TAG.md" --publish-result publish.json
        > post.json
  artifacts:
    paths: [publish.json, post.json]
```

`posts/release-<tag>.md` is a post file of the repository, with front matter
(`docs/posts.md`, Posts from a pipeline). Its key, for example `release-1.4.0`, makes a run
again of the job change the same post instead of a new one. `package: last` links the version
that the publish made.

`docs/install.md` shows the GitLab template of the instance that hosts this repository.

## GitHub Actions

```yaml
on:
  push:
    tags: ["v*"]

permissions:
  contents: read

jobs:
  publish:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
        with:
          persist-credentials: false
      - name: Build
        run: ./build.sh            # your build; it writes ./dist
      - name: Install cdl
        run: |
          base="https://github.com/Crasius/creative-downloads-cli/releases/download/v0.10.0"
          curl -fsSLO "$base/SHA256SUMS"
          curl -fsSLO "$base/cdl-x86_64-unknown-linux-musl.tar.gz"
          grep " cdl-x86_64-unknown-linux-musl.tar.gz\$" SHA256SUMS | sha256sum -c -
          sudo tar -xzf cdl-x86_64-unknown-linux-musl.tar.gz -C /usr/local/bin cdl
      - name: Publish
        env:
          CDL_TOKEN: ${{ secrets.CDL_TOKEN }}
        run: |
          cdl -o json publish "${{ vars.CDL_CREATION }}" --variant "${{ vars.CDL_VARIANT }}" ./dist \
            --notes-file CHANGELOG.md --cancel-running > publish.json
          echo "Published version $(jq -r .version publish.json)"
      - name: Announce
        env:
          CDL_TOKEN: ${{ secrets.CDL_TOKEN }}
          CDL_PUBLISH_RESULT: publish.json
        run: cdl -o json post apply "posts/release-${GITHUB_REF_NAME}.md" > post.json
```

Only the two steps that call `cdl` get the token in their environment. The build runs on the same
runner, so a build you do not trust belongs in its own job that hands `./dist` over as an artifact.

## The publish result

`cdl -o json publish` prints these fields:

| Field | Meaning |
|---|---|
| `creationId` | The creation that received the version; `cdl post apply` reads it for `last` |
| `state` | The end state of the publish: `handedOff` (the version is live), `uploaded` (every file is at the server; with `--no-wait`, or when the version waits for Publish in the Studio) or `unchanged` (the builds hold the files of the live version, so no new version) |
| `packageId`, `version` | The ID of the new version and its version number. With `unchanged`, the live version. With `uploaded`, `packageId` is empty, and `version` names a version that waits for Publish |
| `planId`, `variantId` | The upload plan and the variant that received the version |
| `downloads`, `files` | The number of downloads, and the number of files in the version, layer files included |
| `layers` | The shared layers: `name`, `files`, `bytes`, `attachedTo` and `previousLayerId` (the layer of the previous version that this layer continues) |
| `layers[].attachedTo` | `"every"` for a layer without targets. Otherwise a list of downloads, each with `name`, `platform` and `architecture`. The tags are `null` when the download has none, so downloads with the same name stay apart |
| `overriddenPaths` | Layer files that a download also holds, so the file of the download wins: `layer`, `download`, `layerPath`, `downloadPath`. `download` is an object as in `attachedTo`. The list is sorted by download, then by layer, then by layer path |
| `totalBytes`, `uploadedBytes` | The size of the version and the bytes this run sent |
| `carriedOverBytes` | Bytes that the server held already, from any version of your account, so no upload sent them |
| `deduplicatedBytes` | Bytes of identical files that were sent once |
| `resumed` | True when the run continued an interrupted plan |
| `durationSeconds` | The duration of the run |

## Other environments

Set `CDL_PROFILE` to a profile that `cdl config set` added, or set `CDL_API_URL` and `CDL_ISSUER`
for one job. `docs/authentication.md` has an example.

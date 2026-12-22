# Install

## Download

Each release on GitHub has these archives. Their names do not contain the version, so
`https://github.com/Crasius/creative-downloads-cli/releases/latest/download/<archive>` always gives
the newest version, and `.../releases/download/vX.Y.Z/<archive>` gives one version.

| System | Archive |
|---|---|
| Linux x64 | `cdl-x86_64-unknown-linux-musl.tar.gz` |
| Linux arm64 | `cdl-aarch64-unknown-linux-musl.tar.gz` |
| Windows x64 | `cdl-x86_64-pc-windows-msvc.zip` |
| macOS (Apple silicon) | `cdl-aarch64-apple-darwin.tar.gz` |
| macOS (Intel) | `cdl-x86_64-apple-darwin.tar.gz` |

`SHA256SUMS` in the same release holds the SHA-256 of every archive.

Each archive holds `cdl` (`cdl.exe` on Windows), `README.md`, `LICENSE` and
`THIRD-PARTY-NOTICES.txt`, the licenses of the libraries that `cdl` contains.

## Linux

The Linux build is one static binary (musl). It has no dependency on the C library or the CA store
of the system, so it runs on Debian, Ubuntu, Alpine, Red Hat UBI and busybox images, as root or as
any other user.

The client trusts the CA store of the system and the Mozilla roots that the binary carries. A
company TLS proxy works when its root is in the CA store of the system.

## In a CI job

Pin the version and check the archive against `SHA256SUMS` of the same release. The job needs
`curl`, `tar` and `sha256sum`:

```sh
version=0.10.0
target=x86_64-unknown-linux-musl
base="https://github.com/Crasius/creative-downloads-cli/releases/download/v$version"
curl -fsSLO "$base/SHA256SUMS"
curl -fsSLO "$base/cdl-$target.tar.gz"
grep " cdl-$target.tar.gz\$" SHA256SUMS | sha256sum -c -
tar -xzf "cdl-$target.tar.gz" -C /usr/local/bin cdl
cdl --version
```

[docs/ci.md](ci.md) shows whole publish jobs for GitLab CI and GitHub Actions.

## In a runner or toolchain image

Copy the binary into the image at build time and pin its SHA-256: the hash field of the `x86_64`
line of `SHA256SUMS`.

```dockerfile
ARG CDL_VERSION=0.10.0
ARG CDL_SHA256=<the hash field of the x86_64 line of SHA256SUMS>
RUN curl -fsSL -o /tmp/cdl.tar.gz \
      "https://github.com/Crasius/creative-downloads-cli/releases/download/v${CDL_VERSION}/cdl-x86_64-unknown-linux-musl.tar.gz" \
    && echo "${CDL_SHA256}  /tmp/cdl.tar.gz" | sha256sum -c - \
    && tar -xzf /tmp/cdl.tar.gz -C /usr/local/bin cdl \
    && rm /tmp/cdl.tar.gz \
    && cdl --version
```

## The GitLab template

`templates/cdl.gitlab-ci.yml` serves the projects on the GitLab instance that hosts this repository.
Each tag `vX.Y.Z` publishes the Linux archives to the generic package `cdl`, version `X.Y.Z`, in the
project's package registry, and the template's hidden job `.cdl` installs the version of its tag
from there with the job's own `CI_JOB_TOKEN`. The including project must be on this project's job
token allowlist.

```yaml
include:
  - project: <the path of this project>
    ref: v0.10.0
    file: templates/cdl.gitlab-ci.yml

publish:
  extends: .cdl
  rules:
    - if: $CI_COMMIT_TAG
  script:
    - cdl publish "$CDL_CREATION" --variant "$CDL_VARIANT" ./dist --cancel-running
```

- The image needs `curl`, `tar` and `sha256sum`. `cdl` goes into `$CI_PROJECT_DIR/.cdl/bin`.
- `.cdl` sets `before_script`, so it replaces a `before_script` from `default:`. A job that needs
  its own `before_script` starts it with `- !reference [.cdl, before_script]`.
- `after_script` runs in a new shell. Call `"$CI_PROJECT_DIR/.cdl/bin/cdl"` there.
- By default the job checks the archive against `SHA256SUMS` from the same package. To pin the
  archive, set `CDL_SHA256` to the hash field of the line for the runner architecture. The package
  registry and GitHub build their archives separately, so take the hash from the package's own
  `SHA256SUMS`, not from the GitHub release.
- GitLab can answer a download with a redirect to object storage. The template follows it without
  the token, so that the token goes only to GitLab.

A job on any other GitLab instance installs `cdl` from the GitHub release instead (In a CI job,
above).

## Release a version

For the maintainer:

1. Set `version` in `Cargo.toml` and `CDL_VERSION` in `templates/cdl.gitlab-ci.yml` to the new
   version, run `cargo update --workspace` so that `Cargo.lock` carries it, and move the
   `Unreleased` entries of `CHANGELOG.md` under it.
2. Merge the change to `main`.
3. Push the tag `vX.Y.Z` on that commit. `ci/linux-release.sh` stops when the tag, `Cargo.toml`
   and the template do not agree. On GitLab the `release` job uploads the Linux archives to the
   package registry and creates the release. The tag reaches the GitHub mirror, where
   `.github/workflows/ci.yml` builds the five archives and, once every check and build passed,
   publishes them with `SHA256SUMS` in one GitHub release. A manual run of the workflow builds the
   archives without publishing them.

The registry accepts a second upload into a version, so the `release` job refuses a version that
exists already. The tags `v*` are protected, so only maintainers can start a release.

## From source

Install Rust (the version in `rust-toolchain.toml` installs itself) and run:

```sh
cargo install --locked --path crates/cdl
```

# Contributing to cdl

Thank you for helping. This guide lists what a change needs before it can merge.

`cdl` is source available under the Functional Source License (FSL-1.1-ALv2, `LICENSE`). A
contribution needs the contributor license agreement in `CLA.md`. You keep the copyright of your
change, and you give Northbyte the right to ship it under any license, including commercial and
proprietary ones. You agree by keeping the statement of the pull request template with your name.

## Build and check

```sh
cargo build                                        # debug build
cargo fmt --all --check                            # format
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace                             # hermetic: no network, no credential store
cargo deny check                                   # licenses and advisories
sh scripts/notices.sh --check                      # THIRD-PARTY-NOTICES.txt (needs cargo-about 0.9.3)
```

The toolchain is pinned in `rust-toolchain.toml`; rustup installs it on the first build.

## Rules

The coding rules live in `.agents/rules/` (they are written for human and AI contributors alike):

- `rust.md`: crate layout, dependencies, lints, the CLI contract (stdout is the result, exit codes are API).
- `testing.md`: what gets a test and what does not.
- `git-flow.md`: branches and commits.

In short:

- Prefer a well-maintained crate over new infrastructure code.
- No `unwrap` on data from outside the process, no `println!` outside the output module.
- Exit codes and the JSON output are public API. Document every change in `docs/` and `CHANGELOG.md`.
- A new or updated dependency changes `THIRD-PARTY-NOTICES.txt`: run `sh scripts/notices.sh` and
  commit the file with `Cargo.lock`.
- A change that sends the server a new endpoint or field names it in the pull request. The server's
  source is not public, so the maintainer checks it there.
- Tests never reach the network or the operating system's credential store.

## Commits

Use an imperative subject (`Add ...`, `Fix ...`). The body says what changed for the user and which
checks you ran.

## Pull requests

Open the pull request on GitHub against `main` and keep the license statement of the template with
your name. GitHub runs format, Clippy and the tests on Linux, Windows and macOS, and `cargo deny`,
the notices check and a secret scan on Linux. The GitLab project is the source of truth: the maintainer reads the change, approves it and sets the label
`merge-approved`. That brings it into a GitLab merge request with a merge commit that keeps your
commits as they are and merges it once the checks there pass. A commit you push after the approval
needs a new one. GitLab's mirror carries `main` back to GitHub, which then
shows the pull request as merged. Nobody merges on GitHub, and nobody squashes or rebases your
commits. Every commit message and author line becomes public, so write them as such.

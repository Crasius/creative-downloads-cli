---
paths:
  - "crates/**"
  - "Cargo.toml"
  - "Cargo.lock"
  - "clippy.toml"
  - "rustfmt.toml"
  - "rust-toolchain.toml"
  - "deny.toml"
---

# Rust: workspace, dependencies, format, lints, rules

Rules carry stable ids (`RS-<group>-<nn>`). An id never changes meaning and is never reused.
A rule adds its reason (Why) and its check (Enforced by) where they are not obvious. Tests are in
rule `testing`.

## Workspace
| Crate | Holds | May depend on |
|---|---|---|
| `cdl-core` | `CliError` and the exit codes, connection profiles, `Secret`, the gateway HTTP client | no workspace crate |
| `cdl-auth` | OpenID Connect discovery, the OAuth flows (device grant, PKCE loopback, refresh), the credential store, the token source | `cdl-core` |
| `cdl-api` | Typed calls and wire types of the Content and Creator services, the Markdown to rich-text conversion | `cdl-core` |
| `cdl-publish` | Directory scan, chunk hashing and content identity, package plans, the chunk upload engine | `cdl-core` |
| `cdl` | The binary: the clap command tree, one module per command group, the output module | all of the above |

- Keep this direction (RS-DO-03). A domain crate never depends on another domain crate or on the
  binary. Shared types move to `cdl-core`.

## Toolchain
- `rust-toolchain.toml` pins the toolchain with clippy and rustfmt; it is the one place that names
  the version, and CI reads it. `rust-version` in `Cargo.toml` is the oldest compiler the code claims
  to build with. Bump the pin only in a change of its own that also fixes the new clippy findings (RS-DO-02).

## Dependencies
- **RS-DEP-01** Use a well-maintained community crate for infrastructure (OAuth, credential store,
  HTTP, retries, progress bars, tables, Markdown, JSON Patch, hashing, directory walks). Write our own
  code only for what is specific to Creative Downloads (the API, the publish protocol, the rich-text
  schema). Why: the maintainer wants the team to spend its time on its own specialties, not on
  maintaining libraries. Enforced by: review of every new module that re-implements a crate's job.
- Declare every external dependency once in `[workspace.dependencies]` of the root `Cargo.toml`, with
  `default-features = false` where the crate allows it and only the features the tool uses. Crates use
  `<dep>.workspace = true`. Commit `Cargo.lock` with the change.
- Write one comment above a dependency when its reason or its feature choice is not obvious.
- A dependency must build on Windows, macOS and Linux without system `-dev` packages (no OpenSSL, no
  libdbus): TLS is rustls with the platform verifier, the Linux Secret Service goes through zbus.
- Footprint is a feature: the release binary stays small and an upload of any size runs in bounded
  memory. Weigh binary size and startup cost before you add a crate.
- `deny.toml` (cargo-deny) checks licenses, advisories and duplicate sources in CI.

## Format
- rustfmt with `rustfmt.toml` (edition and style edition 2024, `use_small_heuristics = "Max"`).
  `cargo fmt --all --check` runs in CI and the stop gate checks the changed files.
- Format what you touch: `rustfmt --edition 2024 <changed files>`. Parallel lanes format only their own files.

## Lints
The contract lives in two files; never loosen either without the maintainer (RS-AGENT-03).
- Root `Cargo.toml`, `[workspace.lints.rust]` and `[workspace.lints.clippy]`; every crate sets
  `lints.workspace = true`. Levels stay at warn; `-D warnings` on the command line (CI) makes them errors.
- `clippy.toml` in the root: thresholds, test exemptions and `disallowed-methods`.
- Check: `cargo clippy --workspace --all-targets -- -D warnings`.

**RS-LINT-01** Declare lint levels once in `[workspace.lints]`; thresholds go in `clippy.toml`.
**RS-LINT-02** Keep clippy's default groups and add `pedantic` as a warn group. A pedantic lint the team
rejects is allowed once in `[workspace.lints.clippy]` with its reason. Never enable `restriction` or `nursery` as groups.
**RS-LINT-03** Take restriction and nursery lints one by one, each under a comment that names the rule it serves.
**RS-LINT-04** Suppress a lint only with `#[expect(<lint>, reason = "...")]` on the narrowest item. Never `#[allow]`.

## Rules for agents
**RS-AGENT-01** Never report done after `cargo check` or `cargo build`. Done is: format, clippy with
`-D warnings` and the tests of the changed crates pass, and the release binary was built and run
against the scenario you changed. Mark what you could not check (Linux, macOS, a live server) NOT-VERIFIED.
**RS-AGENT-02** Never end a borrow error with `.clone()`, `Rc<RefCell<_>>`, `Arc<Mutex<_>>`, `'static`,
`Box::leak` or `mem::forget`. Restructure. When a clone is right, say why in the commit message.
**RS-AGENT-03** Never silence to get green: no `#[allow]`, no `#[expect]` without a reason, no `#[ignore]`
on a failing test, no weakened assertion, no loosened level in `Cargo.toml` or `clippy.toml`.
**RS-AGENT-04** Format only what you touch. No workspace-wide `cargo fmt` in a lane.
**RS-AGENT-05** Never rely on memory of a crate API. Read docs.rs for the pinned version or the source
in `~/.cargo/registry` before you use a method (oauth2 5, keyring 4, comfy-table 8 and reqwest 0.13 changed their APIs).
**RS-AGENT-06** Leave no `todo!()`, `unimplemented!()`, `dbg!()`, `println!`/`eprintln!` outside
`crates/cdl/src/output.rs`, `TODO`/`FIXME` comment, commented-out code or parallel old and new path.
Exception: a program in `crates/cdl/examples/` is not the tool. It can print through one function
under `#[expect(clippy::print_stderr, reason = "...")]`.
**RS-AGENT-07** Never add a crate, a feature flag or async to solve a small problem. Pure logic (hashing,
plan building, rich-text conversion, path rules) stays synchronous and testable without a runtime.
**RS-AGENT-08** Never write tests to show coverage (rule `testing`).

## Don'ts
**RS-DONT-01** Never clone to make a borrow error go away. Enforced by `clippy::redundant_clone`, review.
**RS-DONT-03** No `unsafe`. The workspace forbids it; the OS integration comes from crates.
**RS-DONT-04** Never panic on data from outside the process. API JSON, files and arguments use
`get()`, checked arithmetic and `?`, not indexing, `unwrap` or `as` narrowing.
**RS-DONT-05** Never drop a `Result` or `#[must_use]` value with `let _ =`. Handle it, report it as a
warning, or bind it to a named `_reason` with a comment.
**RS-DONT-06** Never block a tokio worker: no `std::thread::sleep`, `Command::output`/`status`, or
synchronous hashing of large data on a worker. CPU work runs on `spawn_blocking`. Enforced by `disallowed-methods`.
**RS-DONT-07** Never put `#![deny(warnings)]` in source.
**RS-DONT-08** Never name a type `*Manager`, `*Service`, `*Helper` or `*Handler`, or a module `utils`,
`helpers`, `common` or `misc`. Name the work. (`cdl_core::Service` names a backend service, a domain term.)

## Dos
**RS-DO-01** Name per the Rust API Guidelines: no `get_` prefix on getters; `as_`, `to_`, `into_` by cost.
**RS-DO-02** Pin the toolchain.
**RS-DO-03** Keep the crate dependency direction.
**RS-DO-04** Credentials are `cdl_core::Secret`, whose `Debug` and `Display` print only presence. Never
derive `Debug` or `Serialize` on a struct that holds a raw token string. Tokens rest only in the OS
credential store, never in a file, a log line or test output.

## CLI contract
**RS-CLI-01** stdout carries only the result (a table, fields or one JSON document with `--output json`);
progress and status go to stderr. Why: pipelines parse stdout.
**RS-CLI-02** Exit codes are public API: `docs/exit-codes.md` is their home, `CliError::exit_code` the code.
A change to either changes both.
**RS-CLI-03** A command never asks a question when the context is not interactive (`--no-input`, `CI`);
it fails with a hint instead. Destructive commands need `--yes` without a terminal.
**RS-CLI-04** Secrets never come from arguments (they land in shell history and process lists): use
stdin (`--password-stdin`) or an environment variable.

## Errors
- Crates return `cdl_core::CliError` with context. `expect` only for true invariants, naming the invariant.
- Comments say why, not what. Module docs (`//!`) explain the design and its trade-offs.

## Readability
**RS-READ-01** Guard clauses with `let ... else` and `?`; let-chains merge nested `if let`.
**RS-READ-02** Combinators for one-step transforms; `match` when two or more arms carry logic.
**RS-READ-03** At most four levels of control flow and about 80 lines per function (`clippy::too_many_lines`).
**RS-READ-04** Files above 400 lines split by topic; none above 700.
**RS-READ-05** Bind a compound condition to a named bool; a two-variant enum instead of a bool parameter.
**RS-READ-06** One inherent `impl` block per type (`clippy::multiple_inherent_impl`).
**RS-READ-07** At most seven parameters; group the rest into a struct.
**RS-READ-08** Explicit imports; no glob imports except `use super::*` in test modules.

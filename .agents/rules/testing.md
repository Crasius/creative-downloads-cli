---
paths:
  - "crates/**"
---

# Testing: what gets a test, where tests live, how to run them

A test earns its place by catching a bug that matters at a maintenance cost below that value. Decide
each test with the matrix below, not by coverage.

## Unit-test matrix
| Function kind | Example here | Verdict | How |
|---|---|---|---|
| Protocol logic with exact rules | content identity frames, chunk layout, path rules, dedupe grouping, plan declaration | **must-test** | Known vectors and table-driven cases through the public function. |
| Parsers and converters of external text | Markdown to rich text, problem details, JWT claims, OAuth callbacks, profile files | **must-test** | Fixtures of real outputs plus edge cases. |
| Wire types against the backend | a creation JSON as the server sends it | **must-test** | One JSON fixture per type that the CLI reads; assert mapped values. |
| State machines | token refresh once for concurrent callers; upload retry and grant refresh decisions | **must-test** | Pure `(state, event) -> decision` functions; one wiremock test for the wiring. |
| Bug regressions | any fixed bug | **must-test** | At the lowest level that reproduces it, named after the behaviour. |
| API calls | paging, 401 to `Unauthenticated`, 409 to exit code 6 | **test-if-cheap** | wiremock on loopback. Never mock reqwest. |
| Command output layout | table columns | **skip** | Keep decisions in pure functions and test those. |
| Getters, derives, one-line `From`, defaults | `Secret::new` | **skip** | The type system covers them. |
| Glue and wiring | `main`, clap definitions | **skip** | `cargo run -- --help` and the smoke runs cover it. |

## Rules
**RS-TEST-01** Decide each test with the matrix.
**RS-TEST-02** Assert observable behaviour through public functions, not private helpers or call order.
**RS-TEST-03** Every fixed bug gets one regression test, named after the behaviour.
**RS-TEST-04** No coverage targets.
**RS-TEST-06** Tests are hermetic and fast: loopback-only HTTP through wiremock, temp folders through
`CDL_CONFIG_DIR` or explicit paths, an in-memory credential store. A test never reaches the real network
or the real OS credential store. Live checks against a real environment are `#[ignore = "reason"]`.

## Placement and naming
- Unit tests live next to the code in `#[cfg(test)] mod tests`, or in a sibling `*_tests.rs` when the
  module is large. JSON fixtures are inline `json!` values in those test files; integration tests and
  their shared wiremock setup live in `crates/<crate>/tests/` (`support/`).
- A test name states the behaviour as a snake_case sentence.

## Running
- Test once, at the end of a change: `cargo test -p <crate>` for the changed crates; fix every failure
  in one pass, then one confirming run. CI runs `cargo test --workspace --locked` on Windows, macOS and Linux.

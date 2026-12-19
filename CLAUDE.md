@AGENTS.md

# Claude Code

`AGENTS.md` above is the project contract. This file adds only Claude Code specifics.

- `.claude/rules/` holds one pointer stub per rule in `.agents/rules/`, with the same `paths`
  frontmatter. Edit the source in `.agents/`; a stub only says where to read.
- `.claude/settings.json` runs the history guard before every Bash and PowerShell call, and the Rust stop
  gate (`.agents/hooks/rust-stop-gate.sh`: rustfmt and clippy on the changed `.rs` files) when the main
  session's turn ends. Lanes run the gate themselves in their worktree:
  `sh .agents/hooks/rust-stop-gate.sh --base <base branch> </dev/null`.
- Set `model` and `effort` on every spawned agent.

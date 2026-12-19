#!/bin/sh
# land-pr.sh: brings a GitHub pull request into its own task worktree, ready to read and check.
#
#   sh scripts/land-pr.sh <number>
#
# Fetches refs/pull/<number>/head from the remote 'github', creates the worktree <main checkout>-pr-<number>
# next to the main checkout (rule git-flow) from main and merges the pull request head into it with
# a merge commit, then prints the pull request's commits and changed files and stops. It builds
# nothing, never pushes and never touches main: pull request code is untrusted until it is read
# (AGENTS.md, Trust). The maintainer reads the diff, checks the result and opens a GitLab request
# (rule git-flow, Pull requests from GitHub). Only a merge that keeps the pull
# request's commits lets GitHub mark it merged once main reaches the mirror, so no squash, no rebase.

set -u

die() {
  printf 'land-pr: %s\n' "$*" >&2
  exit 1
}

usage() {
  printf 'usage: sh scripts/land-pr.sh <pull request number>\n' >&2
  exit 2
}

[ $# -eq 1 ] || usage
number=$1
case "$number" in
  '' | 0* | *[!0-9]*) die "invalid pull request number '$number': use a positive number without leading zeros" ;;
esac

remote=github
base=main
name="pr-$number"

common=$(git rev-parse --path-format=absolute --git-common-dir 2>/dev/null) || die "not inside a git repository"
main=$(dirname "$common")
git -C "$main" remote get-url "$remote" >/dev/null 2>&1 || die "no remote '$remote' (rule git-flow: the public GitHub mirror)"
git -C "$main" show-ref --verify --quiet "refs/heads/$base" || die "no branch '$base'"
git -C "$main" show-ref --verify --quiet "refs/heads/$name" && die "branch '$name' exists; inspect that import before continuing"

# The head goes to a private ref first, so that a missing pull request stops before any worktree
# exists. The merge below keeps the commit reachable from pr-<number>, so the ref is dropped again.
ref="refs/land-pr/$number"
git -C "$main" fetch --no-tags "$remote" "+refs/pull/$number/head:$ref" || die "cannot fetch pull request #$number from '$remote'"
head=$(git -C "$main" rev-parse --verify --quiet "$ref^{commit}") || die "fetched no commit for pull request #$number"
git -C "$main" update-ref -d "$ref"

# A path of its own keeps unreviewed sources away from trusted outputs.
path="${main}-$name"
[ ! -e "$path" ] && [ ! -L "$path" ] || die "path already exists: $path"
GIT_LFS_SKIP_SMUDGE=1 git -C "$main" -c core.hooksPath=/dev/null worktree add --no-track -b "$name" "$path" "$base" || die "cannot create $path"

# No hooks: a hooks path that points into the checkout would run the pull request's own scripts.
merged=yes
GIT_LFS_SKIP_SMUDGE=1 git -C "$path" -c core.hooksPath=/dev/null merge --no-ff --no-edit -m "Merge GitHub pull request #$number" "$head" || merged=no
# Only a conflict leaves MERGE_HEAD; any other failure stops here.
if [ "$merged" = no ]; then
  git -C "$path" rev-parse --verify --quiet MERGE_HEAD >/dev/null || die "the merge of $head failed in $path"
fi

if [ "$merged" = yes ]; then
  printf '\nPull request #%s (head %s) is merged into %s in:\n  %s\n' "$number" "$head" "$name" "$path"
else
  printf '\nThe merge of pull request #%s (head %s) stopped with conflicts in:\n  %s\n' "$number" "$head" "$path"
fi
# Every commit becomes public on main, merges included, with its full message and both identities.
# tr drops C0 control characters and cat -v shows the rest (C1 codes, bidi overrides) as text, so a
# crafted message cannot drive the terminal.
# Each git call runs on its own, so a failure stops the script instead of hiding behind a filter.
commits=$(git -C "$path" log --format='  %H%n  author %an <%ae>, committer %cn <%ce>%n%w(0,4,4)%B' "$base..$head") ||
  die "cannot list the commits of $head"
changed=$(git -C "$path" -c core.quotePath=true diff --name-status "$base...$head") || die "cannot list the changed files"
names=$(git -C "$path" -c core.quotePath=false log --format= --name-only -m "$base..$head") || die "cannot list the file names"
raw=$(git -C "$path" -c core.quotePath=false log --format= --raw --no-abbrev -m "$base..$head") || die "cannot list the file modes"

printf '\nIts commits (each becomes public; read every message and identity):\n'
printf '%s\n' "$commits" | LC_ALL=C tr -d '\000-\010\013-\037\177' | cat -v
# The pull request's own changes, from its fork point, so the list holds with or without conflicts.
printf '\nChanged files against %s:\n' "$base"
printf '%s\n' "$changed" | LC_ALL=C tr -d '\000-\010\013-\037\177' | cat -v | sed 's/^/  /'

# Files that run code at build, check or CI time; read these first. The names come from every
# commit, so a file added and removed again is listed too. Git quotes a name with special characters;
# the quotes go before the match, and control characters only after it, for the display.
risky=$(printf '%s\n' "$names" | sed 's/^"\(.*\)"$/\1/' | sort -u | grep -E \
  '(^|/)build\.rs$|(^|/)Cargo\.(toml|lock)$|(^|/)\.cargo/|(^|/)rust-toolchain(\.toml)?$|(^|/)\.?rustfmt\.toml$|(^|/)clippy\.toml$|(^|/)\.gitleaksignore$|^deny\.toml$|(^|/)\.gitattributes$|^\.git(modules|leaks\.toml)$|^\.lfsconfig$|(^|/)\.mcp\.json$|(^|/)(AGENTS|CLAUDE)\.md$|^ci/|^scripts/|^templates/|^\.github/|^\.gitlab-ci\.yml$|^\.agents/|^\.claude/|^\.codex/|^\.config/|(^|/)\.(vscode|idea|cursor|gemini)/|^crates/[^/]+/examples/|^docs/demo/|(^|/)\.envrc$|^\.devcontainer/|(^|/)(Makefile|justfile)$|\.(sh|ps1|cmd|bat|js|py|tape)$' | LC_ALL=C tr -d '\000-\010\013-\037\177' || true)
# Symlinks (mode 120000) and submodules (160000) that any commit adds or changes.
special=$(printf '%s\n' "$raw" |
  awk -F '\t' '{ split($1, m, " "); if (m[2] == "120000" || m[2] == "160000") print $NF }' | sort -u |
  LC_ALL=C tr -d '\000-\010\013-\037\177')
if [ -n "$special" ]; then
  printf '\nSymlinks and submodules (read where they point):\n'
  printf '%s\n' "$special" | cat -v | sed 's/^/  /'
fi
if [ -n "$risky" ]; then
  printf '\nRead these first: they run code when something builds, checks or deploys:\n'
  printf '%s\n' "$risky" | cat -v | sed 's/^/  /'
fi

printf '\nNothing was built. Start no agent session, IDE or build in %s before the diff is read:\n' "$path"
printf 'its AGENTS.md, CLAUDE.md, .claude/ and .codex/ hooks are the pull request'"'"'s own. Next (rule git-flow):\n'
# Each commit's own patch, as text and without diff drivers: a file added and removed again stays in the
# published history, and a changed .gitattributes could hide a file from a plain diff.
printf '  1. Read every commit'"'"'s patch from the main checkout:\n'
printf '     git -C "%s" log -p -m --text --no-ext-diff --no-textconv %s..%s | cat -v\n' "$path" "$base" "$head"
if [ "$merged" = no ]; then
  printf '  2. Resolve the conflicts, then commit without hooks: git -C "%s" -c core.hooksPath=/dev/null commit --no-edit\n' "$path"
  printf '     (or abort with: git -C "%s" merge --abort)\n' "$path"
fi
printf '  %s. Check the CLA statement in the pull request description.\n' "$([ "$merged" = no ] && echo 3 || echo 2)"
printf '  %s. Verify %s and merge via GitLab without squash (GitHub #%s). Just before the merge,\n' "$([ "$merged" = no ] && echo 4 || echo 3)" "$name" "$number"
printf '     gh pr view %s --json headRefOid must still name %s.\n' "$number" "$head"
[ "$merged" = yes ] || exit 1

# Git flow: worktrees, public history, pull requests from GitHub

## Mode
- The integration branch is `main`. The main checkout stays on it and is only merged into, never edited.
- Every task runs in its own worktree on its own branch:
  `git worktree add ../<main checkout>-<task> -b <type>/<task> main`, next to the main checkout.
- Remotes: `origin` is the GitLab project, the source of truth, whose pipeline checks and releases;
  `github` is the mirror on GitHub, which takes pull requests (Pull requests from GitHub, below).
  A clone without it adds it once:
  `git remote add github https://github.com/Crasius/creative-downloads-cli.git`.
  GitLab's push mirror (protected branches and tags, with a deploy key on GitHub) carries `main`
  and the tags to `github` within minutes. Never push to `github` by hand: its ruleset lets only
  that key update `main`. A tag pushed to `origin` reaches GitHub the same way and starts the
  release there, so treat every pushed tag as public.

## Steps
1. Create the worktree. Work only inside it, with absolute paths.
2. Make the change. Run clippy while coding; run the tests of the changed crates once at the end.
3. Commit with explicit paths (Always, below).
4. Before the merge, run `git merge main` in the worktree and resolve conflicts there.
5. Open a merge request on GitLab, or, when the maintainer asks for a local merge, run
   `git merge --no-ff <branch>` in the main checkout with the subject `Merge <branch>: <what it brings>`.
6. Remove the worktree after the merge: `git worktree remove ../<main checkout>-<task>`.

## Always
- Write the message to a file under `tmp/` first: subject, blank line, body with what changed for the user
  and the evidence. Stage and commit in one command with explicit paths:
  `git add -- <paths> && git commit -F <message file> -- <paths>`. Never use `-a`, `-A` or `.`.
- After each commit, run `git show --stat HEAD`. It lists only your paths.
- Never rewrite history: no `commit --amend`, `rebase`, `reset` to another commit, force push,
  `filter-branch` or `filter-repo`. Fix a mistake with a new commit or `git revert <sha>`.
- Never use a bare `git stash`: all worktrees share one stash.

## Public history
- A commit message is public and permanent once it reaches `main`: the mirror shows it, and only a
  history rewrite takes it back. Name no person, no private host, no private project or merge
  request and no path of this machine, which holds the user folder's name.
- A commit's author and committer are as public as its message. Before the first commit in a new
  clone, compare `git config user.name` and `git config user.email` with the main checkout's. A merge
  made by GitLab is written under the GitLab account's name and commit email.
- Before a merge, read the new commits for a person's name, a mail address, a private host, a path
  with a user folder and a token-shaped string. A finding stops the merge and goes to the maintainer,
  who alone decides on a rewrite.
- Internal notes, plans, decision logs and research do not enter the repository. The reason for a
  design lives in the module's doc comment and the commit message; open work lives in the GitHub
  mirror's issues.

## Pull requests from GitHub
Contributors open pull requests on the `github` mirror (`CONTRIBUTING.md`). They land through GitLab
with a merge commit:
1. `sh scripts/land-pr.sh <number>` fetches the pull request head, creates the worktree
   `../<main checkout>-pr-<number>` from `main`, merges the head into it with a merge commit and prints the
   pull request's commits and changed files. It builds nothing and never pushes.
2. Read every commit's patch from the main checkout before the first build or check: `git -C <worktree>
   log -p -m --text --no-ext-diff --no-textconv main..<head> | cat -v` (the script prints the command;
   `cat -v` shows control characters as `^X`, so no byte of the patch reaches the terminal raw). A file
   added and removed again stays in the published history, and a changed `.gitattributes` can hide a
   file from a plain diff. Start no agent session, IDE or build inside the worktree before that: its
   `AGENTS.md`, `CLAUDE.md`, `.claude/` and `.codex/` hooks are the pull request's own. Read every
   commit's full message and both identities too (the script prints them): they become public on
   `main`. Read first what runs at build, check or CI time, which the script lists (`build.rs`,
   `Cargo.toml` and `Cargo.lock` with their new dependencies, `.cargo/`, `rust-toolchain.toml`,
   `deny.toml`, `ci/`, `scripts/`, `templates/`, `.github/`, `.gitlab-ci.yml`, `.agents/`, the examples
   and the demo tapes, symlinks and submodules). Build-time code that reaches the network, the credential store or files outside
   the repository stops the landing; report it to the maintainer. After a conflict, resolve it and
   commit without hooks: `git -C <worktree> -c core.hooksPath=/dev/null commit --no-edit`.
3. Check that the pull request description carries the CLA statement of
   `.github/PULL_REQUEST_TEMPLATE.md` with a name (`CLA.md`). Without it the pull request does not land.
   Copy the statement with the name, the pull request number and the imported head commit into the
   GitLab merge request's description, which keeps the record.
4. Fixes of our own go on top as new commits; the contributor's commits stay as they are. Open the
   GitLab merge request with `(GitHub #<number>)` in its title.
5. Just before the GitLab merge, compare the pull request's current head
   (`gh pr view <number> --json headRefOid`) with the imported head in the merge request. A different
   head lands only after its new commits went through steps 2 and 3 (below).
6. When `main` reaches the mirror, GitHub marks the pull request merged.

**Landing from GitHub.** The maintainer can start the landing on the pull request itself: their
approval of its current head plus the label `merge-approved`, in any order. The head is then merged
into the newest `main` as `github-pr-<number>` and its GitLab merge request merges on a green
pipeline; what stops it (a commit after the approval, no CLA name, a conflict, red checks) is
reported to the maintainer. Agents set neither the approval nor the label. Steps 2 and 3 above come
before the approval, since the approval lets the pull request's code run in the pipeline. Our own
commits go into the contributor's branch before the approval when the pull request allows edits by
maintainers; otherwise the pull request lands by the steps above.

No squash and no rebase, on either side. Why: GitHub marks a pull request merged only when its head
commit reaches the base branch; a squash or a rebase writes new commits, so the pull request shows as
closed without a merge. A contributor who rewrote the branch (`git merge-base --is-ancestor <old head>
<new head>` fails): remove the worktree and its branch and import again, so no withdrawn commit lands.
A contributor who only added commits: `git -C <worktree> fetch --no-tags github
refs/pull/<number>/head`, then `GIT_LFS_SKIP_SMUDGE=1 git -C <worktree> -c core.hooksPath=/dev/null
merge --no-ff FETCH_HEAD`, and read the new commits as in step 2, with their messages, identities and
the list of what runs at build time.

## A branch from before the public root
The history of `main` starts at one root commit (`git rev-list --max-parents=0 main`). The earlier
history is not public and must never reach `main`, the GitLab project or GitHub; never push old
tags or old branches. A branch that forked before the root shares no commit
with `main`, so `git merge main` refuses it; never pass `--allow-unrelated-histories`. Transplant the
work instead: create a branch from the current `main`, apply the old branch's change there (`git diff
<fork point> <old branch> | git apply --3way`), check and merge it as usual, then remove the old
worktree and branch.

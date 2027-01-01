# ADR-0012 — Git changes from the Source Control pane have a channel of their own

**Status:** Accepted · **Date:** 2026-04-21

## Context

Staging, committing, switching branches and stashing are clicks in the app, not tool calls. Names of branches, remotes and files come from the user and from repositories, and git has many options that run other programs. A pane that builds a shell command from such names is a classic way to run foreign code, and `git push --force` is one wrong click away from a bad day.

## Decision

A third channel beside the tool gate ([ADR-0004](./0004-structural-confirm-gate.md)) and the file channel ([ADR-0008](./0008-user-initiated-write-channel.md)): `/api/git/*`, with the same three classes.

1. **Git runs without a shell.** Arguments go to git as a list. The settings are `GIT_TERMINAL_PROMPT=0` and `LC_ALL=C`, a time limit of 10 seconds unless the route sets one, never more than 60 seconds, and at most 2 MB for each output stream. A commit message goes in on standard input, never as an argument.
   **A repository's own configuration is foreign text**, since a project can arrive with its `.git` folder. Every git that MARVIN starts for itself goes through one place, which decides by the command:
   - A command that only looks (`status`, `diff`, `log`, `show`, `blame`, `merge-tree` and the like) starts no program that the repository or one of its submodules names: file filters, merge drivers, hooks, signature programs, external diff and text conversion, the programs of a fetch. A filter from the user's own configuration, such as Git LFS, stays, so its files do not show as changed. A command that would show a patch without `--no-ext-diff` and `--no-textconv` is not started.
   - The snapshots for a rewind ([ADR-0144](./0144-rewind-to-a-message.md)), which MARVIN takes by itself, run none either and leave the files under such a filter out.
   - A command that writes (`commit`, `add`, `checkout`, `merge`, `worktree add`, `push` and the like) runs what git runs in a terminal: a filter that is left out would store another content. Only `core.fsmonitor` is off. Where MARVIN asks for no hooks, the hooks named in the configuration are off too.
2. **Forbidden options** are refused in every call, with or without `=value`: `-c`, `-C`, `--exec-path`, `--git-dir`, `--work-tree`, `--upload-pack`, `--receive-pack`, `--config-env`, `--super-prefix`.
3. **Names are checked before they become arguments.**
   - A ref: 1 to 250 characters of `A-Z a-z 0-9 . _ / -`, not starting with `-`, `.` or `/`, not ending with `.` or `/`, no `..`, `@{` or `//`, no part ending in `.lock`.
   - A path: at most 1024 bytes, no NUL, not starting with `-` or `:`. Paths the user picked are passed as literal names, so `*` or `[` is never a pattern.
   - A remote: at most 100 characters.
   - A commit message: not empty, no NUL, at most 16 KB.
4. **The policy checks refs and remotes again**, so a route that forgets a check does not open a hole.
5. **The working folder** passes the same check as in ADR-0008.
6. **Classes:**

| Operation | Class |
|---|---|
| stage, unstage | `auto` |
| discard staged changes | `auto`: the changes stay in the files |
| discard changes in files | `confirm` (warn) |
| discard untracked files | `confirm` (danger): git never had them |
| commit | `auto`; `deny` with an empty message unless it amends |
| amend a commit that is on the upstream branch | `confirm` (danger) |
| commit from the pane while a merge, rebase, cherry-pick, revert or `git am` is open in the checkout | `confirm` (warn), naming it |
| create a branch | `auto` |
| switch a branch | `auto` with a clean tree; `confirm` (warn) with changes; `confirm` (warn) for a detached checkout |
| delete a branch | `auto` when merged; `confirm` (danger) when not merged; `deny` for the current branch |
| push | `auto`; `confirm` (warn) when the upstream has commits that are missing here; `confirm` (danger) with `--force-with-lease`; plain `--force` is `deny` |
| pull | `auto` with `ff-only`; `confirm` (warn) with `rebase` or `merge` |
| fetch | `auto` |
| stash push, pop, apply | `auto` |
| stash drop | `confirm` (danger) |

7. **Tokens** work as in ADR-0008: once, for 60 seconds, for exactly this operation in this folder. `POST /api/git/confirm` gives one. Without a token the answer is `409 needs-confirm`, with a wrong one `409 token-rejected`, and a refusal is `403 policy-deny`.
8. **Branch routes:** `GET /api/git/branch`, `POST /api/git/branch/create`, `/switch` and `/delete`. A switch that would overwrite changes is refused by git and answers `409 local-changes-would-be-overwritten`; MARVIN never stashes by itself. A branch that another worktree holds answers `409 branch-in-other-worktree`, with nothing to confirm.
9. **A drafted commit message is only text.** `POST /api/git/commit-message` gives a model the staged diff, up to 60,000 characters, with no tools, no MCP server and no hooks. It never commits.
10. **A commit takes what was shown.** Other programs change the index and the branch while the pane shows them. `GET /api/git/status` answers with `commitState`, a digest of the branch, HEAD, the open operation and each staged entry with its content. The pane sends it back as `expected`; the engine computes it again as its last step before `git commit`, and another state answers `409 state-changed`. The pane then reads the repository again and says that nothing was committed. A request without `expected` commits what is staged and is not asked about an open operation. Git has no commit that names the state it expects, so a change between that last look and the start of `git commit`, some milliseconds, is not seen.
11. **Not in this channel:** staging single hunks, rebase, cherry-pick and solving conflicts. Folding a worktree branch into the current branch is a separate, local action, see [ADR-0103](./0103-implementer-branch-lifecycle.md). Remote operations and credentials are in [ADR-0013](./0013-git-remote-ops-and-credentials.md).

## Consequences

- The user gets the daily git work in the app without asking the assistant.
- A new operation needs a class, a route and a button. That is the price of checks that do not depend on the window.
- A confirm for one operation cannot be used for another one.
- A file under a filter that only the repository's configuration names shows as changed once git looks at its content again, although a git in a terminal says that it is not. A forecast of a merge calls a conflict what only a merge driver of the repository can solve.
- In a partial clone whose configuration names a program for the fetch, a look that needs a missing object fails instead of fetching it.
- The app has no button for deleting a branch today; the route works.
- The assistant's own git commands do not use this channel. They pass the tool gate, which refuses more, for example `git reset --hard` and every forced push.

## Where it is enforced

- `rust/base/src/spawn.rs` and `rust/base/src/repo_programs.rs`: how every git starts, with tests in `rust/base/tests/repo_programs.rs`; `rust/policy/src/exec.rs`: `run_git`; `rust/policy/src/argv_guards.rs`: the name checks; tests in `rust/policy/tests/git_exec.rs`.
- `rust/policy/src/git_write_policy.rs`: the classes; `rust/policy/src/git_write_confirm_registry.rs`: the tokens; `rust/policy/src/parse_porcelain_v2.rs`: git's status output.
- `rust/files/src/git_confirm_gate.rs` and `rust/files/src/routes/git.rs`: the routes; tests in `rust/files/tests/fixes.rs` and `rust/files/tests/commit_shown.rs`.
- `rust/practice/loop/src/commit.rs`: the drafted message.
- `macos/MARVIN/SourceControlView.swift`, `macos/MARVIN/GitRefPicker.swift`, `macos/MARVIN/GitOpRunner.swift`, `macos/MARVIN/GitConfirmSheet.swift`, `macos/MARVIN/AppStatusBar.swift` (the branch button).

## Alternatives not taken

- Turn a click into a `Bash` tool call: a click has no turn, and quoting a commit message for a shell is where injection bugs come from.
- Run git through a shell string: the same bug class.
- No policy because the button already asks: a forced push would then be one click.

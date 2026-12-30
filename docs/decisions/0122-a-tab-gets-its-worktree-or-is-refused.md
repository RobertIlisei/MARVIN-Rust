# ADR-0122 — A tab gets its worktree or is refused

**Status:** Accepted · **Date:** 2026-10-06

## Context

Making a worktree can fail: the disk is full, git reports an error, a hook refuses. If a tab that was to have its own tree then quietly runs in the shared checkout, the user believes the files are separate and they are not. That is worse than no tab.

A tree also needs files that git does not track, such as dependencies and `.env`, or nothing runs in it.

## Decision

1. **There is no fallback to the shared checkout.** When the tree cannot be made, the first message is refused with 409: `code` is `worktree-failed`, `reason` says why, `hint` says to free disk space or to open a shared chat. Nothing is written about the tab before that: no session record and no transcript.
2. **Making a tree is all or nothing.** The order is: free space, `git worktree add`, the files, the setup. When any step fails, the checkout, the entry in git and the new branch are removed again. A tree cut off by a crash is removed at the next sweep, with its commits kept, and only when no record and no tab claims it and the process that made it is gone.
3. **A tree needs free disk space.** 10 GB by default; `minFreeGb` in `.marvin/worktree.json` (0 to 1024) or `MARVIN_WORKTREE_MIN_FREE_GB` changes it, and the environment wins. `0` switches the check off. A volume that cannot be measured passes. The refusal names both numbers and both settings.
4. **A shared tab exists only by the user's choice.** The message says `shared`, or the project has no repository or no commit. When git does not answer in 3 seconds, the project counts as one with commits, so the tab is refused rather than shared.
5. **A tab whose tree has disappeared does not move to the main checkout.** Its next turn is refused with 409 `worktree-missing`, and a wakeup writes the same error into the conversation. A turn runs only in a registered project or in one of its worktrees that git still lists.
6. **The setup is in `.marvin/worktree.json`:**

| Key | Meaning |
|---|---|
| `symlinkDirectories` | folders linked from the main checkout, such as `node_modules` |
| `copyIgnored` | patterns of git-ignored files that are copied, such as `.env` |
| `honorWorktreeInclude` | also use the patterns in `.worktreeinclude` (on by default) |
| `env` | variables for the tab's programs ([ADR-0110](./0110-worktrees-isolate-the-filesystem-not-the-machine.md)) |
| `sparseExclude` | folders left out of the checkout |
| `minFreeGb` | rule 3 |
| `deferredHeadings` | up to 32 more headings under which a brief lists work for later |

7. **Without that file MARVIN writes one,** with `"detected": true`, for the user to edit. It links the git-ignored folders `node_modules`, `.venv`, `venv`, `.pnpm-store`, `vendor`, `.yarn/cache` and `.gradle`, at the top or up to two levels below, and copies `.env`, `.env.*`, `.envrc` and `*.local`. An existing file is not detected again. When git does not answer, nothing is written, the tab is told so, and the next tab tries again. Build output is never linked: two tabs would write into it.
   - **The graph is never linked either,** also when `symlinkDirectories` names `graphify-out`: the graph wins over the file, the entry is left out and recorded with the reason. The tab gets its own copy ([ADR-0124](./0124-shell-reads-worktree-graphs-and-a-seeded-plan-spine.md)). The floor of rule 3 holds for that copy too.
8. **Setup does not overwrite and does not leave the tree.** Only git-ignored files are copied, at most 500 files and 50 MB together. A path that is absolute, contains `..` or passes through a link out of the tree is skipped. What was linked, copied and skipped is recorded, and the model is told. A single failed entry does not fail the tab; a full disk does.
9. **`sparseExclude` takes plain folder names only:** at most 64, each at most 200 characters, with letters, digits, `.`, `_`, `@`, `+`, `-` and spaces. An entry that does not fit is dropped, so the checkout becomes larger, never wrong. It needs git 2.36; an older git is refused by name.
10. **The file is hostile input,** like everything in a repository. It is read only when it is a regular file of at most 256 KB, and each value is checked where it is read.
11. **An implementer's tree** is made in the same way, all or nothing and with the same disk check, but without this setup ([ADR-0081](./0081-implementer-subagents-on-isolated-worktrees.md)). A tab that the supervisor opens always gets a new worktree.

## Consequences

- With a nearly full disk no new tab starts, although the shared checkout would still work. The user has to choose that.
- A linked `node_modules` is one folder for all tabs. An install in one of them changes it for the others.
- A tracked folder that was left out is missing for the tab's programs too. The model is told which ones.
- Changes in `.marvin/worktree.json` count for the next tab. The variables count for the next turn.

## Where it is enforced

- `rust/app/src/turn/chat.rs`: rules 1, 4 and 5; `rust/files/src/session_cwd.rs`: where a turn may run.
- `rust/trees/src/worktrees.rs`: `create_session_worktree`, `create_worktree`, `min_free_bytes`, `assert_sparse_capable_git`, `recover_interrupted`.
- `rust/base/src/disk.rs`: the disk floor, for a tree and for the graph in it.
- `rust/trees/src/setup.rs`: `read_setup_config`, `read_or_detect_setup`, `prepare_setup`, `safe_sparse_path`.
- Tests: `rust/trees/tests/atomic.rs`, `crash.rs`, `setup.rs`, `hostile.rs`, `pending.rs`.
- `macos/MARVINLogic/ServerRefusalText.swift`: the text in the app.
- The guide for users: `docs/guides/worktrees.md`.

## Alternatives not taken

- Fall back to the shared checkout with a notice: nobody reads it in time.
- Copy dependencies instead of linking them: minutes and gigabytes for each tab.

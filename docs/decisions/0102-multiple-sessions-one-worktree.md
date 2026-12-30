# ADR-0102 — Several tabs may share one checkout

**Status:** Accepted · **Date:** 2026-09-01

## Context

A git checkout has one HEAD and one set of files. When two tabs work in it, a `git checkout` or a `git rebase` in one of them changes every file the other is reading, and nothing tells either of them.

A tab has its own worktree by default ([ADR-0107](./0107-one-worktree-per-tab-and-a-multi-session-watch.md)). This record is about the tabs that the user chose to open in the project's own checkout: there, the answer is that the user sees the clash before it happens.

## Decision

1. **Sharing is allowed.** Two or more tabs may run in the project's checkout at the same time.
2. **A git command that would pull the files from under another tab asks first.** It asks when another session of the project has a turn running, or when this tab has a lane, because a lane means that the checkout is shared.
3. **What asks:**
   - moves HEAD: `checkout`, `switch`, `reset`, `pull`, `bisect`;
   - rewrites history: `rebase`, `merge`, `cherry-pick`, `commit --amend`, `filter-branch`;
   - rewrites the files: `stash`, `restore`, `am`, `apply`.
4. **What does not ask:** an ordinary `commit`, `add`, `push`, `fetch`, and the read-only forms (`stash list`, `stash show`, `worktree list`, `branch -l`, `-a`, `-v`, `-r`, `bisect log`, `bisect view`, `--help`). Edits to files are not asked about either.
5. **A command with too many parts to read counts as one that moves HEAD.**
6. **The card names the other sessions** and says what the command would do to them. Allow or deny is the user's; the card has no time limit.
7. **It asks in `gated` and in `auto`.** `full` waives it ([ADR-0115](./0115-full-auto-is-the-third-posture.md)). When no window is attached to answer, the command is refused.
8. **A lane splits the shared checkout by folder.** The user gives a shared tab a list of folders. `Edit`, `Write` or `NotebookEdit` by that tab on a file of the checkout outside its list asks. A link inside the lane that leads out of it counts as outside. A file outside the checkout is not a question of lanes.
   - A lane is matched by whole path parts: `src/api` does not cover `src/api-v2`. `.` covers everything.
   - At most 32 entries. An absolute path, or one that leaves the project with `..`, is refused with 400 `invalid lane`.
   - Each turn tells the model its lane.
   - `full` waives the lane question too.
9. **The user sets the lane** in the lane sheet, through `PUT /api/sessions/meta`. The model cannot reach that route.
10. **The supervisor does not start a turn in a shared checkout that another tab is using.** It gets the refusal `shared-busy`.
11. **A tab in its own worktree is never asked under these rules.** Its HEAD is its own.

## Consequences

- Two tabs in one checkout still see each other's uncommitted files, and a test run sees both. Only separate worktrees avoid that.
- **Lanes watch the edit tools only,** and only in the tab that has the lane. A shell command that writes outside the lane is not asked about, and neither is a tab without a lane that edits a file in the lane of another one.
- The git check reads the text of the command. `git -C <folder> checkout …` is not recognised, one read-only form anywhere in a command clears the whole command, and a quoted text that contains such a command asks without need.
- "Another session has a turn running" counts every session of the project, also one in its own worktree, so the question sometimes comes when nothing is at risk.

## Where it is enforced

- `rust/policy/src/shared_tree.rs`: which commands ask.
- `rust/policy/src/lanes.rs`: when an edit is outside the lane.
- `rust/runner/src/gate.rs`: `ladder`, the order of the questions; test `a_shared_checkout_asks_only_while_another_tab_is_at_work` in `rust/runner/tests/gate.rs`.
- `rust/sessions/src/meta.rs`: `normalise_lane`; `rust/followups/src/routes_tabs.rs`: the route.
- `rust/supervisor/src/send.rs`: `shared-busy`.
- `rust/turns/src/orch.rs`: `session_context`, what the model is told.
- `macos/MARVIN/LaneSheet.swift`: the lane editor.

## Alternatives not taken

- Forbid two tabs in one checkout: the user needs it for short, related work.
- Lock files while a tab edits them: git changes many files at once, and a forgotten lock stops all work.

# ADR-0111 — A closed tab leaves commits, or nothing

**Status:** Accepted · **Date:** 2026-09-10

## Context

A tab with its own worktree can hold work in three forms: merged commits, commits on its branch, and files that were never committed. If closing a tab leaves uncommitted files in a folder nobody opens again, that work is lost without anyone deciding so. If closing asks the same question every time, people stop reading it.

## Decision

1. **After a tab is closed, its work is in a commit or was thrown away by the user.** Nothing stays behind as uncommitted files.
2. **The app asks only when there is something to decide,** on facts read from git at that moment:

| The tab's tree | What happens |
|---|---|
| a turn is running | offer to stop it first; nothing is closed under a running turn |
| shared checkout, a draft, or no tree | close |
| merged or empty, and clean | close and remove the tree without a question |
| merged or empty, with uncommitted files | keep, or discard |
| has commits | keep (the default), merge into the named branch, or discard |

   When git did not answer in time, the app asks instead of removing something without a question.
3. **Keep and merge commit first.** Uncommitted files become the commit `chore: work in progress from tab <name>`, with the project's hooks and at most 10 minutes for them.
4. **A step that fails leaves the tab open.** `POST /api/sessions/close` answers 409 with `turn-live`, `worktree-lost`, `commit-failed`, `worktree-dirty` (a merge without a commit was asked for), `merge-failed` or `discard-failed`, and says why.
5. **Discard means discard for files, not for commits.** Uncommitted files are gone. Before a branch is deleted, commits that nothing else holds get the ref `refs/marvin/archive/<branch>/<time>`. When that ref cannot be written, the branch is not deleted. This holds for every branch MARVIN deletes, in the sweep too.
6. **Only the tree of a closed tab can be discarded,** and only one directly in `.marvin/worktrees/`.
7. **A branch gets the name of the work.** At the end of the first turn with a commit, `marvin/tab/<name>` is renamed once, after the subject of the tab's own first commit. Commits that came from the base or from another tab do not count, and a name that is taken is not used. The folder keeps its name.
8. **A tab gets a readable title:** what the user typed first, without the marks of attached files; without any, the name of the branch.
9. **A closed tab can be opened again.** When its branch was kept, the tab continues in the same tree. When it was merged or is gone, a new tree is cut and the conversation goes on in it.
10. **Closing a tab and stopping a turn are the user's.** The supervisor starts no turn in a tab whose last turn the user stopped, until the user goes on there. It closes a tab only as far as the user allowed it ([ADR-0127](./0127-a-supervisor-session-oversees-the-tabs.md), [ADR-0151](./0151-a-mandate-lets-the-supervisor-act-for-the-user.md)).

## Consequences

- Kept branches wait in Source Control until the user merges or discards them ([ADR-0103](./0103-implementer-branch-lifecycle.md)).
- A commit hook that fails keeps a tab from closing with keep or merge. The user fixes the cause or discards.
- The app always asks for the commit of rule 3. A caller of the route that asks to keep and leaves out `commitFirst` closes the tab with its uncommitted files still in the folder; the sweep does not remove such a tree.
- Going from a worktree to the shared checkout with merge does not commit uncommitted files first.
- **A tab that is not closed is not covered.** Its uncommitted files are only in its folder.
- The archive refs are not cleaned up by MARVIN. They are listed with `git for-each-ref refs/marvin/archive`.

## Where it is enforced

- `rust/sessions/src/close.rs`: `close_session` (rules 1, 4).
- `rust/followups/src/routes_tabs.rs`: the routes for closing and switching; tests in `rust/followups/tests/stop_and_close.rs`.
- `rust/trees/src/merge.rs`: `commit_work_in_progress`; `rust/trees/src/worktrees.rs`: `delete_branch_preserving`, `discard_worktree`, `name_session_branch`; tests in `rust/trees/tests/naming.rs`.
- `rust/supervisor/src/send.rs`, `rust/supervisor/src/verbs/trees.rs`: rule 10.
- `macos/MARVINLogic/TabCloseDecision.swift`: the table of rule 2; `macos/MARVIN/ChatTabCloseDialog.swift`; `macos/MARVINLogic/SessionTitle.swift`.

## Alternatives not taken

- Always ask on close: people click through it.
- Delete kept trees after some days: age says nothing about the worth of the work.
- Commit after every turn: it fills the branch with states nobody wants to read.

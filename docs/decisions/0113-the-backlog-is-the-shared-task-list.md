# ADR-0113 — The backlog is the shared task list of all tabs

**Status:** Accepted · **Date:** 2026-09-11

## Context

Several tabs work on one project at the same time, each in its own worktree. Two of them can find the same bug and both repair it. A tab that looks at the backlog in its own worktree sees a copy from the moment its branch was cut, and trusts something that is long out of date.

## Decision

1. **There is one live backlog, in the project's folder.** All tools and routes work on that one, from every tab.
2. **A tab claims an item before it works on it.** `backlog_claim` sets a provisional or open item to `doing` and records the session, the branch and the time. It is the first step of work on any item, also one that the tab parked itself.
3. **A second claim is refused and names the holder**, as `tab: <branch>` or, without a branch, `session <first 8 characters>`. The same tab may claim again. A closed item has to be opened first. A claim needs a session. There is no expiry: the claim ends when the item is closed or set back to `open` or `provisional`.
4. **Everybody sees who holds what.** `backlog_list` and the index show the holder, the Sessions pane shows what each tab holds, and adding a near-duplicate of a held item names the holder.
5. **Plan in the app claims the item for the tab.** When another tab holds it, the app asks: switch to that tab, or plan here anyway, which takes the claim over. The route answers such a claim with 409, `code: "held"`, `holder` and `holderSessionId`.
6. **When an item is resolved, the tabs it concerns are told.** After `backlog_resolve` with `done` or `dismissed`, every other open tab whose branch touches a file that the item names gets a notice; when the item names none, all of them do. At most ten tabs per item. The notice goes into a running turn, or waits for the tab's next one. It never starts a turn.
7. **The notice is information, not an order.** It says that it comes from another tab and is not an instruction from the user.
8. **The copy in a worktree is refused.** `Read`, `Grep`, `Glob` and shell commands that aim at `.marvin/backlog/` or `.marvin/backlog.md` in the tab's own worktree are denied, and the message names the tools. The live files may be read by their absolute path. In the permission mode `full` this check is off.
9. **Each session in a worktree is told so at its start**, with the advice to look for a matching item marked `doing` before it repairs something it found by itself.

## Consequences

- Two tabs rarely do the same work, without a coordinator between them.
- **A claim is a sign, not a lock.** A tab that never calls `backlog_claim` can do the work anyway.
- A tab that is closed keeps its claim until somebody takes it over or sets the item back. An item whose tab is closed can still be closed by a commit.
- The refusal in rule 8 does not cover `Edit` and `Write`. A change to the copy in a worktree is possible and reaches nobody.
- An item that the user closes in the app, or that a commit closes, sends no notice.

## Where it is enforced

- `rust/notes/src/backlog/mod.rs`: `claim_backlog_item`; `rust/notes/src/backlog/notify.rs`: `notify_tabs_of_resolution`, `resolution_notice_text`; `rust/runner/src/tabs.rs`: which tabs are open and how a notice reaches one.
- `rust/policy/src/containment.rs`: `backlog_snapshot_target`. `rust/turns/src/orch.rs`: what a session in a worktree is told. `rust/app/src/notes.rs`: `patch`, the answer 409.
- `macos/MARVIN/ChatPreviewView.swift`: `promoteBacklog`, `HeldItemPrompt`; `macos/MARVIN/SessionRegistry.swift`: `refreshClaims`; `macos/MARVIN/BacklogService.swift`.
- Tests: `claims_with_a_holder_and_refuses_a_second_claimant` in `rust/notes/tests/backlog.rs`; `rust/notes/tests/backlog_notify.rs`.

## Alternatives not taken

- A claim that expires: a tab may work on an item for days, and an expired claim is the same as none.
- A new task list for tabs only: two lists of the same work.
- Merge the copies of the worktrees: the store is not part of the branch's work.

# ADR-0103 — The state of a worktree is read from git

**Status:** Accepted · **Date:** 2026-09-01

## Context

MARVIN creates worktrees for tabs and for implementers. The user merges their branches in a terminal, in another tab or on the git server, and MARVIN is not there to see it. A state written down by MARVIN is wrong from that moment on.

Worktrees and branches also pile up. Something must remove the ones that are spent, and must never remove one that holds work.

## Decision

1. **The state is worked out from git at every read, not stored.** The registry `.marvin/worktrees.json` holds what git does not know: which tab or task the tree belongs to, its base commit, when it was made, when it was finished. A `mergedInto` value in that file is never trusted.
2. **The states, in this order:**

| State | When |
|---|---|
| dropped | the branch is gone and there is no checkout: the record is removed |
| `session` | a tab holds the tree and has not been closed |
| `running` | an implementer task is bound to it, has not finished, and the tree is younger than 24 hours (`MARVIN_WORKTREE_RUNNING_STALE_HOURS`) |
| `empty` | the branch has no commit of its own past its base |
| `merged` | another ref contains the branch, or its content is already in the target branch |
| `ready` | everything else: finished work that waits for the user |

3. **`merged` is proven in two ways.** Another ref reaches the branch (its own copy on a remote does not count), or merging it into its base branch or into the current HEAD would change nothing. The second one finds squash merges.
4. **Doubt counts as work.** When git cannot count the commits or cannot give the status, the tree is treated as holding work.
5. **Trees that MARVIN did not record are taken in.** A branch `marvin/*` or a checkout under `.marvin/worktrees/` that the registry does not know gets a record. An adopted tab branch counts as `session`.
6. **The sweep removes only what is spent:** `empty` and `merged` trees with a clean checkout. It never touches `running`, `session` or `ready`, a tree with uncommitted or untracked files, a tree whose tab has a turn running, or a checkout outside `.marvin/worktrees/`. An adopted tab tree is removed only when it is merged and no open tab uses its path.
7. **It asks git again right before it deletes.** A tree that gained a commit, a file or an owner since the first look stays, and `worktree.sweep.refused` is recorded. A checkout whose HEAD holds commits that no branch has stays.
8. **Deleting a branch keeps its commits.** The rule and the archive refs are in [ADR-0111](./0111-nothing-survives-a-tab-without-a-commit.md). A branch that MARVIN did not create is never deleted. A branch that a queued tab is to start after stays until that tab has opened, and also while the queue cannot be read ([ADR-0133](./0133-an-approved-queue-the-user-approves-a-list-once.md)).
9. **An unreadable registry stops the sweep** for that project. Nothing is removed on a guess.
10. **When it runs:** when the engine starts, for every registered project; after a tab with a tree is closed; after an implementer ends without a commit; through the tool `worktree_sweep`; and through the sweep action of `POST /api/worktrees`.
11. **Removing one tree by hand is stricter than the sweep.** `worktree_remove` and the drop action remove the checkout and keep the branch. They refuse the tree of an open tab, a `running` tree, uncommitted work, and commits that no branch has. `force` overrides these four, and the tool then asks the user (rule 7 of [ADR-0107](./0107-one-worktree-per-tab-and-a-multi-session-watch.md)). A checkout outside `.marvin/worktrees/` is never removed.
12. **The user decides about `ready` trees** in Source Control: merge, prepare a merge request, or discard. MARVIN shows commits, changed files, lines and whether the merge would conflict ([ADR-0109](./0109-batch-integration-and-metered-ci.md)).

## Consequences

- A merge made anywhere is noticed at the next read, without telling MARVIN.
- Reading the state costs git calls for every tree, so the watch keeps an answer for a short time (rule 14 of [ADR-0107](./0107-one-worktree-per-tab-and-a-multi-session-watch.md)).
- An implementer that dies keeps the state `running` for up to 24 hours.
- A folder is first renamed and then deleted in the background. One that could not be removed or put back is left under a name that starts with `.kept-`.

## Where it is enforced

- `rust/trees/src/lifecycle.rs`: `reconcile_one`, `merged_into`, `adopt_orphans`, `sweep`, `sweep_reconciled`, `work_only_here`.
- `rust/trees/src/worktrees.rs`: `remove_worktree`, `delete_branch_preserving`, the registry.
- `rust/app/src/turn/trees.rs`: the sweep when the engine starts; `rust/followups/src/routes_tabs.rs`: the sweep after a close.
- Tests: `rust/trees/tests/lifecycle.rs`, `safety.rs`, `stale_merged.rs`, `removal_refused.rs`, `registry.rs`.
- `macos/MARVINLogic/WorktreeSections.swift`: how the app groups them.

## Alternatives not taken

- Store the state and update it on each action: it is wrong after the first merge in a terminal.
- Delete old trees after some days: age says nothing about whether the work was taken.

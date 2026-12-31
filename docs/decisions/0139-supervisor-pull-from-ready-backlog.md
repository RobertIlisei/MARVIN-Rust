# ADR-0139 — The supervisor pulls the next ready backlog item

**Status:** Accepted · **Date:** 2026-11-27

## Context

The approved queue ([ADR-0133](./0133-an-approved-queue-the-user-approves-a-list-once.md)) runs empty when nobody writes the next brief, while the backlog holds work that is described well enough to start. Tabs that pick their own work would break the rule that the backlog is a parking lot and not a queue agents pull from ([ADR-0044](./0044-project-backlog.md)).

## Decision

The pull is in the engine and off by default. The app has no view of it yet.

1. **Ready.** An item can be marked `ready` by the user or by the supervisor with grounds, never by a tab. It must be open and not provisional, carry a brief, wait on nothing, have a release and a priority, fit one tab, and touch no boundary path unless the user's policy allows it. It is checked again when it is pulled; an item that fails is unmarked with the reason and not started. The user can unmark any item.
2. **The pull is code.** When a slot frees, the engine ranks the items by the user's policy and starts one tab for the first. The model neither chooses nor writes the brief. The tab opens like any other of the supervisor's: a fresh worktree, no wider than the policy's posture, supervisor-touched.
3. **One item, one tab.** The supervisor records the claim. The tab cannot claim another item. A tab that ends unfinished gives the item back as open, not ready, with a note; after two pulls only the user can mark it again. A refused start skips the item and waits before the next try.
4. **The user's policy** is one file in the supervisor's data folder, never in the project. It holds the switch (off by default), the order, excluded releases and tags, caps on tabs and pulls per day, limits for load, memory and swap, hours, posture, delegation (at most `answer-questions` unless the user writes more) and who may mark items ready (the user and the supervisor). An invalid file turns the pull off. No value lowers the disk floor of [ADR-0122](./0122-a-tab-gets-its-worktree-or-is-refused.md). Every ledger line names the policy it was made under.
5. **What stays the user's:** everything in [ADR-0127](./0127-a-supervisor-session-oversees-the-tabs.md) §4. A pulled tab asks for each in every posture.
6. **The pull never** starts two tabs for one item, starts a tab in a shared checkout, lets a tab start anything, or closes an item. A pulled tab may only propose that its item is done; it closes when its commit reaches the integration branch, or when a person or the supervisor closes it with evidence. The proposal answers the check at the finish for the item it holds. What the tab filed itself it may keep, or propose as done when it repaired it, because the finish asks it to decide about what its own change caused; it settles nobody else's item.
7. **Off, then shadow, then on**, as ADR-0127 §8 requires, with a daily cap and the emergency stop.

## Consequences

- The brief of an item becomes a tab's first message. It is text from the project: it sets the task and never grants a right.
- A badly described item can cost a tab's work before anybody reads it.

## Where it is enforced

`rust/supervisor/src/pull.rs` (what is pulled and when), `rust/supervisor/src/starts.rs` (one start, one tab) and `rust/notes/src/backlog/` (the ready mark).

## Alternatives not taken

- **Tabs that take their own work.** No person between them.
- **A policy file in the project.** A cloned repository could switch on its own pulls.
- **A click for each pull.** That is the shadow stage.

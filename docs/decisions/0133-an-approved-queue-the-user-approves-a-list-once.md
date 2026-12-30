# ADR-0133 — An approved queue: the user approves a list once

**Status:** Accepted · **Date:** 2026-11-11

## Context

A user with twenty pieces of work wants a tab to open whenever one closes. One card per tab would be approved unread. A model that opens tabs when it sees fit is what [ADR-0127](./0127-a-supervisor-session-oversees-the-tabs.md) forbids.

## Decision

The queue is a list of briefs the user approved as a list. Opening a tab from it is the user's act, given in advance, limited by a cap and checked again at the moment of opening. The engine opens the tabs; no model decides when.

**The entries**

- An entry holds an id, a title, a brief, a posture, the ids it comes `after`, and optionally a `scopeRef`. The supervisor proposes entries on a card (`propose_queue`, 1 to 20 at a time, at most 50 live). The user approves all or a selection. An entry nobody approved never opens.
- The only other approval is a mandate the user gave for opening tabs ([ADR-0151](./0151-a-mandate-lets-the-supervisor-act-for-the-user.md)). Such an entry records the mandate and is checked against it again when it opens; if it ended, the entry waits for the user.
- An approved entry expires after 7 days unopened. The order is part of what was approved: the supervisor may hold an entry with a reason, not reorder. Only the user releases or removes one.
- One entry is one tab. A tab outside the queue still needs its own card.

**Opening**, when all of these hold: the supervisor is running and not paused or stopped, a slot is free, every `after` branch is merged, the disk floor holds, the guard passes, the scope check passes. Each tab gets a fresh worktree at the approved posture ([ADR-0122](./0122-a-tab-gets-its-worktree-or-is-refused.md)), at `answer-questions`. A lock allows one opener per project. The queue is looked at when a tab closes, a turn ends or the queue changes. An opening a crash interrupted is shown to the user and not repeated.

**Decisions**

1. **The guard command is the user's, not the repository's.** The queue may have one command whose failure means "do not open now". It is stored with the queue in the supervisor's data folder and set only on a card that shows it whole; a new text needs a new click. A command from a file of the project would run the code of whoever wrote the project. It runs in the project folder with a 30-second limit; only its exit status counts, and a guard that cannot be read holds the queue. Like the standing merge ([ADR-0134](./0134-a-standing-merge-authorisation-behind-the-gate.md)), it counts only when the approved card, the ledger and the file agree. A guard that no card gave is not run; one that is missing from the file or changed there holds the queue and the merges, and a card says so.
2. **The cap counts every open tab** of the project except the supervisor's own session, whoever opened it. A tab counts while it is live or was used within 7 days; one that cannot be read counts too. The queue never closes a tab to make room.
3. **"Merged" is read from git** ([ADR-0103](./0103-implementer-branch-lifecycle.md)), so a branch the user merged in a terminal releases its successors.
4. **The cap is the user's:** 1 by default, 0 to 20. The supervisor may lower it for a while with a reason and restore it up to the user's number, never raise it. Lowering, restoring and holding follow its `posture` category, so in shadow they are proposals.
5. **Scope is checked, not remembered.** With a `scopeRef` (a file of the project and a heading), the entry opens only while its id stands under that heading, and not under a heading the project lists as `deferredHeadings` in `.marvin/worktree.json`. A miss holds the entry and raises a card. That file is only compared with text, never run. A list of more than 5 entries without any `scopeRef` shows a warning.

## Consequences

- The user reads one list instead of twenty cards.
- A brief approved six days ago may open against a changed project.
- A project without a guard and without `scopeRef` has only the cap, the order and the disk floor.

## Where it is enforced

- `rust/supervisor/src/queue.rs`: entries, limits, cap, guard; `rust/supervisor/tests/port_stores.rs`.
- `rust/supervisor/src/opener.rs`: `open_tab_count`, `global_block`, `entry_block`, `guard_block`, `open_queued`; `rust/supervisor/tests/port_opener.rs` (`an_entry_nobody_approved_never_opens`, `a_burst_of_events_never_passes_the_cap`).
- `rust/supervisor/src/scope.rs` (`check`), `shell.rs` (`run_guard`), `locks.rs`, `approvals.rs` (`guard_refused`).
- `rust/trees/src/setup.rs`: reads `deferredHeadings`.
- `macos/MARVIN/SupervisorQueueViews.swift`.

## Alternatives not taken

- **One card per tab.** Thirty cards are approved unread.
- **The supervisor decides when to open.** A model starting sessions on its own judgement.
- **The guard in the project's `worktree.json`.** See decision 1.

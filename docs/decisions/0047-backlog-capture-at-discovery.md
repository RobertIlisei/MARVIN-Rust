# ADR-0047 — A follow-up is captured when it is noticed

**Status:** Accepted · **Date:** 2026-06-22

## Context

If a follow-up may be saved only after the user agreed, it is saved at the end of the work or not at all. By then a long turn or a compaction has lost it. If everything is saved without asking, the backlog fills with things nobody wants. Capture and consent therefore have to be two steps.

## Decision

1. **Capture at once, without asking.** The moment MARVIN notices work that is out of scope, it calls `backlog_add` with `provisional: true`, also in the middle of a task and also when the finding has nothing to do with it.
2. **Provisional means: not yet accepted.** The item is stored and shown with `[?]`, and it does not count for the cap on open items ([ADR-0044](./0044-project-backlog.md)). `provisional` left out or `false` is for an item that the user has confirmed.
3. **The user decides at the end.** At the scope-met handoff MARVIN lists what it parked (`backlog_list` with `status: provisional`) and proposes keep or dismiss for each. `keep` makes an item `open`, `dismissed` closes it. The app has the same review: the scope Review in the backlog window.
4. **There is a bar for capture.** An item is parked only when it is actionable, really out of scope, and costly to find again. Everything else is said in the reply. What the model's own change broke is not a follow-up at all ([ADR-0121](./0121-own-change-consequences-are-not-parked.md)).
5. **Keep or dismiss in bulk names its count.** The buttons say how many items they touch, a question asks again with that number, and only provisional items can be in it.
6. **A provisional item is not closed by a commit.** A `Fixes-Backlog` trailer waits until the item is kept.

## Consequences

- Nothing that was noticed is lost because the turn ended early.
- **Nothing enforces the bar or the review.** Both are prompt text. The code refuses content that is no work, and near-duplicates. A provisional item that nobody looks at for seven days is reported by the review of the backlog ([ADR-0063](./0063-backlog-groomer-review-not-execute.md)).
- The same title added again as provisional never takes an open item back.

## Where it is enforced

- `rust/notes/src/backlog/mod.rs`: `add_backlog_item`, `set_backlog_status`; `rust/notes/src/tools/backlog.json`: the instruction at the tool. Test: `rust/notes/tests/backlog.rs`, the tests with `provisional` in their names.
- `rust/context/src/texts.rs`: `CORE_BEHAVIOR`, the bar and the review at the handoff.
- `macos/MARVINLogic/BacklogBrowse.swift`: `BacklogBulk`, `BacklogRowActions`; `macos/MARVIN/BacklogPanel.swift`: the review scope and the bulk bar.

## Alternatives not taken

- Ask before each capture: it interrupts the work for something that can wait.
- Drop provisional items after some days: that deletes findings which nobody has judged.
- Let the model decide keep or dismiss: it would approve its own notes.

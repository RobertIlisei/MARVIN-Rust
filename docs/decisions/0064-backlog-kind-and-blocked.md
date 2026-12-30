# ADR-0064 — A backlog item has a kind, and blocked is not a status

**Status:** Accepted · **Date:** 2026-08-14

## Context

Severity says how much an item matters. It does not say what sort of work it is, so the list cannot be filtered for the bugs, and a question that needs an answer looks like work that needs a commit.

An item that waits for somebody outside the project is not done and not dismissed. As a status, `blocked` would replace the one it has, and it would be lost whether somebody is working on it.

## Decision

1. **`kind`** is one of `bug`, `feature`, `investigate`, `test`, `docs`, `chore` or `unspecified`. `investigate` is for an item whose result is a decision and not a change.
2. **MARVIN sets the kind at every capture.** The tool says so, and answers `UNCLASSIFIED` when a new item has none. `unspecified` is only for an item that really spans several kinds: a wrong kind is one click to correct, and an unclassified backlog cannot be filtered.
3. **`type` is another name for `kind`**, with `bug`, `chore`, `debt` (becomes `chore`) and `idea` (becomes `feature`). When both are given, `kind` wins.
4. **`blocked` is a field of its own**, next to the status. An item can be open and blocked. `blockedOn` says in one line what it waits on, cut at 200 characters. `waitsOn` is another name for `blockedOn` and also sets `blocked`.
5. **A field that is left out keeps its value**, also when the same title is added again. An empty text clears it.
6. **A change of kind or blocker does not count as work on the item.** `updated` stays, so classifying a list does not hide that it is old.
7. **The review uses both.** A blocked item is never called stale, and never an aging bug. An `investigate` item is never called stale. An item that is blocked without a reason is reported ([ADR-0063](./0063-backlog-groomer-review-not-execute.md)).
8. **The app** shows kind and blocker, lets the user change them in the detail view, and can hide kinds in the list. The choice is remembered.

## Consequences

- Files without these fields stay readable; the kind is then `unspecified`.
- Nothing forces the model to choose the right kind, or to say what a blocked item waits on.

## Where it is enforced

- `rust/notes/src/backlog/mod.rs`: `KINDS`, `TYPE_ALIASES`, `update_backlog_item`; `rust/notes/src/tools/backlog.rs` and `backlog.json` next to it: the arguments and the advice.
- `macos/MARVINLogic/BacklogItem.swift`, `macos/MARVIN/BacklogDetailView.swift`, `macos/MARVIN/BacklogPanel.swift`.
- Tests: `rust/notes/tests/backlog.rs` (`an_omitted_kind_on_re_add_keeps_the_classification`, `a_kind_or_blocked_edit_leaves_updated_alone`), `rust/notes/tests/backlog_index.rs` (`type_writes_kind_and_waits_on_writes_blocked_on`).

## Alternatives not taken

- Free tags: everybody writes them differently, and no filter works.
- `blocked` as a status: an item that is being worked on can also be waiting.
- Guess the kind from the words of the title: the model has the context and knows better.

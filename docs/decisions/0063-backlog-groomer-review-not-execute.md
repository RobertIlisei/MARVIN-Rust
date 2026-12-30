# ADR-0063 — The backlog can be reviewed, and the review changes nothing

**Status:** Accepted · **Date:** 2026-08-12

## Context

A backlog that takes in findings without asking collects duplicates, old items, captures nobody judged, and references to files that are gone. If nobody can see through it any more, it is as good as no backlog.

A loop that tidies up and works through the items by itself is another matter. Agents that run unattended declare work done too early and try too much at once, and the rule that the backlog never starts anything ([ADR-0044](./0044-project-backlog.md)) would fall.

## Decision

1. **`backlog_groom` reviews and reports. It writes nothing.** It is one function over the items, without a model. The same report comes from the tool, from `GET /api/backlog/groom`, from the command `/groom`, and from Review in the backlog window, where it marks the rows.
2. **What it reports**, only about live items, in this order:

| Finding | When |
|---|---|
| `duplicate` | items that resemble each other; one finding for a whole group |
| `dangling-reference` | the item names a file that does not exist |
| `unreviewed` | provisional for 7 days or more |
| `aging-bug` | kind `bug`, not blocked, untouched for 14 days or more |
| `aging-high-severity` | high severity and `open`, created 14 days ago or earlier |
| `blocked-without-reason` | blocked, and nothing says on what |
| `stale` | untouched for 30 days or more, not blocked, not of kind `investigate`, and without another finding |

3. **Only a path with a folder in it is checked**, and a path outside the project counts as present. Without access to the files the check is left out.
4. **At most 25 findings**, and the report says when it was cut. `staleDays` and `maxFindings` change the two numbers.
5. **Every finding is a guess, and the user decides.** The report ends with the instruction not to resolve, merge, re-prioritise or edit anything because of it. The prompt, the tool description and `/groom` say the same: relay the findings as questions.
6. **No execution.** Nothing here picks an item or starts work on one.

## Consequences

- A review is cheap and can be run at any time.
- **Rule 5 is an instruction, not a gate.** The model has tools that could change the items. A subagent does not: those are refused to it.
- The checks go by words, dates and file names. An item may be done although its file still exists, and an old item may still be right.

## Where it is enforced

- `rust/notes/src/backlog/groom.rs`: the checks, the thresholds and the text of the report. Test: `rust/notes/tests/backlog_groom.rs`.
- `rust/notes/src/tools/backlog.rs` and `rust/notes/src/tools/backlog.json`: `backlog_groom`; `rust/app/src/notes.rs`: `get_groom`.
- `rust/settings/src/tables.rs`: `NATIVE_COMMANDS`, the text of `/groom`; test `groom_expands_to_an_instruction_that_forbids_acting` in `rust/settings/tests/slash.rs`.
- `macos/MARVIN/BacklogPanel.swift`: `runGroom`, `groomStrip`.

## Alternatives not taken

- An autonomous loop over the backlog: see the context. What a supervisor may do with it one day is in [ADR-0139](./0139-supervisor-pull-from-ready-backlog.md).
- Let a model judge the items: it costs a turn each time, and its answer changes from run to run.
- Apply the safe findings automatically: no finding is safe enough to close somebody's item.

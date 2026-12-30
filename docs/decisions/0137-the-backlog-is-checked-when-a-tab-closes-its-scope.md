# ADR-0137 — The backlog is checked when a tab closes its scope

**Status:** Accepted; the state "done, waiting to merge" is not built · **Date:** 2026-11-24

## Context

A tab claims a backlog item ([ADR-0113](./0113-the-backlog-is-the-shared-task-list.md)), does the work, says scope met, and the item stays `doing` for ever. Or the work finishes an open item that nobody claimed, and the next tab does it again.

The opposite mistake is worse. An item that is closed because the work looked related disappears from every list although it is not finished.

## Decision

When a turn ends with the scope-met text, MARVIN reads the project's backlog. **It never closes an item itself.** The model does that with evidence, or the user does.

1. **Claimed items hold up the close.** While this session still holds items with the status `doing`, the close is refused and the items are named. The model resolves each one with its evidence, or sets it back to `open` with a note on what remains. This also holds for a turn that a machine started. After 2 refusals in a turn the close passes and `backlog.close.bypass` is recorded.
2. **Open items that name an edited file are suggested.** When no claim holds up the close, MARVIN lists at most 3 open items that nobody holds and whose title or text names a file this turn edited. This happens once per turn. The message says to read them and to resolve only what the work really finished. Doing nothing is a complete answer. The path must be written with its folder; a similar title is not enough.
3. **Not built: "done, waiting to merge".** An item resolved on a branch that is not merged is `done` at once, although the branch can still be thrown away. It would need the branch on the item and a state derived from git.

A turn that does not claim scope met is left alone. A backlog that cannot be read never holds up a close. `MARVIN_DESIGN_HOOKS=measure` in the engine's environment only records what would happen.

## Consequences

- A tab cannot leave a claim behind without a word. The price is one more step at the close.
- A suggestion can be wrong, when many items name the same file.
- The check has no row in the Practice pane.

## Where it is enforced

- `rust/hooks/src/turn_close.rs`: `backlog_close_candidates`, `decide_backlog_close`, `RELATED_AT_CLOSE_MAX`; the texts in `rust/hooks/src/texts.rs`; `rust/runner/src/design.rs` calls it, after the check of the plan and before the check of the skills.
- Tests in `rust/hooks/tests/close.rs`: `the_backlog_at_the_close`, `which_items_are_candidates`, `claimed_items_block_twice_even_on_a_machine_turn`.

## Alternatives not taken

- Close matching items automatically: this is the mistake to avoid.
- Match on similar titles: good between two items, too loose between an item and a day's work.
- Check at the end of every turn: a tab ends many turns waiting for a job, and only the claim to be done can be contradicted.

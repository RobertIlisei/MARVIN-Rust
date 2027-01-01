# ADR-0121 — What your own change breaks is not parked in the backlog

**Status:** Accepted · **Date:** 2026-09-28

## Context

A change can break something in another layer: a deleted file that a script still names, a new configuration key that one of three environments does not have, a route that the app still calls under its old name. The code graph does not see these, because they are matches of text and not calls.

When MARVIN does notice such a thing, the backlog is a tempting place for it. There it looks like a found problem, but it is an unfinished part of the change that caused it, and the branch gets merged without it.

## Decision

1. **`graph_change_impact` also looks for cross-layer references.** Under that heading it lists places outside the branch whose text names something the branch changed. The result says that these are matches of text, not calls. It looks for:
   - a changed configuration, script or infrastructure file, by its name (at least 8 characters, or `Dockerfile` and `.env*`; not names that every project has, such as `package.json`);
   - a removed constant or configuration key that the branch has nowhere any more;
   - parts of paths in changed lines;
   - a gap: a new name in a list of siblings, missing in another file that lists at least 2 of the same siblings.

   It uses `git` on this repository only. Documents and generated folders are skipped, tests come last. A name found in more than 150 lines is reported as too widespread. There are at most 80 names, 8 places for each, and 40 gaps.

   The names are looked for by the engine itself, all together in one pass over the tracked files, so the time does not grow with their number. Whether a value is new is told from the same pass: a file that is the same as in the base is read once, and only the files that differ are read again as the base had them. After 8 seconds the pass stops, and the answer then says how many files it did not read.
2. **A commit that needs a review needs the impact as well.** When the project has a graph and the review gate asks for a review ([ADR-0104](./0104-ship-review-gate.md), rule 9), `graph_change_impact` must have run in the same turn. It refuses every time until then ([ADR-0158](./0158-the-working-rules-are-the-users.md), rule 5). The gate is the row `builtin:ship-impact` of the Practice pane. When the user lets it give way, the commit passes after 2 refusals and `ship.impact.bypass` is recorded.
3. **At scope-met, parked items that name the own change are asked about.** When a turn ends well with scope met, MARVIN takes the items this session captured and the user has not yet confirmed (`provisional`), and compares them with the session's own change.
   - The own change is, in a worktree, the tab's own commits without merges plus the uncommitted files, and in the shared checkout the files this turn edited.
   - An item matches when it names the path of a changed file, a file name of at least 8 characters that is not a common one, a long name of a type, an ADR number of the change, or its branch (at least 12 characters). Files in `.marvin/` do not count.
   - A match starts a corrective turn ([ADR-0057](./0057-workflow-completion-guard.md)) with four answers: fix it and set the item to done; keep it with a note that the problem was there before; hand it over (rule 6); or leave it and do not claim scope met.
4. **The rule is also in the prompt:** never park a consequence of your own change.
5. **A decision record is recognised in `docs/adr/` and in `docs/decisions/`**, because projects use either.
6. **A consequence can be handed over, in writing.** The line is `Handed over: <item-id> to <who> — <reason>` in the closing message. The recipient and the reason are both needed. MARVIN writes a dated note on the item with a reason of up to 300 characters. The item stays provisional, so the user still decides whether to keep it. When the note cannot be written, the item is asked about as before. The line also works in a turn that a machine started.
7. **The brake.** Each item holds up the scope-met close at most twice in a session. The count is kept with the session, so a restart does not reset it. The third close passes, the item gets a note, and `own.consequence.bypass` is recorded.

## Consequences

- A real problem that was there before can still be parked; it takes one sentence of reason.
- The match is on names. A consequence that names no file, branch or record of the change is not found.
- At most 12 items are asked about at one close.
- Rules 3, 6 and 7 have no row in the Practice pane.

## Where it is enforced

- `rust/graph/src/cross.rs`, `rust/graph/src/tracked.rs` and `rust/graph/src/mcp.rs`: the references. Test: `rust/graph/tests/cross_layer_refs.rs`.
- `rust/hooks/src/design.rs`: `check_ship_impact`. Test: `rust/hooks/tests/ship.rs`.
- `rust/hooks/src/guard.rs`: `own_change_tokens`, `own_change_consequences`, `parse_handovers`, `partition_own_consequences`, `build_reconcile_prompt`, `OWN_CONSEQUENCE_MAX_BLOCKS`; `rust/followups/src/own_consequence.rs`: `settle`; `rust/app/src/turn/after.rs`: `own_consequences`; `rust/trees/src/worktrees.rs`: `session_own_changes`.
- `rust/context/src/texts.rs`: `CORE_BEHAVIOR`; `rust/runner/src/run.rs`: the two folders of rule 5.
- Tests: `consequences_of_the_own_change` and `the_reconcile_prompt` in `rust/hooks/tests/close.rs`.

## Alternatives not taken

- Refuse `backlog_add` for such items: the finding would be lost, and at that moment nobody knows whether it was there before.
- `git grep` with all the names: above about 1,200 names the expression is too large, and a list is tried name by name on every line. A branch of 544 changed files took over 30 seconds, and the search ran out of time without an answer.
- Add these references to the graph: a match of text is weaker than a call, and mixing them would make both less trustworthy.
- Let the model judge whether an item belongs to its change: it is the one that parked it.

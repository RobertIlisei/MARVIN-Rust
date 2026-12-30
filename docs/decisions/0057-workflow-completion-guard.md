# ADR-0057 — "Scope met" is checked against the plan and the records

**Status:** Accepted · **Date:** 2026-07-24

## Context

MARVIN closes finished work with "Scope met" and a marker. The same turn can leave open steps in the plan, a decision record without a tick in its `## Scope of Done`, or an open condition of the advisor. Then the plan says "not done" and the message says "done", and the next session believes one of them.

The engine can compare the two. It cannot know which one is true, so it asks MARVIN to look again and never ticks anything itself.

## Decision

1. **When the check runs.** After a turn that ended well and whose last message contains the marker `<!-- marvin:scope-met -->`. A message that also says that the scope is not met does not count as a close.
2. **What is a gap:**
   - an open step in the stored plan, or an open row in the turn's last `TodoWrite`. Either one is enough ([ADR-0116](./0116-the-spine-has-two-writers.md)). The stored plan means the active plan, or every plan of the session when none is active;
   - a decision record that this turn edited (a Markdown file under `docs/adr/` or `docs/decisions/`) whose `## Scope of Done` has checkboxes and not one is ticked. Some ticked and some not is an honest state and no gap;
   - a condition of the advisor from this turn ([ADR-0100](./0100-advisor-caveats-are-conditions-not-backlog.md));
   - a backlog item about a consequence of the session's own change ([ADR-0121](./0121-own-change-consequences-are-not-parked.md));
   - a tab whose brief had a checklist while the plan made from it is gone ([ADR-0124](./0124-shell-reads-worktree-graphs-and-a-seeded-plan-spine.md)).
3. **What happens.** A wakeup starts a new turn after 60 seconds. Its message lists the gaps and says: mark only what is really done; tick only what really happened; leave the rest open, say so, and do not claim that the scope is met; tick nothing just to pass this check.
4. **The first close does not count.** The session is not recorded as "scope met", so the session list and the supervisor do not take it for finished. The same holds when the check itself fails: a claim that could not be checked is not a finished scope.
5. **A list without tags is named.** When the turn's last task list had no `[N]` tag at all while the plan had open steps, the message also asks for the full list with tags. By itself this is not a gap.
6. **It ends.** The next turn is checked in the same way. Without a gap the close counts. If the gap stays, the limits of [ADR-0031](./0031-self-scheduled-wakeups.md) end the chain, and the close stays unrecorded.
7. **At most 20 open items are listed**, each with at most 120 characters. Every check with a gap is written to the log as `workflow.reconcile`.

Two other checks run earlier, while the turn is still open, and can refuse the close itself: the one for seeded plans (ADR-0124) and the one for named skills ([ADR-0138](./0138-skills-a-brief-names-are-recorded-and-checked-at-the-close.md)). [ADR-0067](./0067-gate-on-scope-not-turn-boundaries.md) has the check for a turn that stops in the middle of a plan.

## Consequences

- "Scope met" in the session list means that the plan and the records agree with it.
- A gap costs one more turn, a minute later.
- MARVIN decides whether an item is done. The check finds a contradiction, not a wrong tick.
- The check looks for checkboxes. A decision record without a `## Scope of Done` is not checked.

## Where it is enforced

- `rust/hooks/src/guard.rs`: `open_todos`, `open_plan_steps`, `scope_of_done_entirely_unticked`, `merge_open_items`, `has_workflow_gap`, `build_reconcile_prompt`. Tests: `rust/hooks/tests/close.rs`.
- `rust/runner/src/design.rs`: `closed`. `rust/runner/src/run.rs`: `scope_met` of the result.
- `rust/app/src/turn/after.rs`: `reconcile`, `RECONCILE_SECONDS`.
- `rust/sessions/src/ending.rs`: `has_scope_met`, `states_scope_not_met`.
- `rust/context/src/texts.rs`: "Before handing off, reconcile", the prompt text.

## Alternatives not taken

- **Let the engine tick the open items:** it does not know whether they are done.
- **Only show a warning:** the plan would stay wrong until somebody corrects it by hand.

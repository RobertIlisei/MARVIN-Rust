# How MARVIN works: eight steps

MARVIN is one assistant that moves through eight steps in one conversation. They
are not roles played by different agents. See
[Single assistant](./single-assistant.md).

The steps are written in
[`personality.rs`](../../rust/context/src/personality.rs), which is
authoritative. This page explains what to expect.

## The problem they address

In a long project built with an AI, a change in week eight can break an
assumption made in week two. Neither side holds the whole project in its head.
The steps make MARVIN check for that at the right moments.

## The steps

| Step | What MARVIN does | What you do |
|---|---|---|
| 1. Understand | Settles facts from code, graph, ADRs, plan and commands. Asks only what you must decide. | Answer, or say "you decide". |
| 2. Discover | Queries the knowledge graph first. Searches ADRs and project memory. | Watch for couplings you did not know about. |
| 3. Impact | Lists callers and other consumers of what will change, including config, CI, migrations and docs. | Check the list before anything is built. |
| 4. Decide | Writes an ADR when the decision is material, has the advisor read it, and waits for approval. | Redirect now; it is cheapest here. |
| 5. Plan | A Definition of Done of three to five checkable bullets, then at most six milestones. The first milestone is a thin end-to-end slice. | Trim or split the scope. |
| 6. Implement | Milestone by milestone: change, type-check, test, add a test for the changed behaviour. | Review diffs (under `gated`). |
| 7. Verify | Checks each Definition of Done bullet. Lists improvements it noticed as out of scope. | Decide on anything unmet. |
| 8. Ship | Reviews the diff before committing, records durable facts. A tab with its own worktree never pushes; a tab in the shared checkout is told to push only when you ask. | Read the commit and decide on push. |

Trivial work, such as a typo, skips the ceremony.

## Continue or stop

An approved plan authorises every step in it. MARVIN continues while steps
remain and the last one passed its checks. It stops when the plan is done, the
next action would leave the plan, a Definition of Done bullet needs your
judgement, fixing failures hits its limit of three attempts, or only you can
decide. A finished piece of work ends with a short **Scope met** summary.

## What is enforced, not only asked

Gates check some of this in code: a graph query before the first file search, an
advisor consult before edits to sensitive paths, a review before committing
them, and a seeded plan that has to be kept current. See
[ADR-0104](../decisions/0104-ship-review-gate.md),
[ADR-0124](../decisions/0124-shell-reads-worktree-graphs-and-a-seeded-plan-spine.md)
and the [Practice guide](../guides/practice.md).

## Where knowledge persists

1. The [knowledge graph](./graphify-integration.md): who calls, imports and uses what.
2. [ADRs](./memory-and-adrs.md): decisions the code cannot show.
3. [Project memory](./memory-and-adrs.md): invariants and gotchas.

## Related

- [Workflows: modes and decisions](../guides/workflows.md)
- [ADR-0001](../decisions/0001-single-assistant.md), [ADR-0067](../decisions/0067-gate-on-scope-not-turn-boundaries.md)

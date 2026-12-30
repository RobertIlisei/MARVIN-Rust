# ADR-0151 — A mandate lets the supervisor act for the user, by category, and only the user can give one

- **Status:** Accepted — 2026-12-28, by the owner, after reading the plan. In build.
- **Date:** 2026-12-28
- **Amends (when accepted):** [ADR-0127](./0127-a-supervisor-session-oversees-the-tabs.md) §4, §5 and §6, [ADR-0128](./0128-the-user-talks-to-the-supervisor.md) §3–§4, [ADR-0133](./0133-an-approved-queue-the-user-approves-a-list-once.md) decisions 1 and 2, and Golden Rule 1 in `AGENTS.md`. [ADR-0134](./0134-a-standing-merge-authorisation-behind-the-gate.md) and [ADR-0139](./0139-supervisor-pull-from-ready-backlog.md) stand.
- **Related:** [ADR-0059](./0059-session-auditor-runtime-dispatched-read-only.md), [ADR-0104](./0104-ship-review-gate.md), [ADR-0150](./0150-an-opt-in-sandbox-for-the-shell-commands.md). Plan: [supervisor-mandate](../plans/supervisor-mandate.md).

## Context

The owner supervises tabs through an external Claude Code session that answers questions, approves plans and finished work, writes and starts tasks and merges, in their name. MARVIN sees those answers as the user's own: nothing marks them, limits them or lists them.

The built-in supervisor cannot replace that session. Under ADR-0127 every act that looks like consent waits for the user's click, so work stops when the user is away. The owner decided that it must be able to approve for them.

What was right in ADR-0127 stays right: a model's message is not the user's consent. A standing, limited permission the user gave beforehand is something else. ADR-0133 and ADR-0134 already work that way for a list and for a merge target.

## Decision

**The user can give the supervisor a mandate: a category of acts it may approve by itself, in one project, under stated conditions, until a date. An act under a mandate is the supervisor's, done with the user's permission. It is recorded as that and never as the user's own.**

1. **Categories.** Tab questions; plans; ordinary permission cards; accepting finished work; closing merged tabs; opening tabs and queue entries; additive database changes; model and effort. Each is switched on separately. All are off at first.
2. **Never under a mandate.** Production and deploys; pushing the main line; release tags; deleting or rewriting stored data; discarding work; money and contracts; credentials; switching off a check; and the supervisor's own rights, budget, commands or targets. A command the classifier cannot read counts as one of these. Except for switching off a check and the supervisor's own rights, the user can allow one named act once, for one tab, until a time.
3. **Only a click gives one.** A mandate, a one-time grant and every change that widens one are made in the app, on a card that shows exactly what is allowed. Text is still never consent, whoever wrote it. The supervisor may propose a mandate and may give one back.
4. **Where it lives.** In MARVIN's data folder for that project, never in the repository. At start, a value wider than the last approved one is refused.
5. **Both locks read it.** The policy check before the act and the check where the confirm is resolved each classify the raw act again and need the same valid mandate. If they disagree, the act becomes a card.
6. **Evidence.** An act needs at least one ground the tab did not write itself. Notes, command output and the supervisor's own messages are never grounds.
7. **The record.** The intent is written before the act, with mandate id, category, reason, grounds and the raw act. The transcript shows `answeredBy: supervisor`. The app lists these acts as "Decided for you", and offers undo only where it is real.
8. **Turns it touched** still raise every card. The mandate answers the ones it covers; the rest go to the user. So do the turns that grow out of a touched turn, until the user starts one (ADR-0127 §5). A one-time permission is not used by a turn that another program started or spoke into, nor by one that grows out of such a turn.
9. **Stop beats everything.** The emergency stop ends all of it at once and survives a restart. An expired or withdrawn mandate stops counting at once, also for acts already under way that have not been carried out.
10. **Shadow first.** A new category records what it would have done. The app shows how often that matched the user, and the user switches it on.

## Consequences

- Work goes on while the user is away, inside limits they can see.
- The external session's approvals, invisible to MARVIN today, become visible, limited and reviewable.
- A wrong approval is now possible without a click. Conditions, evidence, the reviewer and the stop lower that risk; they do not remove it.
- Code that a tab runs works with the user's rights on the Mac. The gaps in step 1 of the plan have to be closed before the first category is switched on.
- About 40 tests pin today's limits. Each one that changes is changed on purpose, next to a test that the act without a mandate still becomes a card.

## Alternatives considered

- **Keep the external session.** It works, but it acts as the user with no limits and no record, and it is tied to one project.
- **One switch, "act as me".** Simple, but it makes deleting data and answering a question the same decision.
- **Free shell access for the supervisor.** It would match the external session exactly. It would also remove the only boundary that does not depend on the model's behaviour. Named commands and an investigation tab cover the uses found.
- **Let the repository set the limits.** A downloaded project could then give itself permission.

## Scope of Done

- [ ] For each category: allowed with a mandate, a card without one, a card after expiry, a card after withdrawal.
- [ ] Every item in decision 2 becomes a card with all categories on, including when hidden in a command the classifier cannot read.
- [ ] No text, tab, repository file, note, command output or supervisor turn creates or widens a mandate.
- [ ] A hand-edited, wider mandate file is refused at start.
- [ ] Every act has its intent line first and `answeredBy: supervisor`; the reviewer accepts mandated acts and reports acts outside one.
- [ ] The stop ends every activity within five seconds and holds after a restart.

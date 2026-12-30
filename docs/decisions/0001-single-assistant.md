# ADR-0001 — MARVIN is one assistant, not a team of agents

**Status:** Accepted · **Date:** 2026-04-17

## Context

Coding tools follow one of two shapes: one assistant in a loop with the user, or a set of role agents (product, lead, engineer, tester) that pass work to each other through tickets or a board. Code work is sequential. Each step depends on decisions made before it, and every handoff loses part of them. The next agent fills the gap with a guess, and later agents build on it.

A short helper that reads, or gives an opinion, and returns to the one assistant does not have this problem. Neither do several sessions that a user runs side by side.

## Decision

1. **One assistant.** A tab is one `claude` session with one continuous context, in one loop with the user. The stages of the work (understand, discover, impact, decide, plan, implement, verify, ship) are steps of that one conversation, not agents that hand over.
2. **Not allowed:** role catalogues, handoff pipelines, a flat group of peer agents, a board as the source of truth, a task list that agents pull from by themselves, and parallel implementation on shared state. No exception below changes this.
3. **The exceptions are this closed list.** A subagent is started by the main session for one bounded task, and its report returns to the main session, which owns the answer.
   - **Advisor:** a read-only second opinion on a hard decision ([ADR-0007](./0007-advisor-as-subagent-pattern.md), [ADR-0033](./0033-advisor-registered-agent-per-role-effort.md)).
   - **Scout:** read-only research ([ADR-0014](./0014-scout-subagents-read-only.md)).
   - **Claude Code's own agents** `Explore`, `Plan` and `general-purpose`, read-only like every subagent ([ADR-0080](./0080-background-subagents-and-builtin-readonly-agents.md)).
   - **Dynamic workflows:** read-only fan-out for an audit, a survey or discovery, and only when the user chose it ([ADR-0030](./0030-dynamic-workflows-read-only-fan-out.md)).
   - **Plugin agents:** from plugins the user enabled for the project, read-only, and their dispatch asks ([ADR-0054](./0054-plugin-agents-read-only-hooks-stay-stripped.md)).
   - **Graph extractor:** may write files under `graphify-out/` and nowhere else ([ADR-0058](./0058-parallel-graph-extraction-scoped-write-subagent.md)).
   - **Implementer:** may write only inside the one git worktree MARVIN made for it. The result is a branch, and the user decides whether it is merged ([ADR-0081](./0081-implementer-subagents-on-isolated-worktrees.md)).
4. **No subagent changes the main working tree.** The permission gate enforces this on every call that carries an agent id ([ADR-0030](./0030-dynamic-workflows-read-only-fan-out.md)). It does not depend on what the prompt says.
5. **A new subagent type needs a decision record.** The list above is not a precedent for more.
6. **Several tabs are allowed.** A user who runs several sessions, each with its own worktree or in a shared checkout under its rules, runs several single assistants ([ADR-0107](./0107-one-worktree-per-tab-and-a-multi-session-watch.md), [ADR-0102](./0102-multiple-sessions-one-worktree.md)). A tab never opens, starts, briefs or messages another tab on its own.
7. **The supervisor is not a subagent.** A user may run one supervisor for a project's tabs. The engine wakes it; no tab can start or brief it. It has no write tools and cannot start agents. It never assigns a task to several tabs or splits one between them. It acts only through policy-checked commands, within limits the user set ([ADR-0127](./0127-a-supervisor-session-oversees-the-tabs.md), [ADR-0128](./0128-the-user-talks-to-the-supervisor.md)).
   - A supervisor's message is never the user's consent.
   - The user can give it a mandate: named categories of acts it may approve in one project, under conditions, until a date. Such an approval reaches a tab only as the answer to a card or a change of its mode, is marked as the supervisor's, and covers that act alone. What no mandate can cover is listed in [ADR-0151](./0151-a-mandate-lets-the-supervisor-act-for-the-user.md).
8. **The session auditor reports to the user only.** The engine starts it. It is read-only, cannot start agents, and enforces nothing ([ADR-0059](./0059-session-auditor-runtime-dispatched-read-only.md)).

## Consequences

- Decisions made early in a task stay in the context until it ends, and there is one narrative to follow when something goes wrong.
- The user can correct the work while it happens.
- Two parts of one feature are built one after the other, unless they are independent enough for an implementer in its own worktree.
- A task that does not fit in one context has to be split by the user or by the plan.
- If the main session stops, there is no second agent that takes over.

## Where it is enforced

- `rust/policy/src/gate.rs`: `classify_tool_call`, the subagent rule. `rust/policy/src/policy.rs`: `SANCTIONED_SUBAGENT_TYPES`, the types that start without asking; `marvin_tool_refusal`.
- `rust/runner/src/agents.json`: the subagents MARVIN registers.
- `rust/context/src/texts.rs`: `CORE_BEHAVIOR`, the "Subagents" section of the prompt. `rust/context/tests/personality.rs` checks its key sentences.
- `rust/supervisor/src/gate.rs`: `DISALLOWED_TOOLS`, the supervisor's tools. `rust/practice/loop/src/audit.rs`: `disallowed_tools`, the auditor's.
- Rule 2 is held by the prompt and by the absence of such features. No check looks for a board or a role catalogue.

## Alternatives not taken

- **A hierarchy of role agents:** the roles are the same model with a different prompt, so the handoffs cost quality and bring no expertise.
- **Peer agents that vote or merge:** errors multiply, and the merge step adds its own.
- **One model that hands a summary to itself between phases:** the summary is a handoff too.
- **No workflow at all:** changes would be made without an impact check, a plan or a recorded decision.

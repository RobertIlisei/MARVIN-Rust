# Single assistant, not an agent team

This is MARVIN's most load-bearing design choice. It explains why MARVIN refuses to do a number of things.

## The claim

**One Claude session, in a user ↔ MARVIN loop.**

Not:
- CEO-agent dispatching PO-agent dispatching engineer-agents
- Role catalogs with kanban-as-source-of-truth
- "Agent teams" that hand tasks off to each other

MARVIN's "roles" are **phases** one assistant moves through in one conversation, not peers that hand off. See [How MARVIN works](./eight-phase-workflow.md).

## Why

Code work is mostly sequential: each step depends on decisions made before it. A
hand-off between agents loses part of that context. The agent after the hand-off
fills the gap with a guess that looks right, and the next agent builds on it. In
a chain of agents with no human between them, errors add up instead of being
caught. The sources behind this are in
[ADR-0001](../decisions/0001-single-assistant.md).

## The subagent exception

MARVIN does spawn subagents, for bounded side tasks of the one main session:

| Subagent | What it does | ADR |
|---|---|---|
| `advisor` | Second opinion on a hard decision | [0007](../decisions/0007-advisor-as-subagent-pattern.md) |
| `scout` | Breadth-first read-only research | [0014](../decisions/0014-scout-subagents-read-only.md) |
| Dynamic workflows | Opt-in read-only fan-out at `xhigh` effort | [0030](../decisions/0030-dynamic-workflows-read-only-fan-out.md) |
| Plugin agents | Analyse and report; starting one asks in `gated` | [0054](../decisions/0054-plugin-agents-read-only-hooks-stay-stripped.md) |
| `implementer` | One bounded task in its own git worktree; you merge | [0081](../decisions/0081-implementer-subagents-on-isolated-worktrees.md) |

The rule that holds is enforced at the permission gate: **a subagent cannot
change the main working tree.** Only the implementer may write code, and only
inside the worktree MARVIN created for it. Graph output under `graphify-out/` is
the other thing a subagent may write.

What MARVIN will not do: let a subagent make an architectural decision that the
main thread then builds on unreviewed, run parallel writers on shared state, or
add a task-board layer that dispatches agents.

Several tabs, each steered by you, are several single-assistant loops. That is
not an agent team. See [Chat tabs](../guides/tabs-and-sessions.md).

## The supervisor — oversight, not a team

A project can have a **supervisor**: a session you start that watches your other tabs and answers what is already decided ([ADR-0127](../decisions/0127-a-supervisor-session-oversees-the-tabs.md)). It is not a lead that splits work across agents, and it is not a second writer. What keeps the rule above intact is enforced in code, not in its prompt:

- **It writes no project file.** Its tools are the policy-checked `marvin-supervise` verbs, the read-only graph, and reading and searching files of the project, without secret files. It answers grounded questions, nudges a tab inside its approved plan, narrows a posture and answers ordinary permission cards, and only in the categories you switched from shadow to autonomous.
- **It never stands in for your consent.** Merging, pushing, requests, CI, discarding work, boundary paths, widening a posture, approving a plan, changing scope and opening a tab become items in an inbox. Each shows the raw act, and your click performs it as you. Two things you grant beforehand are the exceptions: a standing merge authorisation, and a [mandate](../guides/supervisor.md#who-decides-what) with a scope, a limit and an end date.
- **Some things no grant covers:** production, deploys, the main line, release tags, deleting data, throwing work away, money, credentials, and its own rights.
- **One request is one tab**, in a fresh worktree and at no more than the posture you confirmed. It never splits a task among tabs.
- **It is reviewed.** Every proposal, act and escalation is in an append-only ledger, and the session auditor can review it for you.

So the topology is still one human steering one or more single-assistant loops. The supervisor sits beside them and holds less authority than you do. See the [supervisor guide](../guides/supervisor.md).

## What this looks like in practice

**Good (single-assistant):**

> "Let's add OAuth to the login page."
>
> MARVIN: *queries the graph, reads the auth module and its callers, reads the existing ADRs, proposes a plan with trade-offs, asks for go-ahead, applies the diff, runs typecheck, offers to commit.*

All of that happened in one conversation, one Claude session, one continuous context.

**Bad (multi-agent) — what MARVIN refuses to do:**

> "Let's add OAuth to the login page."
>
> PO-agent: *writes ticket*
> Tech-lead-agent: *reads ticket, writes spec*
> Engineer-agent-1: *reads spec, writes backend*
> Engineer-agent-2: *reads spec independently, writes frontend*
> QA-agent: *reads diff, writes tests*
> Release-agent: *writes changelog*

Every arrow is a context-loss boundary. By the time the QA-agent is writing tests, it has no memory of why the tech-lead chose the OAuth flow it did. The hand-off is paid for six times.

## User implication

You are the **continuous overwatch**, not a second-tier approver sitting downstream of other agents. If MARVIN is about to take a wrong turn, you'll see it in real time — because there's only one actor making decisions, and its reasoning is narrated as it goes.

This means:

- You *should* skim MARVIN's plan before approving work. It's not a rubber stamp; if you disagree with a trade-off, this is the cheap moment to redirect.
- You *don't* need to review every file read or grep — those are part of MARVIN's reasoning, not artifacts you own.
- When MARVIN delegates to a subagent (reports "dispatching 4 readers in parallel"), the subagents work in your context only long enough to return a compact summary. They don't make decisions for you.

## When this is wrong

The argument is about **sequential code work**. For problems that split cleanly into independent parts (running 100 evals, summarising 500 pull requests), many agents in parallel are the better tool.

MARVIN is not the right tool for those workloads. It's built for the pair-programming loop, which is almost never cleanly decomposable.

## Related

- [ADR-0001 — single assistant, not an agent team](../decisions/0001-single-assistant.md) — the formal decision record.
- [How MARVIN works](./eight-phase-workflow.md) — how "roles" become steps of one loop.
- [`personality.rs`](../../rust/context/src/personality.rs) — what MARVIN's system prompt says on this.

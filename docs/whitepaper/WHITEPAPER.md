# MARVIN: one assistant, rules in code

*A design for pair-programming with AI on projects that last. MARVIN is a macOS
app; this paper explains the ideas behind it. For how to use it, start with the
[README](../../README.md); for the parts, see the
[technical reference](./TECHNICAL-REFERENCE.md).*

## Summary

AI coding assistants do well on small tasks and get weaker as a project grows.
MARVIN takes four positions on why, and builds on them:

1. **One assistant per conversation**, not a team of agents.
2. **A graph of the code before the files.**
3. **Rules that matter are checks in code**, not sentences in a prompt.
4. **Everything runs and stays on the user's Mac**, except the call to the model.

MARVIN is in development. This paper describes a design. It claims no measured
advantage over other tools.

## 1. The problem

**Context does not last.** What an assistant understood in one session is gone in
the next: which decision was made and why, what was tried and failed. The next
session explores again, or contradicts what was agreed.

**More agents do not fix it.** Code work is mostly sequential. A planner hands to
a builder, the builder to a tester, and each hand-off drops part of the context.
The next agent fills the gap with a guess that looks right, and errors build on
each other. Parallel agents in one folder also overwrite each other's files.

**Rules in a prompt are requests.** "Please ask before you delete" competes with
thousands of other words for the model's attention. A rule that cannot be
enforced is a hope.

**Trust.** An assistant with a shell can do what its user can do. It is fair to
ask what it can touch, what it sends, and where the keys are.

## 2. Four positions

### One assistant with steps, not a team

The roles other tools give to different agents are steps of one conversation in
MARVIN, with the user present throughout: understand, discover, judge the impact,
decide, plan, implement, verify, ship.

```mermaid
flowchart TD
  A["Understand"] --> B["Discover: graph and decisions first"]
  B --> C["Impact: who uses what will change"]
  C --> D["Decide: a decision record when it is material"]
  D --> E["Plan: definition of done, then milestones"]
  E -->|"user approves"| F["Implement, one milestone at a time"]
  F --> V{"Checks pass?"}
  V -->|"no, at most three attempts"| F
  V -->|"yes"| G["Verify against the definition of done"]
  G -->|"something is missing"| S["Ask the user"]
  S --> F
  G -->|"all met"| H["Ship: hand over and stop"]
```

Subagents exist for bounded side tasks: a second opinion, read-only research, a
read-only audit. They cannot change the main working tree. One kind may write code,
an implementer, and only in a git worktree made for it, which the user merges.

A user can run several tabs at once. Each is its own loop with its own worktree,
branch and settings. That is one person steering several assistants, not
assistants steering each other. Three rules keep it workable:

- **A tab gets its own tree or is refused.** It never quietly shares the main checkout.
- **A worktree separates files, not the machine.** Ports, databases and caches are shared. MARVIN gives each tab ten ports of its own and lets a project set variables per tab.
- **Merging is batched and local.** Finished branches are folded in together, and anything that spends CI minutes asks first.

The **supervisor** is the one place where a model steers another. The user starts
it, it writes no project file, and it begins by only proposing. What it may do
alone is switched on by category. Further categories need a mandate: a limited
permission, given with a click, that ends on a date. Some acts no mandate covers,
such as production, the main line, deleting data, money and its own rights. All
it does is in a ledger, and a separate audit reports to the user.

### The graph before the files

For a structural question (who calls this, what breaks if it changes) MARVIN
queries a graph of the project before it reads source. One graph holds the code,
one the documents and decisions. Both are built locally from syntax, without a
model, and refreshed as the work goes on.

The graph finds the place; the file confirms it. A graph holds relations, so it
finds couplings a text search does not show. It is built from syntax, so it does
not resolve types; for that MARVIN can ask a language server.

### Rules in code

MARVIN sorts its rules into three layers:

| Layer | Holds | Example |
|---|---|---|
| Prompt | One plain sentence per rule | "Query the graph before you read files" |
| Skill | A procedure, loaded when needed | How to write a decision record |
| Gate | What must hold whatever the model does | A read of source without a graph query is refused |

The prompt is kept short on purpose, and a test limits its size. When a rule in
the prompt proves both important and often missed, it moves down to a gate.

Every tool call passes the permission gate before it runs. The answer is allow,
ask or refuse. Three settings choose how much is asked. A fixed list is refused in
all of them, such as a forced push or deleting the home folder.

These rules are the user's choice: MARVIN's, their own, or none. The permission gate
is not among them and is always on. The **practice loop** reads a project's past
sessions, finds mistakes that repeat, and proposes a rule. Nothing changes until
the user accepts it, and MARVIN then checks whether the mistake stopped.

Scope is a rule too. Before real work MARVIN states three to five checkable
statements, and verifies against exactly those. Other improvements it notices are
listed, not made.

### Local first

There is no MARVIN server. The app and its engine run on the Mac and talk over
localhost.

```mermaid
flowchart LR
  subgraph mac["Your Mac"]
    app["MARVIN app"] <--> engine["Engine"]
    engine --> gate["Permission gate"]
    gate --> project["Project folder:<br/>code, graphs, memory, decisions, backlog"]
    engine --> claude["claude program"]
  end
  claude <-->|"messages, and the code MARVIN reads"| provider(["Model provider"])
```

What the assistant reads goes to the model provider the user chose. That is part
of using a model, and MARVIN says so. There is no analytics and no crash
reporting. An API key set in the app is kept in a file only the user can read.

What MARVIN learns about a project is stored in that project's own folder, as
plain text. It is not carried into another project.

## 3. A session

**Modes.** *Ask* reads and answers. *Plan* reads and presents a numbered plan.
*Agent* does the work. Ask and Plan cannot write; the gate refuses it.

**A plan lasts.** An approved plan is stored in a file, and its steps are ticked as
they are done. It survives a restart and a shortened conversation, and is given to
the model again with each turn. A plan starts with a thin slice through every
layer it touches, because problems between layers then show first.

**Four kinds of memory.** Each has its own place, and the tools refuse the wrong
kind:

```mermaid
flowchart LR
  X["Something worth keeping"] --> Q{"What is it?"}
  Q -->|"a fact or a trap"| M["Memory"]
  Q -->|"work for later"| B["Backlog"]
  Q -->|"a decision and its reason"| A["Decision record"]
  Q -->|"what was done"| G["Git"]
  M --> N["Next session"]
  B --> N
  A --> N
```

A log of everything would soon be too long to read and would mostly repeat what
git knows.

**Undo.** A conversation can be taken back to a message, with or without the files
the assistant changed since.

**Later work.** A turn that ends cannot promise to look again. Background jobs and
timed wake-ups start a real new turn, and shell tricks that hide a process are
refused.

## 4. What can go wrong

- **The gate reads what a call says.** Code that the assistant runs does what it does, as the user. The optional command sandbox limits that; it is off by default.
- **Pattern rules can be evaded or misfire.** They are a safety net, not a wall.
- **The default asks little.** New tabs run edits and commands without a card and log them. Choose "asks first" for sensitive work.
- **Secrets that are read are sent.** Keep them out of the project folder.
- **A model can be wrong with confidence.** Definitions of done, reviews and second opinions make that easier to see. They do not remove it.

The details are in the [tool policy](../security/tool-policy.md), the
[data flow](../security/data-flow.md) and the
[supervisor guide](../guides/supervisor.md#the-token-and-what-it-does-not-protect-against).

## 5. What MARVIN is not

- Not a team of agents, and not a framework to build one.
- Not a hosted service, and not for several users.
- Not for Windows or Linux.
- Not a replacement for Claude Code. MARVIN runs it.

## Further reading

- [Vision](../business/vision.md) and [roadmap](../roadmap.md)
- [Single assistant](../concepts/single-assistant.md), [how MARVIN works](../concepts/eight-phase-workflow.md), [the confirm gate](../concepts/confirm-gate.md)
- [Decision records](../decisions/README.md)

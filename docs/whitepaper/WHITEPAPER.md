# A team with limits

*How MARVIN lets AI work on a real project while you keep control. This paper
explains the ideas. For how to use the app, start with the
[README](../../README.md); for the parts, see the
[technical reference](./TECHNICAL-REFERENCE.md). It is also a
[PDF](./MARVIN-white-paper.pdf).*

## Summary

An AI that can edit files and run commands can do hours of useful work. It can
also lose the thread, repeat a mistake it made yesterday, or push something you
never agreed to. MARVIN is a native Mac app, built on Claude, that answers both
sides with five ideas:

1. **Everyone has one job.** In each copy of the project one role writes. The others advise, research or watch.
2. **Parallel work is kept apart.** Each tab has its own git branch and its own copy of the files.
3. **Limits are code.** Every action passes a gate before it runs, whatever the model thinks.
4. **The rules are yours.** You write them in plain words and decide if they stop, remind or advise.
5. **The project remembers.** Plans, decisions, facts and open work are files that outlast a session.

This paper describes a design. It claims no measured advantage over other tools.

## 1. The problem

**A chat forgets.** What an assistant understood in one session is gone in the
next: what was decided, why, and what already failed. The next session explores
again, or contradicts what was agreed.

**More agents can make it worse.** Code work is mostly sequential. When a planner
hands to a builder and the builder to a tester, each hand-off drops part of the
picture. The next agent fills the gap with a guess that looks right. Agents that
write in the same folder also overwrite each other.

**A prompt is a request.** "Ask before you delete" competes with thousands of
other words for the model's attention. Most of the time it works. That is not
enough for a forced push.

**You become the bottleneck.** Confirm every step and you watch a machine work.
Confirm nothing and you find out later. Neither scales to five tasks at once.

## 2. Everyone has one job

```mermaid
flowchart TD
  you(["You"]) --> sup["Supervisor<br/>watches the tabs"]
  you --> ex
  sup -.-> ex["Executor<br/>plans, writes, tests, commits"]
  ex --> adv["Advisor<br/>read only"]
  ex --> sc["Scouts<br/>read only"]
  ex --> im["Implementer<br/>own copy of the project"]
```

| Role | Job | May change |
|---|---|---|
| **Executor** | Talks with you, plans, writes, tests and commits | The tab's own copy |
| **Advisor** | Argues against hard decisions; the work waits for it | Nothing |
| **Scouts** | Research several questions at once | Nothing |
| **Implementer** | Builds one bounded side task | Only a copy made for it |
| **Supervisor** | Watches the tabs and keeps them moving | No project file |
| **You** | Decide what matters | Everything |

This is a team in the sense that the work is divided. It is not a chain of agents
that pass a task along. In each tab one executor holds the whole conversation,
from the first question to the commit, and the others report back to it. The
limit is enforced: when a helper tries to change the project, the call is refused.

**The right model for each job.** You choose the model for the executor, the
advisor, the scouts and the supervisor, and how hard the main ones think. A fast
model can write while the strongest one reviews the hard decisions. A small one
can do the research.

**When the advisor is asked.** Before a decision record, a change with a wide
reach, or one that breaks compatibility. For files of sign-in, credentials,
migrations or CI this is not left to judgement: with MARVIN's rules the edit is
refused until the advisor has been asked.

## 3. Many tasks at once

Each tab is a full session with its own branch, its own copy of the files, and
its own model and permissions. One list shows who works, who waits and who needs
you.

- **A tab gets its own copy or is refused.** It never quietly falls back to your main folder.
- **You see a conflict before you merge.** A trial merge says what would clash.
- **Long work does not hold a tab open.** A build or a timer runs in the background and starts a new turn when it ends.
- **Nothing with work in it disappears.** Closing a tab asks what should happen to its branch.

A copy separates files, not the machine. Databases, containers and caches are
still shared. MARVIN gives each tab ports of its own, and a project can set
variables per tab.

![MARVIN with an invented project: files, editor and a chat tab](../assets/main-window-light.png)

### The supervisor

With several tabs open, somebody has to answer the small questions. The
supervisor is a session you start for that. You talk to it, and it talks to the
tabs. It answers what your brief already answers, nudges a tab that stopped in
the middle of its plan, and brings you the rest as a card with the exact action
on it.

Its authority grows only by your click:

| Step | What it does |
|---|---|
| **Off** | How MARVIN ships |
| **Shadow** | It only proposes. You see how often you would have agreed. |
| **On, per kind of decision** | It answers questions, sends nudges, narrows permissions or settles ordinary permission cards |
| **Mandate** | It may approve plans, accept finished work or open tabs, within limits and until a date |

You can also approve a list of tasks once. MARVIN opens them in order, and a
finished branch is merged only after your own test command passes.

Some things no mandate covers: production, the main line and release tags,
deleting data, throwing work away, money, credentials, switching a check off, and
its own rights. What you type is never taken as consent for such an act. Only a
click on the act itself is. Everything it does is in a log with the reason, a
daily limit caps its cost, and one shortcut stops everything.

Mandates are new and have not yet been used on a real project.

## 4. Limits are code

A tool call does not run because the model wants it. It is a question to
MARVIN, and a gate written in code answers it.

| The model wants to | "Asks first" | "Auto-approve" (default) |
|---|---|---|
| Read a source file | Runs | Runs |
| Edit a file in its own copy | Waits for your click | Runs and is logged |
| Run something that costs CI minutes | Waits for your click | Waits for your click |
| Push its branch | Refused; pushing is yours | Refused; pushing is yours |
| Force-push | Refused | Refused |
| Delete the home folder | Refused | Refused |

This is a tab with its own copy. A third setting, "full auto", asks less. The refused list is the same in all
three.

![The code graph: one type, and everything that is connected to it](../assets/code-graph-light.png)

Around the gate there are checks on how the work is done. Three moments matter:

- **Before the first search**, the project's map is asked. MARVIN keeps a graph of the code and one of the documents, built on your Mac without a model. It answers "who calls this" and "what would break". It can miss a call, so the files still confirm what it says.
- **Before a commit**, a review must have run if the change is large or touches sign-in, credentials, CI or migrations.
- **Before "done"**, the open steps and the agreed definition of done are checked. Improvements noticed on the way are listed, not slipped in.

![You review too: each change as a block you can accept, reject or comment on](../assets/review-changes-light.png)

## 5. The rules are yours

The checks above are MARVIN's way of working. You can use them, change them,
write your own, or use none. Only the gate stays on in every choice.

A rule says when it applies and what happens:

| Choice | What it is worth |
|---|---|
| **Stop** | The step is refused. Where MARVIN can see that the rule was met, it holds until then. Otherwise the third attempt goes through and is recorded. |
| **Remind** | MARVIN says it at the right moment. It can be ignored. |
| **Advise** | The assistant is told at the start. It can be ignored. |

For example: *never edit generated files; change the template instead*, when a
file in `src/generated` is edited, stop. Before you switch a rule on, you can try
it on the last 30 days of your own sessions and see where it would have acted.

### Practice: rules from experience

Some rules you only find by making the mistake. If you turn it on, the Practice
panel looks back at the project's sessions each night. The search is plain code
on your Mac; no model reads your sessions.

```mermaid
flowchart LR
  A["Same mistake in<br/>three sessions"] --> B["MARVIN proposes<br/>a rule"]
  B --> C["You decide"]
  C --> D["The next sessions<br/>are checked"]
  D -->|"it stayed away"| E["Confirmed"]
  D -->|"it came back"| F["Make it firmer"]
```

![The Rules list in the Practice panel: each rule, when it applies and what it does](../assets/practice-rules-light.png)

It also counts what goes right, so that two failures in two hundred attempts do
not look like two in three. Nothing changes without your click.

## 6. The project remembers

What is worth keeping goes to one of five places, and each has one kind of
content. Except for git's own data they are plain text files in your project.

| What it is | Where it goes |
|---|---|
| A fact or a trap | Memory |
| A decision and its reason | Decision record |
| The steps of the current work | Plan |
| Work for later | Backlog |
| What was done | Git |

A single log of everything would soon be too long to read. It would also mostly
repeat what git knows.

**The plan survives.** An approved plan is a file, and its steps are ticked as they
are done. A restart or a shortened conversation does not lose it.

**The backlog fills itself.** When the assistant finds a bug while working on
something else, it files it instead of fixing it on the side. You keep or dismiss
it. An item has a kind, a severity and a short description. You can start a plan
from it, and a commit that names it closes it. Nothing is ever pulled from the
backlog on its own.

**You can go back.** A tab can return to an earlier message: the conversation, the
files, or both.

## 7. One task from start to finish

*An invented example. It uses MARVIN's own rules, the default permissions and no
supervisor.*

An invoicing app needs a CSV export. You open a tab and write: "Add a CSV export
to the invoice list. Done when the file opens in a spreadsheet, amounts keep two
decimals, and a test covers it."

| Step | What happens | You |
|---|---|---|
| **Brief** | The tab gets its own branch and copy. The three "done when" points are recorded. | Write it |
| **Map** | The graph shows that the function that formats amounts is used in four more places. | |
| **Question** | "Should the date use the customer's time zone or yours?" The turn waits. | Answer |
| **Plan** | Four steps. The first is an export of one column, from the button to the file. | Approve |
| **Build** | Code and tests, step by step. The steps are ticked. | |
| **A find** | Credit notes are rounded differently. That is not this task, so it goes to the backlog. | |
| **A stop** | The export log needs a database migration. The edit is refused until the advisor has been asked. It points out a missing index, and the plan is corrected. | |
| **Commit** | A migration is a sensitive file, so a review and a security check run first. | |
| **Done** | Each of the three points is stated with its evidence. The rounding bug is listed for you to keep or dismiss. | Read, keep |
| **Merge** | The trial merge shows no conflict. | Merge |

You acted five times, and each time on something only you could decide. Meanwhile
two other tabs did the same with their own tasks.

With a supervisor switched on for questions, it would have answered the one about
the time zone only if your brief had said so. Otherwise it comes to you with a
recommendation.

## 8. Where it runs

There is no MARVIN server. The app and its engine run on your Mac.

```mermaid
flowchart LR
  subgraph mac["Your Mac"]
    app["MARVIN app"] <--> engine["Engine and gate"]
    engine --> project["Your project"]
    engine --> claude["Claude Code"]
  end
  claude <-->|"messages, and the code MARVIN reads"| provider(["Model provider"])
```

You install Claude Code yourself, and MARVIN runs it. What the assistant reads
goes to the model provider you chose; that is part of using a model. MARVIN sends
no analytics and no crash reports. What it learns about a project stays in that
project.

## 9. What can go wrong

- **The gate is not a sandbox.** It reads what a call says. A script that is allowed to run does what it does, as you. An optional command sandbox limits that; it is off by default.
- **Pattern rules can be evaded or misfire.** They are a safety net, not a wall.
- **The default asks little.** New tabs edit and run commands without a card. Choose "asks first" for sensitive work.
- **What is read is sent.** Keep secrets out of the project folder.
- **A model can be wrong with confidence.** Reviews, second opinions and a definition of done make that easier to see. They do not remove it.
- **More roles cost more.** A question to the advisor is a full conversation. It pays off when it is rare.

The details are in the [tool policy](../security/tool-policy.md), the
[data flow](../security/data-flow.md) and the
[supervisor guide](../guides/supervisor.md#the-token-and-what-it-does-not-protect-against).

## 10. What MARVIN is not

- Not a framework for building agents, and not a chain of them.
- Not a hosted service, and not for several users at once.
- Not for Windows or Linux. It needs Apple Silicon and macOS 14 or later.
- Not a replacement for Claude Code. MARVIN runs it.
- Not made or endorsed by Anthropic.

## Further reading

- [The code](https://github.com/RobertIlisei/MARVIN-Rust), under the MIT licence
- [Single assistant](../concepts/single-assistant.md), [how MARVIN works](../concepts/eight-phase-workflow.md), [the confirm gate](../concepts/confirm-gate.md)
- [Supervisor](../guides/supervisor.md), [Practice](../guides/practice.md), [Backlog](../guides/backlog.md)
- [Decision records](../decisions/README.md) and the [roadmap](../roadmap.md)

# M.A.R.V.I.N.

## One assistant, enforced discipline: a design for AI pair-programming that survives real projects

**Robert Ilisei** · 27 December 2026 · v1.4.0 · [github.com/RobertIlisei/MARVIN](https://github.com/RobertIlisei/MARVIN)

*M.A.R.V.I.N. — Moderately Advanced Robotic Virtual Intelligence Network. A
pair-programming AI IDE for macOS.*

---

## Abstract

AI coding assistants perform impressively in demos and degrade steadily on
real projects. The causes are structural, not model-quality: context that
evaporates between sessions, agent architectures that amplify errors instead
of containing them, and guardrails written as prompt suggestions the model is
free to skim past. MARVIN is a working counter-proposal, built and used
daily by its author on real production projects. It makes four bets that run
against the current grain: **one** assistant moving through enforced phases
instead of a team of agents; a **knowledge graph** consulted before any file
is read; behavioral rules hardened into **enumerated contracts** — the most
load-bearing of them enforced at the tool gate, below the prompt; and a
strictly **local-first** architecture with no backend, no telemetry by
default, and credentials stored nowhere but your own machine. This paper
describes the design, the reasoning, the enforcement mechanisms, and the
results — each labeled measured, estimated, or design property — including
first-message context cut from ~566K tokens (an amount that no longer fit
the model's window) to ~13.4K on the same mature project, a fresh tab's
entire first request halved from 142,596 to 72,284 tokens once the fixed
load was measured instead of assumed, and multi-day plans that survive
session boundaries. MARVIN is open source and installs
via Homebrew.

---

## 1. The problem: AI assistance decays with project age

Every developer who has used an AI assistant on a project past week two
recognizes the pattern. The tool that wrote the first scaffolding flawlessly
begins to contradict decisions it made a month ago. It re-explores the
codebase from scratch each session, burning tokens on rediscovery. Feature
ten quietly breaks an assumption feature three was built on — and neither
the human nor the AI can hold the whole project in their head to notice.

Three structural failures drive the decay:

**Context does not persist.** A session's understanding — the architecture
choices, the gotchas, the "we tried that and it broke" — dies with the
session. The next conversation starts from zero, so long-lived projects pay
a rediscovery tax that grows with the codebase, while the *reasons* behind
decisions are lost entirely.

**More agents amplify errors instead of catching them.** The 2026
multi-agent evaluation literature reports what production users had already
noticed: on sequential coding work, multi-agent pipelines degrade output
quality by up to 70%, and flat "bag of agents" topologies amplify a single
agent's error up to 17× as peers build on each other's mistakes.¹ Handoffs
lose context; parallel writers race; a review agent rubber-stamps what a
planner agent hallucinated. The industry's answer to "one AI makes
mistakes" has been "add more AIs," and the evidence says that answer is
wrong for code.

**Guardrails are advisory.** Most tools express safety and process rules in
the system prompt: *please ask before deleting, please check the docs
first.* Long prompts thin a model's attention; a rule stated on page three
of a system prompt fires unreliably, and "use your judgement" degrades to
"do whatever the sampling temperature suggests." When MARVIN's own
development audited its prompt-only rules, a test-driven-development
directive had fired **approximately zero times across thousands of
qualifying turns**.² A rule that cannot be enforced is a hope, not a rule.

There is also a quieter fourth problem: **trust**. An agent with shell
access on a developer's machine, talking to a cloud service, is a serious
security surface. Developers are right to ask what it can touch, what it
phones home, and where their credentials go.

---

## 2. Design position: four bets

MARVIN is a macOS IDE — file tree, editor, terminal, chat — wrapped around
the Claude Agent SDK. Its interest to an engineer evaluating the field is
not the pane layout; it is four architectural bets, each a deliberate
rejection of a current default.

### Bet 1 — One assistant with phases, not an agent team

MARVIN is a single Claude session in a continuous user↔assistant loop. The
roles other tools distribute across agent teams — product owner, tech lead,
implementer, QA — exist in MARVIN as **phases one assistant moves
through**, in one conversation, with the user as continuous overwatch:
intake → discovery → impact analysis → architecture → plan → implement →
verify → ship. No handoffs between peers means no context loss at the
seams and no 17× error amplification.³

```mermaid
flowchart TD
  A["1 · Intake"] --> B["2 · Discovery — graph first"]
  B --> C["3 · Impact analysis — blast radius"]
  C --> D["4 · Architecture — decision record (ADR) if triggered"]
  D --> E["5 · Plan — Definition of Done"]
  E -->|"user approves"| F["6 · Implement — milestone by milestone"]
  F --> V{"verification passes?"}
  V -->|"mechanical failure"| R["self-remediate — max 3 attempts,<br/>stop early on no progress"]
  R --> V
  V -->|"yes"| G["7 · Verify against the DoD — match, not improve"]
  G -->|"unmet bullet"| S["surface-and-offer — one gap, one gate"]
  S -->|"user decides"| F
  G -->|"all met"| H["8 · Ship — scope-met handoff, explicit stop"]
```

*Figure 1 — one assistant through eight phases. The only loops are
bounded: mechanical failures self-remediate at most three times (with an
early stop when consecutive attempts produce identical errors), and
scope-level gaps route through the user — never around them.*

The exceptions are narrow. The main ones are read-only: an **advisor** (a
second opinion that stress-tests plans and architecture decision records), a
**scout** (breadth-first read-only research), read-only **audit fan-outs**,
and the agents of plugins the user enabled for the project. The permission
gate hard-denies any mutating tool call carrying a subagent ID — including
shell commands its classifier judges mutating.⁴ Two subagents may write, each
only in its own bounded place: an **implementer**, inside a git worktree
MARVIN created for it, and a graph extractor, into the graph output
directory. Parallel *reading* scales fine. Parallel implementation on
*shared* state is the failure mode the literature documents, and MARVIN
forbids it at the gate, not in prose.

#### Several loops, not several agents

One assistant per conversation does not mean one conversation. A person can run
several MARVIN tabs at once, each on its own git worktree and branch, each
steered by them — that is this topology multiplied, not violated, because no
model dispatches another. The tabs are genuinely independent: since v0.1.110
each carries its own autonomy mode, models, effort, voice and permission
posture, so a tab planning a refactor at maximum effort sits beside one
answering questions read-only and cheaply.

Since ADR-0127 a person may also start a **supervisor** for a project: a
session that watches their tabs and answers what is already decided — a
question the plan answers, a nudge inside an approved plan, an ordinary
permission card. It is the one place a model steers another, and it is bounded
in code rather than in its prompt. It holds no write tools, and each category
it acts in starts in shadow until the user switches it on. Everything on the
human-only list becomes an item in an escalation inbox showing the raw act,
which the user's click performs as theirs: integration, discarding work,
boundary paths, a wider posture, scope, a new tab. Inside any turn it touched,
those acts ask the user even in full auto. It opens a tab only on the user's
request, in a fresh worktree; one request is one tab. Its append-only ledger
is reviewed by the session auditor, whose report goes to the user and never
to the supervisor.

**A third night showed where a gate was only a delay (v1.1.1).** The ship-review gate refused twice per turn and then let the commit through, so that a failing skill call could never stall a turn. One project's own ledger showed what the model made of that: 134 commits to security-boundary paths went through with no review, each after two refusals. A brake the model can wait out is a delay. On a boundary path the gate now refuses every time, and past the second refusal tells the model to stop and tell the user, who still holds the gate's strength (ADR-0135). The same night corrected the measuring: a fix older than the 45-day window had been compared against a rate of zero and always read as regressed, so each fix now keeps the rate it was accepted at and the pane shows both (ADR-0136); and a tab that says its scope is met while it still holds a claimed backlog item is stopped until it closes the item with evidence or releases it (ADR-0137).

**Two days of supervising from outside set the next limits.** About 45
branches were merged on a real project by scripts outside MARVIN, and what
those scripts had to do became five decisions (ADR-0130 to ADR-0134, v1.1).
A session now says what it is waiting on: `waiting` on its own job or wakeup,
`done` when it closed its scope, and an attention item when a turn ends on a
question in prose. A dated project notice rides every turn's reminder, so one
write replaces a message per tab. And two acts the user used to repeat become
acts the user approves once: a **queue** of briefs the runtime opens as slots
free, under a cap only the user can raise, and a **standing merge** that
folds finished tab branches into one named local branch behind a gate command
the user named. The merge and the gate run in a scratch worktree and the
target is only fast-forwarded; a conflict goes back to its tab, and nothing
is pushed. The supervisor's part in both is to propose and to hold, never to
force: the model gained no merge verb and no way to raise the cap.

Two things fall out of that which are worth stating plainly, because both were
learned by being wrong about them.

**A worktree isolates the filesystem, not the machine.** Each tab gets its own
checkout and branch. It does not get its own Docker daemon, databases, or
anything keyed on `$HOME`. Three tabs running integration tests at once shared a
single reused Postgres container, and two suites that drop tables in setup
corrupted each other. MARVIN ships no knowledge of any specific tool, so the
remedy is a lever: a project declares the environment that makes its per-session
runs independent, and MARVIN applies it to that tab's turns. Ports are the one
thing MARVIN can hand out itself, so each tab is offered ten of its own in
`MARVIN_PORT_BASE`. The filesystem has a bill too. A full checkout per tab
filled disks, so on APFS a new tree now shares disk blocks with the main
checkout and git verifies the result: 69 MB instead of 4 GB on a 3.7 GB test
repository
([ADR-0143](../decisions/0143-worktrees-share-blocks-and-get-a-port-block.md)).
Where cloning is not safe, the tab gets an ordinary checkout.

**Removing a branch is only safe if something else holds its commits.** On
2026-10-30 a tab's branch was deleted while its last two commits were reachable
from nothing else. The supervisor had closed the tab with *keep*; the app, still
showing it, asked a second time and sent *discard*; and a second tab, which had
fast-forwarded onto the first and been named after its commit, took the freed
name. Three small facts, each defensible alone. The fix is structural rather
than a rule to be careful: any delete of a branch first pins the commits no
other ref reaches under `refs/marvin/archive/` and refuses to delete if it
cannot, a tab is never named after a sibling's commits, and a tree the server
has already closed closes without asking.

**A cost number is only as good as what it counts.** Until 1.0 the cost panel
overstated spend about 3.8×: the SDK's `total_cost_usd` is a running total for a
resumed session and the tracker recorded it as one turn's cost (one real
session: $93 recorded against a true $32). Each turn now records its own
increase, and each figure is labelled by billing source — a plan's
API-equivalent is not a bill, an API key is, an OpenRouter figure is an
estimate. The plan name and usage windows come from the SDK's `accountInfo()`,
and a window that has expired is not drawn, so no plan rule lives in the code.

**Parallelism has a bill, and it is not the model's.** On a metered CI runner,
five tabs each opening their own merge request costs five full pipeline runs.
Because a tab's branch is cut from the checkout's current HEAD, folding all
five in locally costs none — the commits ride along in whatever run that branch
was already going to have. MARVIN therefore batches integration by default and
asks before anything opens a request or starts a pipeline, in every permission
mode. Asking turned out not to be enough: two tabs each opened their own merge
request after the confirm was allowed twice in a row, so since v0.1.113 a tab's
own branch is never pushed or requested at all — the refusal names *Merge all*
and *Prepare MR*, which fold the day's finished branches into one local commit
and one request
([ADR-0109](../decisions/0109-batch-integration-and-metered-ci.md), second
amendment).

**Isolation hides the shared state too.** Two tabs once fixed the same defect on
the same afternoon, byte-for-byte, one of them shipping a regression test the
other never saw. Nothing was broken: the backlog lives in the project root, each
worktree carries a copy frozen at the commit its branch was cut from, and the
second tab read the copy. The remedy is the one Anthropic's own documentation
gives for parallel workers — tasks are *claimed*, and "each teammate owns a
different set of files" — applied to MARVIN's shape: an item is claimed by the
tab working it, and the claim is visible in every listing and in the refusal a
duplicate gets; a read of the worktree's copy is turned back at the gate in
every permission mode; and when a tab resolves an item, the other tabs whose
branch touches its files are told — as information marked as coming from
another tab, never as an instruction from the user
([ADR-0113](../decisions/0113-the-backlog-is-the-shared-task-list.md)).

**Nothing survives a tab unless it holds a commit.** Measured on one project
after a week of this: seventeen session worktrees, sixteen for closed tabs,
twelve already merged, three empty, none ever swept. A closed tab now leaves a
branch only when there is something on it; a dry-run merge reports the first
conflict before any merge is attempted; and the tab that owns a branch is the
one asked to resolve it, because it knows what its changes were for
([ADR-0111](../decisions/0111-nothing-survives-a-tab-without-a-commit.md)).
"Merged" is itself derived, not recorded, and v0.1.115 widened what counts: a
branch integrated by squash or rebase shares no commits with its target, so
ancestry never saw it and 2.2 GB of such trees sat on one project marked
*ready*. A branch now also counts as merged when merging it would change
nothing — `git merge-tree` yields the target's own tree — and a checkout under
MARVIN's worktree directory on a branch MARVIN did not name is adopted rather
than left invisible to every sweep.

**Many loops still share one machine, and one sidecar.** With a dozen tabs open,
MARVIN itself became the bottleneck before the model did. A CPU profile put 4.9 s
of every 25 s inside one status route that ran synchronous `git` calls while
every other request waited. Much of that work now runs off the request thread,
and a test fails when a new blocking call appears. The sidecar also dies sometimes,
for example out of memory, and until now the window then sat open with no engine.
The app now restarts it with a growing delay and offers *Restart engine* when it
gives up
([ADR-0142](../decisions/0142-the-app-restarts-its-engine.md)). A restart that
happens quietly makes old screen state a lie, so a tab shows *working*, *waiting*
or *done* only on current evidence, and a turn that was cut off says so
([ADR-0146](../decisions/0146-status-after-a-restart-and-a-blocking-ratchet.md)).
The next turn is told which commands were still running. Their outcome is
unknown, so the model checks the result before it runs anything again: a push or
a deploy repeated blind can do harm.

### Bet 2 — The knowledge graph comes before the file read

For any structural question — *how does X work, who calls Y, what breaks
if I change Z* — MARVIN queries a per-project knowledge graph **before**
reading source files. Two graphs, actually: an AST-derived code graph
(functions, types, calls, imports) and a knowledge graph of the project's
documentation, architecture decisions, and memory. Both are rebuilt as you
work — per turn, debounced, while the project is open — at zero LLM cost.⁵
"Rebuilt automatically" is a claim that must be checked, and twice it was
false without anyone noticing: the installed app never shipped the
knowledge-graph builder, then ran it under a Python that could not import the
graph library — one project's knowledge graph went fifteen hours stale while
twenty decision records landed. MARVIN now finds the newest graph tool on the
machine, runs the builder under that tool's own interpreter at low priority,
spaces rebuilds at ten times the last run's duration, and says once, with the
error, when a build fails.

The economics are the point. A graph query answering "what depends on this
service" costs a fraction of the tokens of opening a dozen candidate files
— measured at 27.5× cheaper per structural question — and
catches couplings a keyword grep cannot see, because the graph encodes
*edges*, not text matches. The discipline is graph-to-locate, files-to-
verify: the graph points at two files out of hundreds; the assistant reads
exactly those and cites `file:line`. "Grep and pray" is the failure mode
this exists to eliminate.

The graph is built from syntax, so it does not resolve types, overloads or
re-exports. For that the model can ask a language server for a definition, the
references or a type: the graph finds where to look, the server answers exactly
([ADR-0147](../decisions/0147-code-navigation-for-the-assistant.md)). MARVIN uses
only servers already on the Mac and never runs one that lives inside the
project. The first lookup can be empty or incomplete while the server indexes,
and servers analyse project code, which some of them evaluate.

### Bet 3 — Deterministic contracts, not "use judgement"

Everywhere MARVIN's behavior matters, a soft rule was first replaced with an
enumerated contract: a MUST-trigger list, a MUST-NOT list, and a narrow
judgement test only for cases the lists don't cover. When to consult the
graph. When a decision requires a written architecture record. When to
spawn the advisor. When a skill fires. What may be written to memory. Each
of these is a **firm surface** — auditable and testable.⁶

That form did its job and then became the problem. By September 2026 the
prompt had grown to 29.4K tokens — 91 MUSTs, 43 MUST NOTs — and current models
*over*-fire on emphatic trigger lists while following a short plain rule as
well as a long one. Since v0.1.115 the shape is: **one plain rule in the
prompt, the procedure in a skill loaded when it is needed, and a gate wherever
the rule must hold regardless of what the model does.** That change took the
base prompt from 29.4K tokens to about 4.4K. A test holds it under 8K; today it
is 17,000 to 20,500 characters, depending on the voice. The procedures ship as
MARVIN's own skills (`marvin:adr`, `marvin:graph-tools`, …) that always match
the running version, and the same test holds the parsed formats verbatim.
Checked against the old prompt on the same three tasks, outcomes matched.¹⁷

The novel step is pushing contracts below the prompt entirely, into the
runtime. MARVIN's tool gate can **deny a blind source-file read** when the
graph should have been consulted first, **deny an edit in
security-sensitive paths** until an advisor consult has happened, and —
since v0.1.102 — **refuse a `git commit`** whose diff touches a security
boundary until the review skills have actually run.¹⁴ Since v0.1.115 the same
gate also requires the change-impact report, which now looks past the call
graph: three parallel tabs had each found the break their own commit caused —
an enum the API spec never learned, a page calling a route by URL string, a
restore script mounting a renamed config file — described it in a backlog item,
and declared scope met. None had a call edge to see. The report now lists files
outside the branch that *name* what the branch changed, and the scope-met check
sends a parked item back when it touches the session's own changes: a break
your change caused is part of the change.¹⁸ The prompt asks; the
gate *enforces*. This "design hooks" layer exists because measurement
showed prompt-only rules decay with prompt length — so the most
load-bearing rules stopped being prompt rules.

A project can also name the skills it owes for the files a tab touches, and the
gate refuses the commit until they have run
([ADR-0138](../decisions/0138-skills-a-brief-names-are-recorded-and-checked-at-the-close.md)).
No skill name is built into MARVIN.

Honesty about the ladder: most of the contract families are still
prompt-level. The enumerated MUST/MUST-NOT form measurably outperforms the
soft language it replaced — that is what the zero-fires audit forced — but
only gate-level rules are truly deterministic, which is why the direction
of travel is downward: when a prompt contract proves load-bearing, it earns
a runtime hook. Since v0.1.103 that promotion has a mechanism rather than a
human reading transcripts: the **practice loop** (§4) mines a project's own
sessions for the failures that repeat, proposes a rule, and an approved rule
enforces at the same gate at one of three tiers.¹⁵ The hooks themselves are configurable (enforce by default,
measure-only, off); the hard-deny floor and the subagent invariant are not
— no configuration weakens those two.⁷

The same philosophy governs scope. Before non-trivial work, MARVIN states a
falsifiable **Definition of Done** (3–5 bullets an observer could mark
yes/no) and verifies against exactly that — *match, not improve*.
Mechanical failures (typecheck, tests, build) self-remediate, capped at
three attempts with an early stop when consecutive attempts produce
identical errors. Scope-level gaps are surfaced with a proposed next step
and **gated on the user** — one gap, one gate. A fully autonomous
retry-until-done loop was considered and deliberately rejected: it
institutionalizes the "helpful spiral" of unrequested work that plagues
agentic tools.⁸

### Bet 4 — Local-first, or: there is no server

MARVIN has no backend. The app and its sidecar run on `localhost`;
inference goes from the user's machine, via the Claude Agent SDK, to the
provider whose key is configured: Anthropic or OpenRouter. Precision matters
here: inference necessarily carries prompt context — including the code
MARVIN reads — to that provider. MARVIN *itself* also fetches the provider's
model list, and the app asks GitHub once a day for the latest release (an
anonymous request).²¹ Tools acting on your behalf can
create others, each passing through the gate: a `git push` to your own
remotes, a shell command you allow, the opt-in browser. Credentials are
the user's own: their Claude Code login on this Mac, or an API key from the
Claude Console or OpenRouter. A key is stored in a `0600` file on the user's
own disk, displayed only as its last four characters, and sent nowhere except
the provider it belongs to.⁹ There is no telemetry by default; the
optional observability integration exports traces to the *user's own*
Honeycomb account, configured by the user. Release artifacts are signed
(minisign, with the public key pinned in three places across two
repositories), and each release carries a list of what is inside the app and a
record of which workflow built it, so the supply chain from GitHub Release to
`brew install` can be checked.¹⁰ The app itself is only ad-hoc signed.

Project state follows the same principle: everything MARVIN learns about a
project — its graphs, memory, decision records, plans, backlog — lives in
*the project's own directory*, in plain text, in the user's repo. MARVIN
holds no cross-project state and starts every new project from zero, by
design. The user's data is the user's.

```mermaid
flowchart LR
  subgraph mac["Your Mac — the entire system"]
    subgraph app["MARVIN.app"]
      ui["SwiftUI IDE<br/>chat · editor · terminal · graph"]
      sidecar["Sidecar on localhost<br/>Next.js + Claude Agent SDK"]
      gate["Permission gate<br/>every tool call, pre-execution"]
    end
    proj["Your project directory<br/>code · graphs · memory · ADRs · plans · backlog"]
    cred["0600 API-key file<br/>Claude Console or OpenRouter key"]
    ui <--> sidecar
    sidecar --> gate
    gate -->|"allowed tool calls"| proj
    cred -.->|"read-only"| sidecar
  end
  anthropic["Anthropic or OpenRouter API"]
  sidecar <-->|"inference, carrying prompt context"| anthropic
```

*Figure 2 — there is no server. Project content leaves the machine in the
inference call to the model provider (which carries prompt context, including
code MARVIN reads); tool-driven egress — a `git push` to your remotes, an approved
shell command, the opt-in browser — happens on your behalf, through the
gate. Credentials are read in place, never copied or forwarded; all
project knowledge lives in the project's own repo.*

---

## 3. How it works: a session

The four bets compose into a working loop. What follows is the actual
shape of a session, not an idealization — the examples are drawn from real
production transcripts, anonymized.¹¹

**Modes set autonomy; the gate confirms edits.** Two orthogonal dials:
*mode* (what MARVIN may attempt — read-only **Ask**, autonomous **Agent**,
approval-gated **Plan**) and *permission strategy* (how each edit is
confirmed — **auto**, per-diff **gated**, or **full auto**, which also waives
the containment confirms a worktree tab raises when it reaches outside its own
checkout, and nothing else: metered CI still asks, and the deny floor is
untouched).¹⁹ The out-of-the-box defaults
are **Agent + auto** — near-full bypass, stated plainly because a
security-minded reader should know it — with the hard-deny floor
(mass deletion, forced pushes, hard resets, publishing)
short-circuiting in every strategy and every mutating call classified and
written to an audit log regardless. Ask mode's read-only promise is
enforced at the gate, not requested: the file-editing tools are denied
outright, and shell commands pass the same mutating-or-not classifier that
polices everything else.

**Plan mode splits strategy from execution.** A Plan turn runs read-only on
the user's chosen *planner* model, presents a numbered plan grounded in the
project's own decision history, and stops. An explicit approval runs it as
a separate turn on the *executor* model. (Routing turns to different
models does not add agents: the conversation stays one thread with one
writer — "single assistant" is about loop topology, not model count.) The approved plan becomes a
durable spine: it persists to a file, ticks off step by step, survives chat
switches and app relaunches, and is re-injected into the model's context
every turn so context compaction cannot make the assistant forget what it
is executing. In a real multi-day session, a compliance-audit plan spanned
dozens of turns; each "Continue" re-anchored MARVIN to *that plan and only
that plan* — no re-auditing, no drift — while an advisor consult caught
five defects in a decision record before it was ratified.¹¹

**Milestones are vertical slices.** A plan for a change that touches more
than one layer must make its first milestone the thinnest path that proves
one flow through every layer it touches — the *tracer bullet* of *The
Pragmatic Programmer* — verified end to end, with later milestones widening
that path. The alternative, "database first, API next, frontend last", has
the agent code each layer against nothing, integration surprises arrive
last, and the user waits longest for the first thing they can see. The
graph supplies the slice: the structural path from the entry symbol the
user touches to the persistence symbol it reaches is the milestone's
touchpoint list. MARVIN ships no notion of what a layer is; the practice
loop (§4) reads a project's layers off its own graph — its directories and
file names — and measures whether plans cross them.¹⁶

**Every turn sees the same prompt, and a small one.** A fresh tab on a mature
project once sent 142,596 tokens on its first request and died compacting six
times in eleven minutes — compaction frees messages, and the problem was
everything else. Measuring it with the SDK's own context accounting found
three faults size alone did not explain: the system prompt differed between
turn 1 and turn 2, and a resumed turn's prompt *replaces* the first, so from
turn 2 the model had no project context from MARVIN at all; "isolation mode"
had never been on, so every turn also carried the user's Claude Code plugins,
the project's instruction file a second time and another tool's memory; and the
indexes (decision titles, memory, backlog) loaded whole. Now one prompt is
recorded per session and everything per-turn — mode, plan, session tree —
rides a reminder on the turn itself; only the user's skills load from Claude
Code's settings; indexes load as their newest slice plus the tool that fetches
the rest; rarely used MARVIN tools load on demand. The same first request was
then **72,284 tokens**.¹⁷ Instruction files are read the way other agents
write them: `CLAUDE.md` and/or `AGENTS.md`, `@path` imports expanded inside the
project, a near-copy of one in the other skipped and reported, and a
subdirectory's file surfaced when work first reaches it.¹⁷ `.claude/rules/*.md`
and `CLAUDE.local.md` are read too.

```mermaid
sequenceDiagram
  actor U as You
  participant P as Planner model (read-only turn)
  participant E as Executor model (Agent turn)
  participant D as Plan file + checklist

  U->>P: the goal (Plan mode)
  P->>P: graph, ADRs, memory — writes structurally denied
  P-->>U: plan card — numbered steps, grounded in project history. Stops.
  U->>E: Approve and execute
  E->>D: plan persisted, steps tagged [N] / [N.M]
  E-->>U: milestone progress, checklist ticks in place
  U->>E: Continue (hours or days later)
  Note over E,D: re-anchored to THIS plan — steps re-injected every turn,<br/>surviving chat switches and context compaction
```

*Figure 3 — planning and execution are different turns on different
models. Approval is an explicit act; a paused plan resumes itself instead
of ballooning into a re-audit.*

**Memory is curated, not logged.** Cross-session persistence is split by
content class, each with an enforced write path: durable *facts*
(invariants, gotchas, constraints) go to a memory index via a tool that
rejects status noise; deferred *work* goes to a backlog parking lot,
consent-gated, never auto-executed; *decisions* go to architecture decision
records; *status* goes to git. The design was forced by a real failure —
an activity-logged memory file that bloated to 419KB, ~99% redundant, and
overflowed the model's context window. The fix was not a bigger window; it
was content-class enforcement at the write boundary.¹²

Curation has a second half, though: a store that only ever grows stops
being read, and an unread backlog is indistinguishable from no backlog.
So the same store gained a **review** pass — it reports near-duplicates
that exact-title matching cannot see, auto-captures nobody triaged, items
referencing files that no longer exist. Every one of those is a heuristic,
which fixes the design: it *reports*, and the human decides. Nothing is
resolved, merged or re-prioritised on the strength of a guess, because
acting on a wrong heuristic deletes work nobody agreed to drop — the exact
loss the backlog exists to prevent. The instruction travels with the data
rather than only in the system prompt, so it survives being read out of
context.¹²

That principle — *surface, never mutate* — is the one to carry across.
Where an assistant's judgement is probabilistic, the safe boundary is
between analysis and application: let it be freely wrong in what it
notices, and structurally unable to act on being wrong.

```mermaid
flowchart LR
  X["something worth keeping"] --> Q{"what is it?"}
  Q -->|"durable fact, gotcha, constraint"| MEM["memory<br/>remember tool → .marvin/memory/"]
  Q -->|"deferred work, noticed in flight"| BL["backlog<br/>backlog_add → .marvin/backlog/"]
  Q -->|"material decision"| ADR["decision record<br/>docs/adr/NNNN-*.md"]
  Q -->|"status, activity"| GIT["git history + changelog<br/>(not memory — ever)"]
  MEM -.->|"re-injected, budgeted"| CTX["next session's first message"]
  BL -.-> CTX
  ADR -.->|"titles index + graph"| CTX
```

*Figure 4 — persistence by content class, each with an enforced write
path. The write tools reject the wrong class, which is what keeps the
next session's context at ~13K tokens instead of 566K.*

**Work that outlives a turn is honest about it.** Background jobs fire a
real follow-up turn on process exit; scheduled wakeups re-invoke the
assistant at a chosen time; and the prompt contract flatly forbids
narrating a watcher that was never armed. The mechanism has to survive the
machine, too: a twenty-hour session that looked stuck every fifteen minutes
turned out, measured against the power log, to be the Mac asleep — 51 of 51
gaps began within seconds of a sleep — so a live turn now holds a power
assertion; a search that silently read the SDK's never-closing stdin is refused
at the gate with the fix; a job's completion is never dropped for waiting
behind a long turn; and running jobs are kept in a ledger that a restart
reconciles, so a crash reports "result unknown" instead of silence.¹⁹ Every real-work turn ends the
same way: the Definition of Done restated as past-tense facts, then an
explicit stop — *"Anything else, or should I stop?"*

---

## 4. What it delivers

Each result below is labeled for what it is — **measured** (a number with
a date and a method), **estimated** (engineering arithmetic, not a
benchmark), or a **design property** (verifiable in source, not in a
chart). All measurements are the author's own, on the author's projects;
n=1 developer is the honest sample size, and the reader's evaluation
should rest on the mechanisms, which are open source.

**Context that no longer overflows (measured — and honest about its
origin).** The baseline was MARVIN's own earlier design: it injected every
decision record plus an unbounded memory log, which on one mature
production project reached ~566K tokens (139 ADRs plus a 419KB memory
file) and simply failed to fit the model's window. The redesign — ADR
*index* instead of bodies, memory *tail* instead of log, knowledge graph
serving details on demand — brought the same project to **~13.4K
tokens**.¹³ Fixing a self-inflicted failure, yes; the claim is that the
*fix is architectural* — an index-plus-graph design whose context stays
budgeted as a project grows, instead of one that degrades back.

**A fixed load that is measured every turn (measured).** The ~13.4K
figure above was the *project context*; the whole first request also carries
the base prompt, the SDK's own preset, tool definitions and skills. On the same
production project a fresh tab's first request went from **142,596 tokens to
72,284** — a stable per-session prompt (+ real settings isolation), indexes as
a recent slice, deferred tool servers, and the base prompt cut from 29.4K to
~4.4K. Every turn now logs its baseline, and a turn that starts over half its
window says so.¹⁷

**Structural questions at graph prices (measured, one repository).** The graph-first rule
replaces open-ended file exploration with one ranked query plus targeted
reads. `graphify benchmark` on
MARVIN's own repository (2026-08-15) puts it at **27.5×** — 268,066 tokens
for a naive full-corpus read against ~9,763 per graph query.⁵ The earlier
~36× figure that appeared here was an engineering estimate that had never
been run against this repo, and is retired. The qualitative property holds
regardless of the multiplier: answers arrive with `file:line` citations
instead of synthesized guesses.

**Plans that survive days, not turns (design property, with transcripts).**
The durable-plan spine is the difference between "the assistant forgot the
plan after lunch" and a multi-day, dozens-of-turns execution that resumes
itself on every Continue. This is MARVIN's most visible end-result in
daily use, and the anonymized transcripts show it running on real work.¹¹

**Each later capability extends a bet (design properties).** *Provider
independence*: an OpenRouter key path with provider-aware model resolution
([ADR-0096](../decisions/0096-provider-aware-model-resolution.md)). *A real
terminal*: a login shell on a pty that dies with the app instead of orphaning
([ADR-0078](../decisions/0078-pty-terminal-in-process.md)). *Parallel
implementation without shared state*, the single amendment to Bet 1: an
implementer may change only the worktree MARVIN made for it
([ADR-0081](../decisions/0081-implementer-subagents-on-isolated-worktrees.md)).
*Blast radius before the edit*, which is Bet 2 applied to change
([ADR-0084](../decisions/0084-blast-radius-and-pre-ship-impact-nudges.md),
[ADR-0085](../decisions/0085-graphify-beyond-search.md)).

**A claim the user can check (design property).** "I checked it in the browser"
was a sentence and nothing more. A browser check now leaves a video and
screenshots in the project's `.marvin/recordings/`, linked from the chat
([ADR-0148](../decisions/0148-browser-checks-leave-a-recording.md)). It is a rule
in a skill, not a gate, and the pictures show whatever was on screen. In the
other direction, the user can comment on lines of the agent's diff and send the
comments to that tab as one message.

**An interface audited like a codebase (measured, then held by tests).** A count
of the app's own source found about 660 text sites below 11 pt, state colours
that could not be read in light mode, and no complete list of screens. There is
now one type scale with an 11 pt floor, text colours at 4.5:1 or better, and an
inventory of every screen. Tests fail on small text, on a low ratio and on a
screen missing from the list
([ADR-0149](../decisions/0149-the-ui-standard-after-the-2026-12-overhaul.md)). The
audit behind it was made from renders and source, not by driving the app, and it
records what was fixed and what is still open.

**Guardrails that get measured, and corrected (worked example).** The
advisor originally persisted each caveat as its own backlog item. One
session produced **12 items in about a minute; 10 were dismissed at the
review and 2 kept** — the 10 were advice the executor had already acted on
in the same turn, arriving pre-satisfied. The cost was never the writes; it
was that two genuine blockers sat among ten dismissible ones. The design was
amended the same day to one durable record plus one review item, with
promotion deferred to the point where the user has the context to judge
([ADR-0095](../decisions/0095-advisor-verdict-is-read-and-caveats-persist.md)).
This is the intended failure mode of the whole approach: a deterministic
contract produces a number, the number contradicts the design, and the
design loses.

**Rules that are mined, not written (measured, n=1 project).** Every
behavioural fix in MARVIN's history came from a human reading many
transcripts by hand — the 2026-05-22 skill audit, the 2026-08-17 stall
analysis, and a 2026-09-02 session audit that found the CI configuration, a
secrets-fetching script, a production sudoers grant and server credentials
shipped across **eight pushes with the review skills invoked 0×**, while
every mechanical rule in the same session held. The immediate fix was a
gate at `git commit`.¹⁴ The general fix is the practice loop:¹⁵ a nightly,
read-only pass over a project's transcripts runs deterministic extractors
for repeat failures and their paired successes (so a finding carries a
*rate*, not a count), scores them with a small linear model whose weights
are fit from the loop's own outcomes, proposes a rule at three distinct
sessions, and — after the user approves — enforces it at the gate and
measures whether it held: a recurrence is *regressed*, a quiet window is
*confirmed*. No model reads a transcript; nothing changes MARVIN's
behaviour without a click. The first backtest on a real project read
**397 sessions in 11 s** and produced six proposals; three were MARVIN's
own defects and were fixed in the runtime that night — which is the
intended shape. The loop is first a way of finding what to fix in MARVIN,
and only second a way of constraining the model. The second report, three
days later, was audited the same way: of four proposals, two were extractor
defects fixed at the source, one was genuine, and one was a gate misfiring
that is now instrumented rather than explained away. The same report
carried the loop's newest kind, plan shape: **201 of 399 sessions** on that
project had planned a change layer by layer, which is the failure the
vertical-slice rule (§3) now refuses.¹⁶

**Decisions that bind (design property).** Architecture decision records
written at decision time are re-read at the start of every future session
and cross-checked
during impact analysis. Month-eight work is confronted with month-two
constraints mechanically, not by luck. 148 ADRs (at v1.4.0) govern MARVIN's own
development — the tool is built under its own discipline, and several of
its subsystems (the memory redesign, the context budget, the verify-then-
remediate contract) exist because that discipline surfaced a real failure
and forced a recorded fix.

**A safety floor (design property, with stated gaps).** The subagent read-only
invariant, the hard-deny floor, checkpoint-based review, rewind and the audit
log together bound the blast radius of a single bad model decision. Where the
floor stops is stated in §5.

---

## 5. The trust model, concretely

For an engineer deciding whether to run an agentic tool on their machine,
the security architecture is the evaluation. MARVIN's, in one place:

- **No backend.** All state local; inference direct to Anthropic or OpenRouter;
  no MARVIN-operated service in the path. No telemetry by default.
- **Credentials.** The user's own: their Claude Code login on this Mac, or an
  API key from the Claude Console or OpenRouter in a `0600` file. A key is never
  logged, never displayed beyond a last-four hint, never sent anywhere but the
  provider it belongs to. MARVIN has no Claude sign-in of its own. Anthropic asks
  for API keys in products built on the Agent SDK, and MARVIN has no approval to
  offer claude.ai login; `MARVIN_USE_HOST_CREDENTIALS=0` keeps MARVIN off the
  login.⁹
- **A structural gate, not a confirmation dialog.** Every tool call passes
  a classifier *before* execution: auto-allow (reads, whitelisted
  commands), confirm (edits, writes, unlisted shell), hard-deny
  (destructive patterns) — with the deny floor active even in full-bypass
  mode, and an audit trail either way. A hard reset, or a command that would
  remove the home folder or another tab's worktree, is refused in its different
  spellings, not only the obvious one. The gate reads text, so a path held in a variable or a script file
  can get past it, and writing a secret file is not on the deny list.
- **An optional sandbox for shell commands, off by default.** When the user
  turns it on, macOS confines commands: writes stay in the tab's checkout, temp
  folders and package caches, and common credential folders cannot be read. It
  guards against mistakes, not against hostile code: the network and localhost
  stay open, MARVIN's own API included. Git over SSH and Docker stop working
  inside it
  ([ADR-0150](../decisions/0150-an-opt-in-sandbox-for-the-shell-commands.md)).
- **Subagents cannot write the main working tree.** Any tool call from a
  spawned agent that would mutate it is hard-denied at the gate. The bounded
  exceptions are an implementer inside its own worktree and the graph
  extractor's output directory. This is the invariant that makes read-only
  research fan-outs safe.⁴
- **Only what MARVIN chose loads.** Turns load the user's skills and nothing
  else from Claude Code's settings: plugins the user enabled there are off,
  and another tool's memory is disabled. MARVIN's own in-process tool servers
  are trusted by the SDK's report of where a server came from, not by its
  name, so a configured server that borrowed a MARVIN name would confirm
  rather than run.²⁰ A plugin the project enabled is copied once per version
  with its hooks removed, so it cannot change under a running turn.
- **Review is enforced at commit, not requested.** A `git commit` whose
  diff touches auth, credentials, CI, sudoers, `.env`, shell scripts or
  migrations is refused until both review skills have run this session;
  more than three files or fifty lines requires code review; docs and
  lockfiles pass. A boundary path is refused every time. A size-only review
  is refused twice per turn, then allowed and logged. The gate fails open on
  git errors.¹⁴ The app ships the review skills it asks for, so a fresh install
  can satisfy it; the user's own copies win.
- **Practice writes nothing on its own.** The loop that mines transcripts
  is plain code, runs read-only, and can only *propose*; a rule enforces
  only after the user approves it, a `deny` tier is offered only where a
  machine-checkable discharge exists, and every bypass is logged.¹⁵
- **Git is guarded at the argv level.** A single choke-point shells to
  git with `shell:false`, whitelists every ref and pathspec, rejects
  flag-injection vectors, and hard-denies force-pushes to main. Credential
  handling is inherited from the user's own helpers — MARVIN never
  prompts for, stores, or transforms git credentials.
- **Changes are reviewable and reversible, with stated limits.** The gate
  snapshots each file's pre-image before the session first touches it; the
  review UI diffs against that snapshot, and reject reverse-applies it,
  restoring the user's uncommitted state, which `git checkout` could not. Edits
  made through a shell command are not in those snapshots. **Rewind** covers
  them: from any earlier message of the user's, take the chat, the files or both
  back to before it, with one undo. It uses hidden git snapshots, leaves HEAD,
  branches and the index alone, and lists, without restoring, files changed
  outside the tab's own turns. It does not undo pushes or anything outside the
  checkout, ignored and secret-named files are never captured, and a tab cannot
  call it
  ([ADR-0144](../decisions/0144-rewind-to-a-message.md)).
- **Releases can be checked.** Every release zip carries a minisign signature;
  the public key is pinned in the app repo, the tap repo and the cask, so
  tampering with any one surface is visibly inconsistent with the other two.
  Each release also lists what is inside the app (an SPDX file), and `gh
  attestation verify` checks that the zip was built by this repository's
  release workflow, whose actions and tools are pinned.¹⁰

```mermaid
flowchart TD
  T["tool call — every one, pre-execution"] --> S{"from a subagent?"}
  S -->|"yes, and it mutates outside its bounded place"| D1["DENY<br/>no writes to the main working tree"]
  S -->|"main loop / read-only"| HD{"hard-deny pattern?<br/>mass delete, forced push, hard reset, publish"}
  HD -->|"match"| D2["DENY<br/>active in BOTH permission modes"]
  HD -->|"no"| CL{"classification"}
  CL -->|"read / whitelisted command"| A["allow"]
  CL -->|"mutating"| M{"strategy?"}
  M -->|"auto / full auto"| A2["allow + audit-log entry"]
  M -->|"gated"| K["confirm card with the exact diff —<br/>you allow or deny with a note"]
```

*Figure 5 — the decision ladder every tool call descends. The deny floor
and the subagent invariant sit above the auto/gated fork; no configuration
weakens those two. The Bet-3 design hooks (graph-first, advisor-on-trigger,
ship-review, and the practice rules the user accepted)
run inside the classification step and can turn an otherwise-allowed call
into a deny — they are the one layer with an off switch.*

None of this makes an LLM infallible. It makes the *consequences* of
fallibility bounded, visible, and — where the tool channel is used —
reversible, and it documents the places it falls short instead of
papering over them.

---

## 6. What MARVIN is not

Honest positioning, category by category:

- **Not an autocomplete tool.** MARVIN is a conversation-driven IDE, not
  an in-editor completion engine; it complements rather than replaces
  editor-native suggestion tools.
- **Not an agent swarm.** Tools built on parallel implementation agents
  promise throughput; the sequential-work evidence says they deliver
  error amplification. MARVIN's bet is the opposite: one accountable
  assistant, bounded helpers (read-only, or confined to their own
  worktree), every write through one gate.
- **Not a cloud service.** There is no hosted MARVIN, no account, no
  server-side state, no usage dashboard watching the user. This costs
  MARVIN the features a backend enables (team sharing, cross-device sync)
  and buys the property that matters more to its audience: the code and
  the credentials stay home.
- **Not model-agnostic middleware.** MARVIN is built on the Claude Agent
  SDK and inherits its tool-use discipline; it routes different *roles*
  (planner vs. executor vs. advisor) to different models. It is designed
  around Claude models (with an OpenRouter key the picker lists OpenRouter's
  catalogue), and it is not a thin wrapper over arbitrary LLM APIs.
- **Not free.** The discipline costs tokens: planning turns, advisor
  consults, and an 8-phase loop spend more per task than a bare CLI
  one-shot. The graph economics and the budgeted context are what claw
  the spend back; whether the trade nets out for you depends on how long
  your projects live. Short-lived scripts don't need MARVIN.
- **Not finished.** MARVIN is a young, opinionated, actively developed project:
  macOS on Apple Silicon only, ad-hoc signed, releases frequent. The 1.0 label
  (2026-10-31) marked the stability of the core loop and its gates, not a
  finished roadmap. This version is 1.4.0; the numbers 1.2.0 and 1.3.0 were
  skipped because old stray tags hold them. The 148 ADRs are public; so are the
  audits that found real flaws, including the ones MARVIN's own tooling caught
  in its own repository.

The through-line: where the field bets on *more autonomy*, MARVIN bets on
*more discipline* — encoded, wherever it has proven load-bearing, in
mechanisms that don't depend on the model having a good day, and honestly
labeled prompt-level where it hasn't yet.

---

## 7. Getting MARVIN

macOS (Apple Silicon), two commands, no toolchain:

```bash
brew tap RobertIlisei/marvin
brew install --cask marvin-ai
```

It needs macOS 14 (Sonoma) or later. First launch requires macOS's one-time
"Open Anyway" step (the app is ad-hoc signed — no paid developer program —
and installs to `~/Applications`). Then use your Claude Code login, or
paste an API key from the Claude Console or OpenRouter in Settings.

- **Source & docs:** [github.com/RobertIlisei/MARVIN](https://github.com/RobertIlisei/MARVIN)
- **Worked examples of the modes and workflow:** [`docs/guides/workflows.md`](../guides/workflows.md)
- **Every functionality in depth:** the companion [Technical Reference](./TECHNICAL-REFERENCE.md)
- **Contributing:** the repo's ADRs (`docs/decisions/`) are the map of
  why things are the way they are; the roadmap (`docs/roadmap.md`) is the
  map of what's next. Both are the recommended first read.

---

## Notes

1. The ≈70% / ≈17× figures come from a 2026 research pass across published
   multi-agent coding evaluations (work from Google, UIUC, Microsoft, and
   Anthropic Research), recorded in
   [ADR-0001](../decisions/0001-single-assistant.md) as the project's
   founding design input — together with a failed multi-agent prototype of
   MARVIN itself. This paper reproduces them as the numbers the design bet
   on, not as results it independently verifies; the primary evidence
   offered here is the design and its source, not these figures.
2. Internal transcript audit, 2026-05-22: MARVIN session transcripts were
   scanned for turns matching each behavioral skill's own trigger
   conditions; five of six skills with "soft-nudge" prompt language had
   fired approximately zero times across thousands of qualifying turns.
   The finding drove the deterministic-trigger redesign.
3. The 8-phase workflow: [`docs/concepts/eight-phase-workflow.md`](../concepts/eight-phase-workflow.md).
4. Subagent read-only invariant:
   [ADR-0030](../decisions/0030-dynamic-workflows-read-only-fan-out.md);
   advisor and scout: ADR-0007, ADR-0014.
5. Graph architecture and lifecycle:
   [ADR-0028](../decisions/0028-multi-graph-architecture.md),
   [ADR-0041](../decisions/0041-project-graph-lifecycle-and-context-budget.md).
   The 27.5× figure is `graphify benchmark` run on this repository
   (2026-08-15), replacing an earlier ~36× estimate that was never measured
   here. It is one repo's number,
   graph query vs. multi-file reading; treat it as an engineering
   heuristic, not a benchmark.
6. The firm-surfaces catalogue: `AGENTS.md` ("The firm surfaces") and
   `sidecar/packages/runtime/src/personality.ts` in the repo.
7. Runtime design hooks: `sidecar/packages/runtime/src/design-hooks.ts`
   (`enforce` / `measure` / `off`).
8. Verify-then-remediate contract: v0.1.55 (2026-07-02), documented in
   the changelog and roadmap.
9. Auth resolution: `sidecar/packages/runtime/src/auth.ts`,
   `auth-config.ts`. Anthropic's authentication and credential-use policy
   (February 2026): [Legal and compliance](https://code.claude.com/docs/en/legal-and-compliance).
   MARVIN reads the login's Keychain token only to list models
   ([ADR-0029](../decisions/0029-keychain-token-read-for-model-discovery.md)).
10. Release signing:
    [ADR-0026](../decisions/0026-release-artefact-signing-minisign.md).
11. Both examples — the multi-day compliance plan and the graph-first
    root-cause — appear with full anonymized transcripts in
    [`docs/guides/workflows.md`](../guides/workflows.md).
12. Memory as durable facts:
    [ADR-0042](../decisions/0042-memory-as-durable-facts.md); backlog:
    [ADR-0044](../decisions/0044-project-backlog.md); backlog review, and
    why it reports rather than reconciles:
    [ADR-0063](../decisions/0063-backlog-groomer-review-not-execute.md);
    classification (`kind`, and `blocked` as its own axis):
    [ADR-0064](../decisions/0064-backlog-kind-and-blocked.md).
13. Context budget measurement:
    [ADR-0041](../decisions/0041-project-graph-lifecycle-and-context-budget.md).
    Measured 2026-06-14 on one mature production project — not MARVIN's own
    repo — whose context comprised 139 ADRs plus a 419KB memory log
    (~566K tokens before the redesign; ~13.4K after). n=1; the mechanism,
    not the multiplier, is the claim.
14. Ship-review gate:
    [ADR-0104](../decisions/0104-ship-review-gate.md). The 0× figure is
    from one audited session (25 turns, 2026-09-02); the hook is
    `checkShipReview` in `design-hooks.ts`.
15. Practice loop: [ADR-0105](../decisions/0105-practice-loop.md); user
    guide: [`docs/guides/practice.md`](../guides/practice.md). The design
    follows Anthropic's own guidance that memory files are "context, not
    enforced configuration" and that blocking an action takes a hook
    ([Claude Code docs: memory](https://code.claude.com/docs/en/memory)),
    and two 2026 papers: *Learning What to Remember*
    ([arXiv:2606.12945](https://arxiv.org/abs/2606.12945)) — a linear value
    model whose weights are learned from downstream outcomes retained 77 %
    of the evidence that later mattered, against 66 % for uniform weights —
    and *MemGuard* ([arXiv:2608.21867](https://arxiv.org/abs/2608.21867)),
    which keeps a verifier's signals attached to a memory for its lifetime.
    The 397 sessions / 11 s backtest is one project on one machine.
16. Vertical slices: the Phase 5 rule in `personality.ts`, the `relations`
    filter on `graph_path`, and the `plan.horizontal` / `plan.vertical`
    kinds (extractor v6). Layers are discovered by `discoverAreas` in
    `graphify-bridge/src/plan-areas.ts`: code files grouped by directory,
    split where a directory holds two or more substantial groups, each
    area's vocabulary its own directory names and file stems kept where
    distinctive; a milestone crosses layers only on directory-level
    evidence from two areas. The tracer-bullet framing follows Matt
    Pocock's AI Engineer Europe talk on why agents fail on horizontal
    plans. The 931 / 318 / 201 figures are a dry run over one project's
    399 transcripts before the rule shipped.
17. Context budget, second pass:
    [ADR-0118](../decisions/0118-one-prompt-per-session-and-settings-isolation.md)
    (one prompt per session, settings isolation, indexes as a recent slice,
    deferred servers, the ~4.4K base prompt and `core-skills.ts`); measured
    with the SDK's `getContextUsage` via `sidecar/scripts/context-baseline.ts`
    on one production project, 2026-09-21. Instruction files:
    [ADR-0119](../decisions/0119-instruction-files-claude-md-agents-md-imports-nested.md)
    (a near-copy is ≥ 50 % of its lines in the other file; real copies measured
    85–88 %, a distinct file 9 %).
18. Own-change consequences:
    [ADR-0121](../decisions/0121-own-change-consequences-are-not-parked.md)
    (`cross-layer-refs.ts`, `checkShipImpactRequired`,
    `ownChangeConsequences`). The textual pass is labelled a heuristic: it
    matches token shapes, never a stack, and was tuned on three live branches.
19. Full auto: [ADR-0115](../decisions/0115-full-auto-is-the-third-posture.md).
    Stalls: [ADR-0120](../decisions/0120-stalls-are-the-machine-asleep-and-a-turn-held-by-a-hung-search.md)
    (`keep-awake.ts`, `checkSearchWithoutPath`, `MAX_JOB_DONE_DEFERRALS`); the
    51-of-51 figure is `pmset -g log` against one 20-hour transcript.
20. MCP trust by provenance:
    [ADR-0117](../decisions/0117-mcp-trust-by-provenance.md). Defence in depth
    — no reachable spoof existed; missing provenance keeps the name-based allow
    and is logged.
21. Release check: [ADR-0086](../decisions/0086-dependency-bootstrap-and-update-check.md)
    (`macos/MARVIN/UpdateService.swift`).

---

*© 2026 Robert Ilisei. MARVIN is open source (MIT). This paper describes
v1.4.0; the repository is the authoritative, current reference.*

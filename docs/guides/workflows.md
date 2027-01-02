# MARVIN in practice — modes & the decision workflow

This guide shows how MARVIN actually works a session: the three **modes**
you drive it with (Ask / Agent / Plan), how it **decides** what to do, and
what a real exchange looks like in each. For the conceptual "why steps,
not agents" background see [How MARVIN works](../concepts/eight-phase-workflow.md);
this page is the practical, example-driven companion.

> The transcripts below are **illustrative** — trimmed to show the shape of
> an exchange, not verbatim logs. Chips in `[brackets]` are the UI surfaces
> MARVIN renders (mode selector, plan card, confirm gate, to-do strip).

---

## Modes

Two dials, not one.

MARVIN separates *what it may attempt* from *how each edit is confirmed*.
They're orthogonal — you set them independently.

| Dial | Values | Question it answers |
|---|---|---|
| **Mode** | `Ask` · `Agent` · `Plan` | What is MARVIN allowed to do this turn? |
| **Permission strategy** | `gated` · `auto` · `full` | How does each edit get confirmed while it works? |

- **Mode** lives in the input toolbar. Default is **Agent**.
- **Permission strategy** sits beside it. The UI names are *asks first*
  (`gated`), *auto-approve* (`auto`, the default) and *full auto* (`full`).

Both belong to the tab. The two compose. `Agent + auto` is heads-down
autonomy; `Agent + gated` is autonomy with a diff to approve on each write;
`Plan + gated` is the most deliberate. Ask mode ignores the strategy — it
can't write regardless.

`auto` runs what `gated` would confirm, but still asks before a tab reaches
outside its own tree, moves a shared `HEAD`, or spends CI minutes. `full`
waives the tree and `HEAD` confirms. Hard denies apply in all three. See
[Confirm gate](../concepts/confirm-gate.md).

---

## Ask mode — read-only Q&A

**What it is.** Exploration and explanation. MARVIN reads, queries the
knowledge graph, traces call paths, and answers — but **cannot** edit,
write, or run a mutating command. This isn't a prompt-level promise: the
permission gate denies any tool that changes something in Ask mode, and the
`claude` program is started without those tools. Read-only is *enforced*, not
advised.

**When to use it.** "How does X work?", "Where is Y implemented?",
"What breaks if I change Z?" — any time you want understanding without
risk of the workspace changing under you.

**Illustrative session:**

```
[Mode: Ask]

You:  How does session auth flow through the API?

MARVIN: Querying the knowledge graph first…
        [graph: 6 nodes matched — auth path]

        Auth enters at `POST /api/chat` (src/routes/chat.rs:41),
        which calls `read_auth()` in src/auth.rs:18. That takes the key configured in Settings and falls back to
        `ANTHROPIC_API_KEY`. The key is never persisted to the
        transcript — it's read per turn.

        Want me to trace where it's attached to the outbound request?

You:  actually just fix the fallback to log a warning

MARVIN: I'm in Ask mode, so I can't edit. Switch the mode selector to
        Agent (or Plan) and I'll make the change — the edit itself will
        still go through your confirm gate if you're in gated.
```

The refusal is the feature: in Ask mode you can hand MARVIN anything —
a production repo, a client's code — and know it's strictly observational.

---

## Agent mode — full autonomy (the default)

**What it is.** MARVIN reads, edits, runs commands, and moves through a
multi-step task end to end. This is the default, and it's the *autonomy
level of the one assistant* — never a spawned team of implementation
agents ([single assistant](../concepts/single-assistant.md) is a hard rule).

For any task of three or more steps, MARVIN emits a **tier-1 task list** —
a neutral blue **`[Task list]`** strip above the input that ticks off live
as it works. That's a bare checklist with *no plan behind it*; it's the
lightweight tracker for "just do it" work.

Each edit is confirmed by your **permission strategy**:

- **auto** — edits apply with no prompt; MARVIN narrates what it changed.
- **gated** — every Edit / Write / unsafe Bash renders a **`[Confirm]`**
  card with the exact diff. You Allow or Deny-with-a-note;
  a denied edit comes back reworked, not abandoned. Reads and whitelisted
  commands auto-allow; destructive patterns hard-deny in *both* strategies.

**When to use it.** A well-scoped change you're happy to let MARVIN carry:
"add a rate limiter to the login route", "fix this failing test", "wire up
the new env var".

**Illustrative session (`Agent + gated`):**

```
[Mode: Agent]  [perms: gated]

You:  Add a 5-req/min rate limiter to POST /api/login.

MARVIN: [Task list]
        1. Locate the login route + existing middleware
        2. Add a token-bucket limiter keyed by IP
        3. Return 429 with Retry-After on trip
        4. Add a functional test
        5. Typecheck + run tests

        Graph points at src/app/api/login/route.ts and a middleware
        helper already used by /api/chat. Reusing it.

        [Confirm] Edit  src/app/api/login/route.ts   (+18 −2)
        ┌─ diff ─────────────────────────────────────┐
        │ + const limit = tokenBucket({ rpm: 5, … })  │
        │ + if (!limit.ok) return json(429, { … })    │
        └─────────────────────────────────────────────┘

You:  [Allow]

MARVIN: Applied. ✓ 2/5
        [Confirm] Write src/app/api/login/rate-limit.test.ts (+34)
        …

        ✓ 5/5 · typecheck clean · 3/3 tests pass

        Scope met: login route rate-limited at 5 rpm, returns 429 +
        Retry-After, covered by a functional test, typecheck + tests green.
        Anything else, or should I stop?
        [Save Session Note]  [Start Fresh Next Turn]
```

Two things worth noticing: the **task list** made the plan-of-attack
visible before any edit, and every turn of real work ends with an explicit
**scope-met handoff** — MARVIN restates the Definition of Done as
past-tense facts and stops, rather than drifting into adjacent "while I'm
here" changes (see [taking decisions](#how-marvin-takes-decisions) below).

---

## Plan mode — draft, approve, then execute

**What it is.** A deliberate two-phase flow for anything big or
irreversible. Plan mode runs a **read-only planning turn** — MARVIN can't
touch the workspace while planning — and presents a numbered plan **inline
as a plan card** that opens with `# Plan — <title>`, then **stops**. The
planning turn runs on your chosen **advisor/planner** model, or on the
executor if no advisor is picked.

Approving is a distinct, explicit act: an **`[Approve & Execute]`** chip
switches into **Agent mode** and runs the plan in a *separate* turn on your
**executor** model. Because execution isn't planning, MARVIN can't silently
re-plan mid-flight. The approved plan becomes a **tier-2 checklist** — a
purple **`[Plan — <title>]`** strip that persists and ticks off *in place* —
and the plan is written to `<workDir>/.marvin/plans/<slug>.md` and opened in
the editor so you can follow along.

**When to use it.** Multi-milestone features, migrations, anything touching
a public contract, or work where you want to approve the *approach* before a
single line changes.

**Illustrative session:**

```
[Mode: Plan]

You:  Migrate the cost tracker from a JSON file to SQLite.

MARVIN: [Plan — Cost tracker → SQLite]      ← read-only, presented inline
        # Plan — Cost tracker → SQLite

        1. Add better-sqlite3 + a schema migration (cost_events table)
        2. Dual-write: keep JSON, also write SQLite (safety net)
        3. Backfill existing cost-tracker.json → SQLite (one-shot script)
        4. Switch reads to SQLite; JSON becomes read-only fallback
        5. Remove the JSON path once a release has proven the migration

        Blast radius: 3 read sites (status bar, /api/cost, weekly rollup).
        Milestone 5 is deferred to a follow-up release, not this change.

        [Open Plan]   [Revise]   [Approve & Execute]

You:  [Approve & Execute]

MARVIN: [Plan — Cost tracker → SQLite]  ← now ticking off, on the executor
        ✓ 1  schema + migration added
        ✓ 2  dual-write in place
        ~ 3  backfilling… 1,204 events migrated
        …
```

The split matters: you reviewed and approved the *strategy* on a
planner-grade model, and only then did the executor start changing files —
with the plan pinned as a live checklist that survives chat switches and
relaunches.

---

## Graphify first — how MARVIN uses the knowledge graph

Before MARVIN reads a source file to answer a structural question — "how
does X work", "who calls Y", "what breaks if I change Z" — it queries a
**knowledge graph** of the project. With MARVIN's rules this is
enforced ([graphify integration](../concepts/graphify-integration.md)); you can
switch the rule off in [Practice](./practice.md).
Querying the graph is far cheaper per question than reading files, and it
catches structural couplings a keyword grep would miss. "Grep and pray" is
the failure mode the rule exists to kill.

Each project gets two graphs, and every query names a **scope**:

- **`code`** — the AST graph (functions, types, calls, imports).
- **`knowledge`** — headings and cross-links from the docs, ADRs, and
  memory. `scope: "all"` queries both.

The graph tools MARVIN reaches for, in rough order of a session:

| Tool | What it's for |
|---|---|
| `graph_summary` | Orient on a cold project — god nodes, communities, size. |
| `graph_search` | Words or a name in, the matching files and symbols out, with their lines. |
| `graph_lookup` | One fact: where it is defined, what it calls, which tests to run for it, who implements it. For a long document: its headings, or one section. |
| `graph_affected` | Who calls a symbol, with file and line, also through its interface, and the tests to run. Lines only the text shows are marked. |
| `graph_change_impact` | What a change touches: the tests to run first, then the callers outside it. |
| `graph_query` | What lies around the symbols of a question. |

**Real anonymized example.** In the same session, a surprising behaviour
needed a root cause. MARVIN's first move was the graph, not a grep:

```
You:  Creating a new admin user seems to spin up a separate workspace per
      user instead of one shared workspace. Why?

MARVIN: [graph_query · scope: code]
        "Why does creating a new admin user create a separate workspace
         per user instead of one shared workspace?"
        → 7 nodes ranked, with file:line citations

        The graph points at the user-provisioning service and the SSO
        callback handler — the workspace is derived per-identity there,
        not looked up from a shared record. Reading those two locations
        now to confirm.

        [Read] provisioning service  ·  [Read] SSO callback
        Confirmed: the callback mints a workspace from the identity claim
        with no "shared-workspace" branch. That's the bug.
```

The graph did the *locating* (which two files, out of hundreds); the file
reads did the *confirming*. That order — graph to point, files to verify —
is the whole discipline. MARVIN cites the `file:line` the graph surfaced,
never a structural claim from imagination.

**Keeping the graph fresh.** While the MARVIN IDE has a project open it
auto-refreshes that project's graphs every turn (AST-only, no LLM cost), so
the graph tracks the code as it changes. A richer semantic pass — the
`/graphify` skill — is manual and opt-in for when you want community
detection and an audit report over the whole corpus.

---

## How MARVIN takes decisions

Underneath every mode is the same decision discipline — a senior-engineer
workflow MARVIN moves through in *one* conversation (no agent hand-offs).
The full step-by-step rationale is in
[How MARVIN works](../concepts/eight-phase-workflow.md); here's what
actually governs its choices while it works.

**Plan-first, execute-second, verify-third.** For anything non-trivial
MARVIN sketches the approach before writing code and checks it after.
Trivial edits (a typo, a one-line comment) skip the ceremony — it won't
write an ADR for a rename.

**Blast radius before architecture.** Before proposing changes, MARVIN
enumerates what the change touches (direct + transitive consumers, contract
surfaces) using the knowledge graph, and classifies each as `no-change` /
`mechanical-update` / `semantic-review` / `breaking`. This is where "oh, we
also need to update the CDK stack" gets caught early.

**Some decisions stop for a written record.** MARVIN writes an **ADR**
(architecture decision record, in the project's ADR directory, for example
`docs/adr/NNNN-slug.md`) when a
decision is material and hard to re-derive — a new dependency, a schema or
protocol change, a security-sensitive choice, a non-backward-compatible
move. It does *not* ADR trivia. For genuinely hard or high-blast-radius
calls it also runs a bounded, **read-only advisor** — a second-opinion
subagent that stress-tests the alternatives before you ever see the plan.

**Define done before doing — match, not improve.** For real work MARVIN
states a falsifiable **Definition of Done** (3–5 bullets an observer could
mark "yes that happened" / "not yet") *before* coding, and verifies against
exactly that — not an ever-expanding sense of quality. Adjacent
improvements it notices mid-task are surfaced as "noticed in flight, not in
scope" and parked (to the backlog) or asked about — never silently landed.
This is the guard against the **"helpful spiral"**: six commits past the ask
because each step seemed worth doing.

**Every real-work turn ends with a handoff.** With MARVIN's rules, it restates the
Definition of Done as past-tense facts and asks whether to continue —
`Scope met: … Anything else, or should I stop?` — with chips to save a
session note or start fresh. Durable facts (invariants, gotchas,
constraints) go to the project's memory via the `remember` tool; status
goes to git; decisions go to ADRs.

**Illustrative session (a decision that stops for an ADR):**

```
[Mode: Plan]

You:  Let's add rate limiting across all API routes. Redis-backed.

MARVIN: This crosses an ADR trigger — a new external dependency (Redis)
        and a cross-cutting contract change. Pausing at the architecture
        phase to write it down before planning milestones.

        [advisor] stress-testing alternatives… (in-memory vs Redis vs
        edge/CDN limits) — done.

        Drafted docs/adr/0007-api-rate-limiting.md:
          Context · Decision (Redis token bucket) · Consequences
          (new infra dep, shared across instances) · Alternatives
          (in-memory: rejected — doesn't survive multi-instance;
           CDN: rejected — no per-user granularity) · Scope of Done

        I've stopped here — review the ADR. Approve it and I'll turn it
        into a milestone plan; or push back and I'll revise or write a
        superseding record.
```

The decision got a durable artifact *before* any code, the advisor
pressure-tested it first, and MARVIN **stopped for your approval** rather
than assuming. That pause is the whole point — a wrong architectural turn
is cheapest to catch here.

---

## A plan over many turns

A long plan can take a day and many turns. The **Continue** control resumes the
active plan and says so in the message: only this plan, no new audit, no search
for other open work. So a paused plan picks up where it stopped.

---

## Picking a mode — quick reference

| You want to… | Mode | Strategy |
|---|---|---|
| Understand code with zero risk of changes | **Ask** | (n/a) |
| Let MARVIN carry a scoped change, hands-off | **Agent** | auto |
| Same, but approve each diff | **Agent** | gated |
| Approve the *approach* before anything changes | **Plan** | auto or gated |
| Do something big, irreversible, or contract-breaking | **Plan** | gated |
| Unattended run in the tab's own worktree | **Agent** | full |

You can switch modes mid-session — planning turns, execution turns, and
read-only questions freely interleave in one conversation.

---

## Related

- [How MARVIN works](../concepts/eight-phase-workflow.md) — the
  conceptual spine behind "how MARVIN takes decisions".
- [Single assistant, not an agent team](../concepts/single-assistant.md) —
  why "Agent mode" is one assistant's autonomy, never a dispatched team.
- [The confirm gate](../concepts/confirm-gate.md) — how the three
  strategies classify and confirm each tool call.
- [Advisor strategy](../concepts/advisor-strategy.md) — the read-only
  second-opinion subagent.
- [ADR-0036](../decisions/0036-ask-agent-plan-modes.md) — the modes
  decision. [ADR-0046](../decisions/0046-plan-as-durable-spine.md) — plan
  as a durable, reconciling spine.

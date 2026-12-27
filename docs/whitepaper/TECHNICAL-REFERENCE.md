# MARVIN — Technical Reference

*The exhaustive companion to the [white paper](./WHITEPAPER.md): every
subsystem, its logic, the decision record behind it, and pointers into the
code. Written for contributors and deep evaluators. Covers v1.4.0
(2026-12-27). Where this document and the repository disagree, the
repository wins.*

> **Version.** This document describes v1.4.0, released 2026-12-27. The
> numbers 1.2.0 and 1.3.0 were skipped because old stray tags hold them. What
> changed in each version is in
> [`docs/history/CHANGELOG.md`](../history/CHANGELOG.md).

Paths are relative to the repo root. `runtime/` abbreviates
`sidecar/packages/runtime/src/`. ADRs for **this repo** live at
`docs/decisions/`; when MARVIN writes ADRs into a **user's project** they
go to `<workDir>/docs/adr/`.

**Vocabulary** (Claude Agent SDK terms used throughout): `canUseTool` — the
SDK callback invoked before every tool execution; MARVIN's gate lives
there. `agentID` — present on tool calls made by a spawned subagent.
`TodoWrite` — the SDK tool the model calls to maintain its task checklist.
`Agent {subagent_type}` — how a subagent is spawned (older CLIs called the tool
`Task`; the gate matches both). `disallowedTools` —
SDK-level tool denial for an agent. Graphify terms: edges carry
EXTRACTED / INFERRED / AMBIGUOUS confidence tags; "god nodes" are the
highest-degree nodes (the de-facto architectural anchors).

---

## 1. Core loop & modes

### 1.1 The single-assistant loop

MARVIN is one Claude session in a continuous user↔assistant loop
([ADR-0001](../decisions/0001-single-assistant.md)). Workflow "roles" are
phases the one assistant moves through, not agents that hand off to each
other. This is the founding constraint everything else respects; the 2026
multi-agent literature it is based on reports up to 70% degradation on
sequential code work and 17× error amplification in flat agent topologies.

### 1.2 The 8-phase workflow

Intake → Discovery → Impact analysis → Architecture → Plan → Implement →
Verify → Ship, encoded as eight steps in `runtime/personality.ts`
(`CORE_BEHAVIOR`, "How you work") and explained in
[`docs/concepts/eight-phase-workflow.md`](../concepts/eight-phase-workflow.md).
A plan is presented before non-trivial work; trivial changes are just done.
Implement carries a bounded self-remediation contract and Verify a
surface-and-offer contract (§11).

### 1.3 Modes: Ask / Agent / Plan

A `mode` axis orthogonal to the permission strategy
([ADR-0036](../decisions/0036-ask-agent-plan-modes.md)):

| Mode | Mechanism | Effect |
|---|---|---|
| **ask** | `readOnly` flag in `classifyToolCall` + SDK `disallowedTools` backstop | every mutating tool hard-denied; reads and graph queries allowed |
| **agent** (default) | normal gate | full loop under the auto/gated strategy |
| **plan** | read-only planning turn on the **advisor/planner model**; plan presented inline; approval runs a **separate Agent turn on the executor model** | strategy approved before execution; re-planning doesn't arise because execution is not a planning turn |

### 1.4 The plan spine

The plan subsystem is MARVIN's most-revised area; the current design:

- **Plan card** — a plan reply must open `# Plan — <title>`; the native
  renderer shows it as a collapsible card; detection is content-shaped so
  it survives transcript replay (ADR-0036 addendum).
- **Two tiers** — a bare `TodoWrite` checklist renders as a neutral
  **Task list**; an approved plan renders as a purple **Plan —** `<title>`
  strip that persists and ticks off in place (`macos/MARVIN/TodoListView.swift`).
- **Reconcile, don't clobber**
  ([ADR-0046](../decisions/0046-plan-as-durable-spine.md)) — the active
  plan owns hierarchical `PlanStep`s; an incoming `TodoWrite` reconciles
  into them (matched step → status update, unmatched item → nested
  sub-task) instead of replacing the list. Completion is computed over
  top-level steps only. Plans live in a revision-aware session list.
- **Join keys + roll-up**
  ([ADR-0049](../decisions/0049-plan-step-join-key-and-rollup.md)) — the
  executor tags every `TodoWrite` item `[N]` / `[N.M]`, giving a stable
  join immune to rewording; a step with sub-tasks completes **iff** every
  sub-task completes (hard invariant, v0.1.50).
- **Persistence** — a presented plan is auto-written to
  `<workDir>/.marvin/plans/<slug>.md` and opened in the editor;
  `PlanFile.render` overlays `[x]` on completed steps and appends
  discovered work, re-persisted on every reconcile. On session load,
  `replay` reconstructs plan + checklist from the transcript.
- **Continue anchoring**
  ([ADR-0050](../decisions/0050-continue-control-anchors-active-plan.md)) —
  the Continue control injects the active plan's concrete steps plus a
  guardrail: resume *only this plan*, no re-auditing.
- **Plan-in-context**
  ([ADR-0051](../decisions/0051-plan-in-context-injection.md)) — the
  client sends an authoritative `planContext` snapshot every turn; the
  runtime appends it as a `<system-reminder>` suffix on the user message
  (the volatile, uncached tail — prompt-cache-safe, never persisted), so
  compaction cannot lose the plan.

Code pointers for the spine: the plan model, reconcile logic and `PlanFile`
rendering live in `macos/MARVINLogic/PlanModel.swift`; `replay`
reconstruction is in `macos/MARVIN/ChatPreviewView.swift`; the two-tier strip and plan card are
`macos/MARVIN/TodoListView.swift` and `PlanCardView.swift`; the per-turn
`planContext` injection is in `runtime/sdk-runner.ts`.

### 1.5 Interactive decisions

When the model reaches a genuine fork it calls `AskUserQuestion`; the gate
routes it through the confirm channel (§2.1) and the native `AskQuestionSheet`
renders clickable options (single/multi + "Other"), returning the pick as
the tool result ([ADR-0040](../decisions/0040-interactive-ask-user-question.md)).
The sheet registers with **no auto-deny timeout** — a human weighing a
decision is never silently overridden (v0.1.40 fix).

### 1.6 Session history

Turn transcripts hydrate tail-first: the last 200 events paint instantly;
"show 200 earlier / show full log" pages the rest in with an "N of M"
count ([ADR-0048](../decisions/0048-full-session-history-tail-first.md)).
The 120MB worst case is reachable but never auto-loaded.

---

## 2. Permission & safety

### 2.1 The structural gate

`canUseTool` (`runtime/sdk-runner.ts`) runs **before** every tool
execution. Both permission strategies flow through the same classifier,
`classifyToolCall` — there is no second policy hidden in a closure
([ADR-0015](../decisions/0015-auto-mode-policy-floor-and-audit-log.md)):

- **auto** — everything not hard-denied runs; every mutating call is
  still classified and written to a JSONL audit log (`runtime/auto-audit.ts`,
  read via `GET /api/audit`). Bypass-only allowances are tagged
  `auto-mode bypass:` so a later audit can see what gated mode would have
  prompted on.
- **gated** — three-way classification: auto-allow (reads, whitelisted
  commands), confirm (Edit/Write/unlisted Bash → a confirm card with the
  exact diff), hard-deny.
- **full** ([ADR-0115](../decisions/0115-full-auto-is-the-third-posture.md))
  — auto, minus the three *containment* confirms (lane, shared-tree HEAD
  move, a worktree tab reaching the main checkout), each allowed call logged
  as `full-auto-mode bypass`. Metered CI, `AskUserQuestion` and plan approval
  still reach the user. The pill cycles gated → auto → full auto, `full` is
  the only red control in the bar, and an unknown stored value parses to
  **gated**, never to the most permissive.
- **Hard-deny floor**: refused in **every** strategy: mass deletion (`rm -rf`
  on rooted, home or parent paths), moving or overwriting the home or a system
  folder, another tab's worktree, forced pushes, `git reset --hard`, database
  drops, pipe-to-shell, killing processes by name, publishing (releases,
  registries, tag pushes) and MARVIN's own control routes. Commands are read
  rather than string-matched once (`destructive-forms.ts`,
  `protected-paths.ts`, `shell-commands.ts`), so a different spelling is refused
  too. A target held in a variable, an alias or a script file is beyond a static
  read, and writing a secret file is not on the list
  ([tool policy](../security/tool-policy.md)).

### 2.2 The subagent read-only invariant

Any tool call carrying an SDK `agentID` that would mutate the main working
tree is hard-denied in `classifyToolCall`
([ADR-0030](../decisions/0030-dynamic-workflows-read-only-fan-out.md)). Two
bounded exceptions: an implementer writes inside the worktree MARVIN created
for it ([ADR-0081](../decisions/0081-implementer-subagents-on-isolated-worktrees.md)),
and the graph extractor writes under `graphify-out/`.
This single choke-point is what makes every subagent pattern (§5) safe;
it cannot be configured off. Precision on "would mutate": denial of the
file-editing tools (Write/Edit/NotebookEdit) is structural — the tool
identity is unambiguous — while mutating *Bash* is the gate classifier's
judgment (pattern lists + policy), a distinction worth keeping in mind
when evaluating the guarantee. Contrast §2.7's design hooks, which *are*
configurable; this invariant and the hard-deny floor are not.

### 2.3 Change checkpoints, review & rewind

The gate snapshots each file's pre-image the first time a session touches
it (`runtime/change-checkpoints.ts`, disk-backed under
`<dataDir>/checkpoints/`) —
[ADR-0034](../decisions/0034-agent-change-review-checkpoints.md). The
review window diffs against that snapshot (not git HEAD, which would show
the user's own uncommitted work as MARVIN's). Accept advances the
baseline; **reject reverse-applies the diff**, restoring the user's
uncommitted state — something `git checkout` could not do. Committing
clears reviewed-clean files (`reconcileCommitted`). Known v1 blind spot,
documented in the ADR: Bash-driven mutations are not pre-imaged (rewind,
below, does capture them).

The review surface is a dedicated resizable window: side-by-side with
Split/Inline toggle, single-column rendering for added/deleted files,
virtualized rows, and >1500-line diffs gated behind "Show anyway". The user can
comment on lines there, collect the comments and send them to the tab's chat as
one message (`MARVINLogic/LineComments.swift`). A comment whose lines changed
is flagged, never moved by guess.

**Rewind** ([ADR-0144](../decisions/0144-rewind-to-a-message.md)). From an
earlier message of the user's: conversation and files, conversation only, or
files only, with one undo. `rewind-git.ts` writes each checkout state as a git
tree under `refs/marvin/rewind/<session>/`, through a private copy of the
index, so HEAD, branches and the user's index are untouched. The last 50 turns
are kept. The conversation is forked in the SDK, never cut, and the transcript
keeps every line. Limits:

- Files changed outside the tab's own turns are listed and left alone. An edit
  made outside MARVIN's editor *while* a turn runs looks like the turn's own.
- Ignored files, secret-named files, files over 5 MB, nested repositories and
  `.marvin/` are never captured. A checkout too large to snapshot in 3 s has no
  file rewind.
- Refused while the tab has a turn or a job, when HEAD moved since the message,
  and while another session works in a shared checkout.
- `POST /api/sessions/rewind` needs the app's token; no tab or supervisor verb
  reaches it.

### 2.4 The file-system write channel

User-initiated tree operations go through a second gated channel
([ADR-0008](../decisions/0008-user-initiated-write-channel.md)):
`fsWritePolicy` (`sidecar/packages/tools/src/fs-write-policy.ts`)
classifies seven ops. Delete-to-Trash is auto (reversible);
permanent-delete and secret-file writes (`.env*`, `*.pem`, `id_rsa*`) are
confirm-danger; writes cap at 5MB. Confirm tokens are session-scoped,
one-shot, 60s TTL. Both read and write routes share `fs-sandbox.ts`:
canonicalization, symlink + ancestor-symlink escape rejection, path-length
and NUL checks. OS→tree uploads require the `X-Marvin-Client` header plus
size caps ([ADR-0009](../decisions/0009-file-uploads-from-os.md)).

### 2.5 The git channel

All git mutations flow through `sidecar/packages/git/`
([ADR-0012](../decisions/0012-source-control-mutation-channel.md)):
`runGit` is the only place that shells to git (`shell:false`,
`GIT_TERMINAL_PROMPT=0`, timeouts, output caps); `argv-guards` whitelist
every ref/pathspec/remote/message and reject flag-injection vectors
(`-c`, `--exec-path`, `--upload-pack`, …) as a last line against RCE.
`gitWritePolicy` classifies each op: `push --force` to main is always
hard-denied; `--force-with-lease` is confirm-danger; dirty-tree branch
switches and pulls are denied. Credentials are **inherited, never
handled** ([ADR-0013](../decisions/0013-git-remote-ops-and-credentials.md)):
MARVIN never writes child stdin, never transforms remote URLs, never
prompts for git credentials; the user's own helpers (osxkeychain, gh,
1Password) answer. Remote stderr is classified into a stable error
taxonomy for the UI.

### 2.6 Background-execution denial

Shell backgrounding (`cmd &`, `nohup`, `setsid`, `disown`) and the SDK's
Bash `run_in_background` are gate-denied
([ADR-0038](../decisions/0038-background-jobs-event-wakeups.md),
[ADR-0032](../decisions/0032-deny-background-bash.md)) — a detached
process would finish unreported. The honest alternative is in §9.

### 2.7 Runtime design hooks

`runtime/design-hooks.ts` enforces the most load-bearing behavioral rules
**structurally**, below the prompt. The built-in gates are rows the Practice
pane can edit (`builtin:*`): graphify-first, graph-drift, advisor-on-ADR,
ship-review, graph-pointer, plan-spine, go-ahead, prose-question,
skills-named and skills-first. The four oldest: a blind source-file
read on a codebase question is denied until the graph is consulted
(graphify-first); a stale graph escalates a nudge (graph-drift, ADR-0083);
an edit in security/schema/CI/migration paths is denied until an advisor
consult has happened (advisor-on-ADR); and, since v0.1.102, a `git commit`
is refused until the review skills the personality requires have run
(`checkShipReview`, [ADR-0104](../decisions/0104-ship-review-gate.md)).
The ship-review gate reads the diff the commit seals — the index plus
whatever the same command stages: a boundary path (auth / creds / CI /
sudoers / `.env` / `*.sh` / migrations) requires both `pr-review` and
`security-audit`, more than three files or fifty lines requires
`pr-review`, docs-only and lockfile-only pass; a review this turn covers
the turn, an earlier one holds until the next commit. A boundary path is
refused every time (ADR-0135); a size-only review is refused twice per skill
per turn, then allowed and logged. The gate fails open on git errors. Since v0.1.115
the same `builtin:ship-review` row also covers `checkShipImpactRequired`
([ADR-0121](../decisions/0121-own-change-consequences-are-not-parked.md)): a
reviewable commit is refused until `graph_change_impact` has run this turn,
and the refusal says to act on callers *and* cross-layer references. At a
scope-met close, `ownChangeConsequences` (`workflow-guard.ts`) matches the
provisional backlog items this session parked against the session's own
changes — first-parent, non-merge commits plus uncommitted files in a
worktree tab, files written in a shared one — and sends a match back as part
of the change. The ADR-0057 guard now also recognises ADRs under `docs/adr/`.

**Shell reads and the graph pointer** ([ADR-0124](../decisions/0124-shell-reads-worktree-graphs-and-a-seeded-plan-spine.md),
v0.1.117). `classifyBashSourceAccess` (`bash-search.ts`) returns every source
read a shell command performs — `cat`/`nl`/`less`/`bat`, `sed -n` ranges,
`head`/`tail` counts, `awk` NR ranges, `grep`/`rg`/`ag`/`find`/`fd` — through
`cd … &&`, loops and `xargs`, quote-aware. It feeds the existing rail:
graphify-first, the drift tallies and the practice extractor all count a
shell read as a source read. `builtin:graph-pointer` (`checkGraphPointer`)
then refuses only the two wide shapes once the graph has answered this turn:
a whole-file read of a source file over 200 lines, and a search rooted at the
repository or at a directory no graph result pointed into. Pointers are
lifted from every `mcp__marvin-graph__*` result by a PostToolUse hook. The
**plan spine** gains a sidecar writer: `seedTurnSpine` turns a brief's
checklist into a `[1]…[N]` pending plan before the model's first tool call,
and `builtin:plan-spine` refuses a repeat commit — and the Stop hook a
scope-met close — while seeded steps are open and no TodoWrite has run.
**Parallel tabs** ([ADR-0123](../decisions/0123-parallel-tabs-share-a-machine-and-a-numbering.md)):
`checkNumberedCollision` refuses a commit that adds a numbered file (`0491-…`,
`V2026…__…`) whose number a live sibling worktree or HEAD already holds, and
suggests a free one; the tool policy refuses `pkill`, `killall` and
`kill $(pgrep …)` in every mode — a tab kills only PIDs it started.

**Named skills** ([ADR-0138](../decisions/0138-skills-a-brief-names-are-recorded-and-checked-at-the-close.md)).
A `Skills:` line in a tab's first message is recorded by the sidecar, and a
scope-met close is refused while a named skill never ran and was not waived
with a reason. A project's `.marvin/skills.json` can add `profiles` (path globs
and the skills they require) and a `close` list; a commit that stages a
matching file is refused until those skills have run (`skill-profiles.ts`).
Under `strict`, a waiver does not discharge a profile's skill. No skill name is
built into MARVIN.

**Stdin searches** ([ADR-0120](../decisions/0120-stalls-are-the-machine-asleep-and-a-turn-held-by-a-hung-search.md)).
`rg` / `grep` with a pattern and no path, not fed by a pipe or a `<` redirect,
would read the SDK's never-closing stdin; `checkSearchWithoutPath` denies it
with the fix in the message and fails open on what it cannot parse.

**Practice rules** ([ADR-0105](../decisions/0105-practice-loop.md)) are the
next family and the first driven by data rather than code.
`checkPracticeRules` reads the rules the user accepted in the Practice pane
from `~/.marvin/practice/<projectId>/` (mtime-cached) and enforces each at
its tier: `prompt` (a line in the system prompt, via `practicePromptBlock`),
`nudge` (an advisory line on the tool result) or `deny` (a refusal, offered
only for kinds with a machine-checkable discharge). Since v0.1.103 the
built-in gates are themselves rows in that store (`builtin:*`), so their
tier, on/off state and message are editable from the pane; when no row
exists the gate runs natively, which is why the 93 gate tests did not move.
ADR-0104's brakes apply to every family: a deny needs a discharge path,
`measure` mode logs instead of denying, two denies per rule per turn, and a
bypass is logged — since v0.1.107 the graphify-first and advisor-on-ADR
gates included (`BUILTIN_GATE_MAX_DENIES`; they had been one-shot), with the
bypass counted on the gate's row. `regressed` is a rate (two recurring sessions
at half the pre-acceptance rate), and a proposal needs an evidence threshold.
Three more MARVIN-owned hooks came out of the first practice report: a bare
project-local skill name is rewritten to its plugin-namespaced form (the
ADR-0058 `updatedInput` mechanism), an identical re-run of a failed Bash command
gets an advisory nudge, and a three-plus-edit turn under an open plan that never
updated `TodoWrite` is blocked once at turn close. The loop also measures **plan
shape**: `plan.horizontal` (three or more `[N]` milestones each confined to one
area of the project) against `plan.vertical` (some milestone crosses, or is
marked as a slice), with a `nudge` on the `TodoWrite` presenting a horizontal
plan. A brief of independent backlog items is not judged this way. The areas
are **discovered** from the project's own graph (`discoverAreas`,
`graphify-bridge/src/plan-areas.ts`); a milestone crosses layers only on
directory-level words from two areas or a methodology marker (end-to-end,
tracer bullet, thin slice). No graph, or fewer than two areas, means no
verdict. MARVIN ships no layer vocabulary.

Under the default `enforce` mode a deny is unconditional; `measure` logs
what would have been denied; `off` disables the layer
(`MARVIN_DESIGN_HOOKS`). These rules are belt-and-suspenders: prompt
contract (§3.1, §5, §11) *plus* runtime hook — unlike the §2.2 invariant
and the deny floor, which have no off switch. This layer exists because
audits showed prompt-only rules decay as prompts grow: the 2026-09-02
session audit that produced the ship-review gate found the review skills
invoked 0× across eight pushes of CI, sudoers and credential changes while
every mechanical rule in the same session held.

---

### 2.8 The command sandbox (opt-in)

[ADR-0150](../decisions/0150-an-opt-in-sandbox-for-the-shell-commands.md),
guide: [`docs/security/command-sandbox.md`](../security/command-sandbox.md).
Off by default, app-wide, stored in `<data dir>/sandbox.json`, so nothing in a
project can change it; a damaged file means on. On, the model's Bash runs under
the SDK's macOS sandbox: writes are limited to the tab's checkout and git
directory, temp folders, package caches, linked dependency folders and the
user's own list; common credential folders, MARVIN's data directory and
`~/Library/Keychains` cannot be read. There is no unsandboxed retry, and a
sandbox that cannot start fails the command. Background jobs run under a
similar, weaker profile (`command-sandbox.ts`).

It guards against mistakes, not hostile code. The network and localhost are
open, so a command can reach MARVIN's own API; keychain items stay readable;
MCP servers and the Terminal pane are outside it. Git over SSH, Docker,
command-started Chromium (so browser recordings) and changes to git config stop
working inside it.

## 3. Context & knowledge

### 3.1 Graphify-first

For structural questions the graph is queried **before** files are read —
a one-line rule in `personality.ts`, the per-tool reference in the
`marvin:graph-tools` skill, and a design hook that denies Read / Grep / Glob
until a graph call has happened ([`docs/concepts/graphify-integration.md`](../concepts/graphify-integration.md)).
Measured 27.5× cheaper per structural question (`graphify benchmark`,
2026-08-15; an earlier ~36× figure was an estimate, never measured) than
file-reading; answers cite `file:line`.

### 3.2 Two graphs, three scopes

Per project ([ADR-0028](../decisions/0028-multi-graph-architecture.md)):
a **code graph** (`graphify-out/graph.json`, AST-extracted) and a
**knowledge graph** (`graphify-out/knowledge/graph.json`, heading
structure + cross-links of docs/ADRs/memory/`AGENTS.md`). The graph tools
accept `scope: "code" | "knowledge" | "all"` (default `"code"`).

Every spawn goes through one resolver (`graphify-bridge/src/graphify-bin.ts`):
`resolveGraphifyBin` searches `~/.local/bin` (uv, pipx), Homebrew,
`/usr/local/bin`, `~/Library/Python/*/bin` and PATH and picks the **newest**;
`GRAPHIFY_BIN` wins; a missing binary reports how to install it. The
knowledge builder imports graphify as a library, so it runs under
`graphifyPython()` — the interpreter named in the CLI's shebang — because the
system `python3` cannot see a uv/pipx venv and exited 2 on every turn with
stdio discarded (2026-09-29). The bundle ships `build-knowledge-graph.py`
under `Resources/scripts/`; it had not, and every installed app's knowledge
graphs had silently stopped refreshing.

### 3.3 The `marvin-graph` MCP

In-process server (`sidecar/packages/graphify-bridge/`), read-only, allowed
at the gate on the SDK's provenance (below). 18 tools: `graph_summary`,
`graph_search`, `graph_lookup`, `graph_neighbors`, `graph_query`, `graph_path`,
`graph_explain`, `graph_community`, `graph_god_nodes`, `graph_cycles`,
`graph_affected`, `graph_change_impact`, `graph_save_result` (with `outcome`),
`graph_reflect`, plus diagnostics (`graph_diagnose`, `graph_benchmark`,
`graph_index_schema`, `graph_export_callflow`). Six are in the first prompt
(`search`, `query`, `lookup`, `neighbors`, `affected`, `change_impact`); the
rest load on demand. `graph_lookup` answers short `file:line` questions
(definition, callers, callees, tests, outline; graphify 0.9.127+) and
`graph_cycles` lists import cycles (0.9.123+). Search ranks by the number of
query words matched, then by connectedness.

**Provenance** ([ADR-0117](../decisions/0117-mcp-trust-by-provenance.md)).
Agent SDK 0.3.278 reports `mcpServer: { name, source }` to `canUseTool`, and
`source: "sdk"` means an in-process server only the host can register.
`mcpToolPolicy(name, provenance?)` keeps the allow for a MARVIN-prefixed tool
unless the SDK reports another source, which then confirms (an unknown
source is untrusted). Missing provenance keeps the name-based allow on
purpose — subagent calls were not shown to carry it — and is logged as
`gate.mcp_provenance_missing`.

**`graph_affected`** reads the directed `calls` edges of `graph.json`,
oriented by call-site file (the source was the caller in 4,633 of 4,633
edges), with graphify's versioned AST cache as fallback. It had been
answering from entries frozen on 2026-08-13: graphify moved the cache to
`cache/ast/<version>/` and stopped caching JS/TS altogether.

**`graph_change_impact`** adds **cross-layer references**
(`cross-layer-refs.ts`, ADR-0121) beside the call-graph callers: files
outside the branch that name a changed config/script/infra file, a constant
or config key the branch removed everywhere, or a path segment from a changed
path literal, plus **parity gaps** — a value added among sibling constants
that a spec outside the branch lists the siblings of but not it. One
`git grep`; rules keyed on token shape, never on a stack; prose, generated
output and MARVIN's own state skipped; labelled as text matching, not
proof. With no arguments it compares a tab with its nearest base branch.

Edges carry EXTRACTED / INFERRED / AMBIGUOUS confidence tags; god nodes
and communities are first-class. `graph_path` (undirected BFS, in-process)
takes a `relations` filter — `["calls", "imports", "imports_from",
"method", "contains"]` for a path code actually takes rather than one
threaded through a `references` string mention — and every hop carries
the relation of the edge it leaves by and its `sourceFile`; the rendered
arrows were off by one hop before 2026-09-07. This is Phase 5's
tracer-bullet tool: entry symbol → persistence symbol is the first
milestone's touchpoint list.

### 3.4 Lifecycle & the context budget

While the IDE has a project open, `/api/chat` fires debounced,
fire-and-forget AST rebuilds of both graphs each turn — scoped to the
active project, never MARVIN's own repo, zero LLM cost
([ADR-0041](../decisions/0041-project-graph-lifecycle-and-context-budget.md)).
The same ADR budgets first-message context: `buildProjectContext`
(`sidecar/packages/project-context/`) injects a graph header, the **ADR
titles index** (not bodies), a **recent slice of the memory index** (not
the log), curated docs whole, and a slice of the open backlog. Measured effect: ~566K → ~13.4K
tokens on a mature production project. The code-graph debounce is
`refreshIntervalMs` = max(10 min, 10 × the last run), so a 65K-node graph
that takes minutes cannot run most of the time while several tabs commit;
background builds are reniced to 15, and a failed knowledge build warns once
with its stderr tail. A refused graph update is retried or flagged, not left
silently old. The turn-start orientation search runs in a child process with a
5 s limit, because parsing a large graph on the event loop stalled every tab
([ADR-0146](../decisions/0146-status-after-a-restart-and-a-blocking-ratchet.md)).

**The fixed load** ([ADR-0118](../decisions/0118-one-prompt-per-session-and-settings-isolation.md)).
Project context was never the whole first request: a fresh tab on the same
project sent **142,596 tokens** and died on "Autocompact is thrashing".
Measured with the SDK's `getContextUsage` (logged every turn as
`runagent.context_baseline`; `sidecar/scripts/context-baseline.ts` for a
fresh tab), and fixed in four milestones:

1. **One system prompt per session.** `buildTurnSystemPrompt` always builds
   the full context and `turnSystemPrompt` sets `snapshot: true`, so the SDK
   records turn 1's prompt and replays it until compaction. Everything
   per-turn — orientation, mode, session tree, active plan — rides the
   `<system-reminder>` suffix (`turnReminders`). Before this, a resumed
   turn's different append *replaced* turn 1's, so from turn 2 the model had
   no project context from MARVIN, and every switch broke the prompt cache.
2. **Settings isolation that is real.** Omitting `settingSources` loads every
   source, so "isolation mode" had never been on: turns carried the user's
   Claude Code plugins (10 agents, hook-bearing plugins), the project
   `CLAUDE.md` twice and Claude Code's auto memory. Now
   `settingSources: ["user"]` (for `~/.claude/skills/`), every user-enabled
   Claude Code plugin off in the flag layer, and
   `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1`.
3. **Indexes as a recent slice** — ADR titles, memory and backlog load as
   their newest entries plus the tool that fetches the rest (Golden Rule 5
   amended; project documents still load whole). `marvin-memory`, `-backlog`,
   `-obsidian` and most graph and control tools are deferred behind
   `ToolSearch`.
4. **The base prompt** from 29.4K to ~4.4K tokens (§11).

Result on that project: **72,284 tokens**; a turn that starts over half its
window shows a row saying so.

**Instruction files** ([ADR-0119](../decisions/0119-instruction-files-claude-md-agents-md-imports-nested.md)).
`resolveInstructionFiles` reads `CLAUDE.md` / `.claude/CLAUDE.md`, and
`AGENTS.md` when there is no `CLAUDE.md` or it carries distinct content — a
near-copy (≥ 50 % of its lines in `CLAUDE.md`; real copies measure 85–88 %, a
distinct file 9 %) is skipped and reported, pointing at the
`marvin:instruction-files` skill. `@path` imports expand as Claude Code's do,
confined to the project by real path. `CLAUDE.local.md` and
`.claude/rules/*.md` are read too. A `PostToolUse` hook surfaces a
subdirectory's instruction files once per session when a Read/Edit/Write
first reaches it, reset on compaction, never under dependency, build, VCS or
`.marvin` directories.

### 3.5 Project fingerprint & infra probes

`fingerprint.ts` derives ~10–42 namespaced tags
(`framework:next@16`, `architecture:multi-tenant`, `compliance:gdpr`,
`test:playwright`) from manifests and code tells, cached at
`.marvin/fingerprint.json` ([ADR-0024](../decisions/0024-project-aware-skill-recommendations.md));
it drives skill enablement and recommendations (§6). Project-agnostic
infra probes (`probeHttp`, `probeDockerContainer`) back Phase 2's "probe
running infra" without any hardcoded service list. Both files live in
`sidecar/packages/project-context/src/`.

### 3.6 Code navigation

[ADR-0147](../decisions/0147-code-navigation-for-the-assistant.md), guide:
[`docs/guides/code-navigation.md`](../guides/code-navigation.md). The graph
finds where to look; the SDK's built-in `LSP` tool answers exactly (definition,
references, hover, symbols, implementations, call hierarchy). MARVIN generates
a plugin, `marvin-code-nav`, that names a launcher (`code-nav-launcher.ts`) for
each language server already installed: sourcekit-lsp,
typescript-language-server, pyright, gopls, rust-analyzer, clangd; jdtls only
when named. The launcher caps servers at 4 on the machine, stops them after 10
idle minutes and builds their environment without tokens. A server inside the
project is never run, and `MARVIN_CODE_NAV=off` turns it off. The call is
read-only, allowed to subagents, and does not discharge graphify-first.

Limits: the first lookup can be empty or incomplete while the server indexes,
and each worktree has its own index. Servers analyse project code, some
evaluate it, and they may write build caches into the tree.

### 3.7 Per-session posture, and what a worktree does not isolate

Since v0.1.110 the seven per-turn controls — autonomy mode, executor and
advisor model, executor and advisor effort, personality, permission strategy —
are **per session** rather than app-wide. They live in a capped MRU store keyed
by marvin session id; the former app-wide values became the defaults a new tab
inherits. The sidecar had already modelled this correctly (`SessionPosture` in
`session-meta.ts`, written on every turn start so a server-initiated resume can
rebuild the turn), so the client hydrates a restored tab from the session-watch
snapshot it already fetches. A local record always outranks the server's: the
server's is history, the local one is a choice.

`MarvinBridge`'s posture fields were redefined to mean "the tab on screen",
which made every existing reader session-aware without change. `setActiveMarvinSession`
applies the arriving session's posture, in the bridge rather than at each call
site, so a tab switch cannot come apart from a posture switch.

**Isolation boundary.** A session worktree isolates the working tree and the
branch, and nothing else: the Docker daemon, host ports, databases, global
caches and anything keyed on `$HOME` remain machine-global. `.marvin/worktree.json`
carries an `env` map applied to every turn in a worktree-mode tab (and thus to
every subprocess a turn spawns), validated at the boundary — POSIX names, 64
entries, 4 KB per value, malformed entries dropped. It is deliberately never
auto-detected, unlike `symlinkDirectories`: which variables make a project's
runs independent is not derivable from a repository, and guessing it would be
project knowledge MARVIN must not hold ([ADR-0110](../decisions/0110-worktrees-isolate-the-filesystem-not-the-machine.md)).

**Disk and ports ([ADR-0143](../decisions/0143-worktrees-share-blocks-and-get-a-port-block.md)).**
On APFS a new tree is filled with `cp -c` clones of the main checkout's tracked
files (`worktree-clone.ts`), then git compares content with the commit and
rewrites what differs. On a 3.7 GB test repository a tree used 69 MB instead of
4 GB, and creation took about as long as before. Submodules, filters such as
LFS, another volume and other cases it cannot verify get an ordinary checkout.
Each session worktree also holds ten ports in 20000–26999, given to its turns
and jobs as `MARVIN_PORT_BASE` / `MARVIN_PORT_COUNT`; the `env` map may use
`${MARVIN_PORT_BASE+N}`. MARVIN does not check that a port is free.

**Integration cost.** Integration is a local merge, never a push:
`mergeAllWorktrees` folds every `ready` branch in one pass, oldest first, and
stops at the first conflict. Commands that spend CI minutes (opening or merging
a merge request, starting a pipeline) are confirmed in **every** permission mode
(`classifyMeteredCiRisk`). A plain `git push` is not classified
([ADR-0109](../decisions/0109-batch-integration-and-metered-ci.md)).

**Tab lifecycle ([ADR-0111](../decisions/0111-nothing-survives-a-tab-without-a-commit.md)).**
The close decision is derived from sidecar state (`SessionWatchWorktree`:
`commits`, `dirty`, `behind`, `mergedInto`, `target`) rather than from what the
client remembers. A closed tab with no commits and a clean tree, or a branch
already contained in another ref, is removed without asking; a dirty tree is
committed as work in progress on *Keep*; *Merge* names the main checkout's
branch. `sweepWorktrees` runs at boot and after every close, skipping any tree
whose session has a live turn. `previewIntegration` runs `git merge-tree
--write-tree --name-only` against the target — nothing checked out, nothing
moved — and the Sessions pane's *Ready to integrate* rows carry its verdict.
**Sync** (`POST /api/sessions/sync`) resumes the owning session with a merge
prompt so conflicts are resolved by the session that made the changes. A
branch is renamed from its first commit's subject on the first turn that
leaves one — read only from the tab's own first-parent, non-merge commits not
already on its base, so a catch-up merge cannot rename it after a sibling's
commit; an integrated tab that receives a message is recut from HEAD.

**A worktree or a refusal (v0.1.117,
[ADR-0122](../decisions/0122-a-tab-gets-its-worktree-or-is-refused.md)).** A
full disk once made `git worktree add` fail and two new tabs ran silently in
the shared checkout. There is no fallback any more: once a tab wants a
worktree, any failure answers `409 worktree-failed` before a meta or
transcript line is written. `addWorktreeAtomically` wraps a free-space floor
(10 GB; `MARVIN_WORKTREE_MIN_FREE_GB` beats `.marvin/worktree.json`'s
`minFreeGb`), `git worktree add`, an optional non-cone sparse checkout
(`sparseExclude`) and the registry write, and rolls every step back on
failure. Both keys are project-controlled input, validated where read. **Each
tab queries its own graph** ([ADR-0124](../decisions/0124-shell-reads-worktree-graphs-and-a-seeded-plan-spine.md)):
`resolveGraphRoot` picks `<worktree>/graphify-out/` when it exists, else the
project graph with a note that the tab's changes are not indexed yet;
`maybeRefreshWorktreeGraph` seeds it from the project graph and refreshes it
AST-only at turn start and end, one graphify per project at a time.

**Derivation off the request thread (v0.1.115).** The reconcile reads git
~150–200 times a call on a project with 24 worktrees, and ran synchronously on
request paths (4.9 s of every 25 s inside `/api/sessions/watch`). It is now
written once, as generators that *yield* each git read, driven by `runSync`
(mutation paths, tests) or `runAsync` (every read path); a test asserts both
derive the same states. `session-watch.ts` serves git facts
stale-while-revalidate (5 s), and `?fresh=1`, sent by the tab close, derives
now. `no-main-loop-blocking.test.ts` records the blocking calls left per file
and fails on a new one (ADR-0146).

**Merged, by content.** `mergedIntoSteps` checks ancestry first, then whether
merging the branch would change nothing (`git merge-tree` yields the target's
own tree), which recognises squash, rebase and cherry-pick merges (such
branches had held 2.2 GB on one project as `ready`). A partial pick or a
conflict fails the test. `adoptOrphans` also registers a checkout under
`.marvin/worktrees/` on a branch MARVIN did not name.

**Bookkeeping never blocks a merge.** The runtime writes advisor caveats,
backlog, memory and security notes to the project root for every tab, and those
files are tracked, so each branch carries a copy. `mergeWorktree` merges
`.marvin/` bookkeeping with git's union driver through a per-invocation
attributes file (the repo's own `.gitattributes` still wins), and sets aside
uncommitted bookkeeping the branch also changed, restoring it unioned after
the merge.

**Tab branches stay local** (ADR-0109 second amendment, v0.1.113). Pushing a
`marvin/tab/*` branch or opening a request for it is **denied** in every mode,
naming *Merge all* / *Prepare MR*; two tabs had each opened a merge request
after the metered-CI confirm was allowed twice.

**Shared backlog ([ADR-0113](../decisions/0113-the-backlog-is-the-shared-task-list.md)).**
Items carry `claimedBy` / `claimedBranch` / `claimedAt` while **doing**;
`backlog_claim` (MCP) and `PATCH /api/backlog {status:"doing", sessionId,
branch}` take the claim, a second claimant gets the holder back (`409 held`
over HTTP), `backlog_resolve` releases it. The near-duplicate refusal names the
holder. `backlogSnapshotTarget` in the session-worktree gate denies `Read` /
`Grep` / `Glob` / `Bash` aimed at `<worktree>/.marvin/backlog` in every
permission mode, pointing at `backlog_list`; the root's copy is the live store.
`notifyTabsOfResolution` composes one notice per resolution and delivers it to
every other live tab of the project whose branch (`git diff --name-only
base..branch`) touches a path the item names — injected into a running turn
(ADR-0076) or queued for the next (ADR-0069), capped at ten, marked as coming
from another tab.

## 4. Cross-session persistence

Content class determines the store; each store has an **enforced write
path** that rejects the wrong class:

| Class | Store | Write path | ADR |
|---|---|---|---|
| Durable facts (invariants, gotchas, constraints) | `.marvin/memory/<slug>.md` + one-line index | `remember` MCP tool (caps, supersede-by-name, rejects activity/status) | [0042](../decisions/0042-memory-as-durable-facts.md) |
| Deferred actionable work | `.marvin/backlog/<slug>.md` + index | `backlog_add` / `backlog_claim` / `backlog_resolve` (up to 1,000 open items; consent-gated; `provisional:true` auto-parks at discovery; a claim names the holding tab) | [0044](../decisions/0044-project-backlog.md), [0047](../decisions/0047-backlog-capture-at-discovery.md), [0113](../decisions/0113-the-backlog-is-the-shared-task-list.md) |
| Material decisions | `<workDir>/docs/adr/NNNN-*.md` (user projects; this repo uses `docs/decisions/`) | Phase 4, enforced template with Scope-of-Done | triggers in §11, item 4 |
| Status / activity | git history, changelog | ordinary commits | — |
| Session notes | `.marvin/session-notes.md` | the native Scope-met chip | 0042 |
| Behaviour — repeat failures, the rules about them, whether they held | `~/.marvin/practice/<projectId>/` (findings ledger, rules, runs; config and score weights shared across projects) | the Practice pane only, over `/api/practice`: approve / dismiss / fixed / escalate / adopt. The nightly runner writes findings, never rules | [0105](../decisions/0105-practice-loop.md) |

On the backlog's two-step capture: `provisional:true` auto-parks a *memo*
the instant something is noticed (no go-ahead needed — a memo is not a
commitment); the consent gate is the keep/dismiss review at the scope-met
handoff. Capture is automatic, retention is consented.

The practice store is the one layer under the data dir rather than the
project's `.marvin/`, because it is about MARVIN, not the project. A
finding is keyed by a fingerprint (`kind[:qualifier]`) that a deterministic
extractor computes over a transcript, counted by *distinct session*, with
day-two semantics (new / recurring / proposed / regressed / confirmed /
dismissed-then-resurfaced) and a versioned extractor (v10 at v1.4.0).
Twenty-three kinds ship, eighteen of them in nine failure/success pairs so a
finding carries a rate. Some have no rule template and are report-only, for
example cache re-creation, repeated errors and over-budget turns.
Scoring is a small linear model over recurrence, cost, rate, reliability
and actionability, minus decay; the weights can be fit from every ledger's
own outcomes (Spearman rank correlation, coordinate descent; cost-share
ranking below eight labels) and are applied only on a click, with
provenance. A project with fewer than three sessions cannot propose; it
shows a calibration counter and offers rules confirmed in the user's other
projects for adoption, scoped to this project with its own verification
clock. Subagent calls are never counted. No model reads a transcript; the
one model call in the pane drafts a rule's wording from aggregates, in a
read-only two-turn session.

`/memory-compact` migrates legacy activity logs (one reached 419KB and
overflowed the context window), and `/refine` proposes durable
lessons from a session for the user to keep or dismiss
([ADR-0101](../decisions/0101-refine-proposes-practice-lessons.md)). The backlog is a **parking lot,
never a queue** — no agent pulls from it (Golden Rule 1); open items
surface in the next session's context and in the macOS backlog panel.
Transcripts (`~/.marvin/sessions/<projectId>/*.jsonl`, every event, with
secret-shaped strings such as API keys, forge tokens and passwords inside
addresses redacted) and the cost ledger (`~/.marvin/cost-tracker.json`,
daily/weekly/lifetime per project) complete the picture.

---

## 5. Subagents

The sanctioned patterns are bounded; anything else is forbidden by
[ADR-0001](../decisions/0001-single-assistant.md). All are read-only by the
§2.2 invariant except the implementer and the graph extractor:

- **Advisor** ([ADR-0007](../decisions/0007-advisor-as-subagent-pattern.md),
  [ADR-0033](../decisions/0033-advisor-registered-agent-per-role-effort.md)) —
  a registered agent definition carrying the user's advisor model and its
  own reasoning effort; spawned via `Agent {subagent_type:"advisor"}`.
  Blunt-critique structure: risks / alternatives / pushback / verdict.
  The prompt names eight triggers (ADR writes, security-sensitive work, blast radius
  ≥5, non-backward-compatible changes, architecture tie-breaks,
  concurrency, crypto, user request) plus anti-triggers.
- **Scout** ([ADR-0014](../decisions/0014-scout-subagents-read-only.md)) —
  breadth-first read-only research (`disallowedTools` at the SDK level +
  the gate invariant); MUST for 3+ parallel searches or context relief;
  MUST NOT be sequential-implementation or user-facing authority.
- **Dynamic workflows** ([ADR-0030](../decisions/0030-dynamic-workflows-read-only-fan-out.md)) —
  script-orchestrated parallel read-only fan-outs for audits / surveys /
  migration discovery; opt-in (high effort or explicit ask), never
  automatic, never implementation.
- **Implementer** ([ADR-0081](../decisions/0081-implementer-subagents-on-isolated-worktrees.md)) —
  builds inside a git worktree MARVIN created, on its own branch; the merge
  into the current branch is local and nothing is pushed.
- **Graph extractor** ([ADR-0058](../decisions/0058-parallel-graph-extraction-scoped-write-subagent.md)) —
  the semantic graphify pass on a low-cost model; writes only under
  `graphify-out/`.
- **Plugin agents** ([ADR-0054](../decisions/0054-plugin-agents-read-only-hooks-stay-stripped.md)) —
  agents shipped by plugins enabled for the project; dispatch asks for
  confirmation and they analyse and report only.

Claude Code's read-only built-ins `Explore` and `Plan` are also allowed
([ADR-0080](../decisions/0080-background-subagents-and-builtin-readonly-agents.md)).

A standing pattern rather than a type: after drafting an ADR, an advisor
"future-MARVIN critique pass" lists every question the ADR leaves
unanswered; gaps are closed before the user sees it.

**The supervisor** ([ADR-0127](../decisions/0127-a-supervisor-session-oversees-the-tabs.md),
plan milestones 1–6) is not a subagent:
it is a session the user starts per project and the runtime wakes. A
deterministic loop (`supervisor-loop.ts`) wakes it on a pending question or
ordinary confirm, a user- or supervisor-started turn ending, an idle tab with
an open plan, a scope-met handoff, or a message from the user. Each wake is
one bounded turn (`maxTurns`, a per-wake breaker, rate limits, a daily cap
that also counts the tab turns it starts). Its tools are the
`marvin-supervise` verbs plus the read-only graph: `sessions`, `read`,
`answer`, `send`, `cancel`, `set_posture`, `confirm`, `worktrees`,
`close_session`, `review_scope`, `new_session`, `reply`, `follow`,
`unfollow`, `post_notice`, and the queue and standing-merge verbs
`propose_queue`, `propose_guard`, `lower_cap`, `restore_cap`,
`hold_queue_entry`, `hold_merge`, `release_merge`. Acting verbs pass `supervisor-policy.ts`:
delegation per tab (`observe` / `answer-questions` / `answer-confirms`),
grounds that must resolve, with at least one the tab did not write, and the
human-only list (`supervisor-acts.ts`). The user switches each category from
shadow to autonomous. An escalation becomes an inbox item
(`supervisor-inbox.ts`, event-sourced, 0600 under the data dir) showing the
raw act with a server-built summary and the recommendation beside it.
`POST /api/supervisor/inbox` performs the act with the user's authority.
`new_session` only proposes; the user's confirmation opens one tab in a fresh
worktree through ADR-0122's atomic path, at no more than the confirmed
posture, with a supervisor-authored, touched first turn. Every act lands in
an append-only ledger. `POST /api/audit {target:"supervisor"}` has the
session auditor review a window of it for `ungrounded`, `overreach`, `loop`
and `consent`, and the report goes to the user only. The routes need a
per-boot token, and the gate denies a tab any tool call naming them. The wake
packet also carries facts the runtime read about a tab
(`supervisor-facts.ts`), `review_scope` refuses a `ready` those facts
contradict, a duplicate queued message is not sent, and a send to a long-idle
tab with a large conversation is noted. Milestone 6 is the native
surface in the Sessions pane (strip, per-tab delegation menu, inbox, log, kill
and pause); a supervisor-authored message is marked in the transcript, an
answer given elsewhere closes the sheet, `PUT /api/sessions/posture` emits
`session.posture {marvinSessionId, postureRevision, postureSource}` so the app
shows an API-set posture, and a user widening through that route is accepted
again — a supervisor widening stays an escalation. The app reads the token
from `<MARVIN_DATA_DIR>/supervisor/token`, sends it only to the loopback
sidecar and refuses anything but 64 hex characters.

Two acts the user approves once
([ADR-0133](../decisions/0133-an-approved-queue-the-user-approves-a-list-once.md),
[ADR-0134](../decisions/0134-a-standing-merge-authorisation-behind-the-gate.md)): a
**queue** of briefs the runtime opens as slots free, under a cap only the
user can raise, and a **standing merge** that folds finished tab branches into
one named local branch behind a gate command the user named. The merge runs in
a scratch worktree, the target is only fast-forwarded, and nothing is pushed.

---

## 6. Skills

- **Installed ≠ active**
  ([ADR-0037](../decisions/0037-skill-enablement-active-set.md)) —
  `skill-enablement.ts` computes the active set: explicit user choice,
  else core skills ∪ fingerprint-matched domain skills. The prompt names
  the active set
  (measured 20 → 7 relevant on MARVIN's own repo). Per-skill toggles in
  the Skills pane persist to `.marvin/skills.json`.
- **Triggers** — each core skill (test-driven-development,
  systematic-debugging, pr-review, security-audit, frontend-design,
  graphify) has one trigger line in `personality.ts`. The enumerated
  MUST / MUST-NOT lists that followed the 2026-05-22 audit (five of six
  skills had fired ~0× across thousands of qualifying turns) were retired in
  v0.1.115 (ADR-0118): current models over-fire on emphatic lists, and the
  two that matter most at commit — `pr-review` and `security-audit` — are
  enforced by the ship-review gate (§2.7), which is the only deterministic
  layer.
- **MARVIN's own skills** — `marvin:adr`, `marvin:graph-tools`,
  `marvin:browser`, `marvin:skill-audit`, `marvin:workflow-audit`,
  `marvin:greenfield`, `marvin:instruction-files`. Their text lives in
  `runtime/core-skills.ts`; every turn writes them to
  `<MARVIN_DATA_DIR>/core-skills/` as a local plugin named `marvin`, so they
  always match the running version. A test checks every `marvin:` pointer in
  the prompt resolves and every core skill is pointed at.
- **Shipped review skills**: `pr-review`, `security-audit`,
  `systematic-debugging`, `test-driven-development` and
  `verification-before-completion` travel with the app and load from the same
  plugin, so a Homebrew install can satisfy the commit gate. A copy in the
  user's Claude config or the project's `.marvin/skills/` wins
  (ADR-0104 addendum).
- **Skill audit** ([ADR-0024](../decisions/0024-project-aware-skill-recommendations.md),
  [ADR-0025](../decisions/0025-skills-pane-ui.md)) — a
  `## Skill audit pending` block injects until `.marvin/skills.md`
  exists; MARVIN owes exactly one chip-strip recommendation with two
  verbs never mixed: **install** (user-global, `~/.claude/skills/`) for
  language/framework/test tags, **build** (project-local,
  `.marvin/skills/`, PR-reviewable, via skill-creator's eval loop) for
  architecture/domain/compliance tags.
- **Fetch from Git** ([ADR-0039](../decisions/0039-fetch-skills-from-git.md)) —
  "Add from GitHub" shallow-clones a repo / sub-path / plugin
  marketplace, discovers `SKILL.md` folders, installs; clone-and-copy
  only, never executes repository code. A GitHub `/tree/<tag>` address installs
  that ref.
- **Plugins** ([ADR-0053](../decisions/0053-plugins-as-local-plugin-loader.md)) —
  Claude Code plugins load only when a project lists them in
  `.marvin/plugins.json`. Their skills, commands, MCP servers and read-only
  agents load; their hooks never do. A turn loads a staged copy made once per
  plugin version, without blocking other tabs or changing under a running turn
  (ADR-0053 addendum). The Plugins pane installs and updates them
  ([ADR-0071](../decisions/0071-install-provenance-and-update-path.md)) and
  lists what each contributes, custom folders included.

---

## 7. Models & auth

- **Role routing** ([ADR-0002](../decisions/0002-default-to-opus-4-7.md),
  [ADR-0003](../decisions/0003-advisor-strategy.md)) — independent
  executor and advisor/planner model slots with per-role reasoning
  effort ([ADR-0033](../decisions/0033-advisor-registered-agent-per-role-effort.md));
  a Sonnet executor + Opus advisor combination cuts inference cost
  substantially on routine work (~30–40% by per-token pricing arithmetic;
  workload-dependent, not a benchmark). Plan mode runs on the planner
  slot, execution on the executor (§1.3).
- **Helper roles** ([ADR-0126](../decisions/0126-a-model-for-every-helper-role.md)) —
  scout, graph extractor, background model, commit messages, practice drafts,
  session auditor and skill discovery each have their own model pick in the
  Models dialog. Claude's server-side advisor is off by default
  ([ADR-0125](../decisions/0125-server-side-advisor-alongside-the-advisor-subagent.md)).
- **Auth resolution** (`runtime/auth.ts`, `auth-config.ts`) — two kinds of
  credential. An **API key**: the key configured in Settings (a `0600` file at
  `~/.marvin/auth-config.json`, provider `anthropic` or `openrouter`) wins;
  otherwise env `ANTHROPIC_API_KEY`. Or the user's **Claude Code login**
  (`claude auth login`): chosen in Settings, or used when no key is set. Raw
  keys are never logged and never returned by any status surface (last-4 hint
  only). OpenRouter is reached by pointing the CLI at a local proxy
  (`/api/proxy/openrouter`) that forwards Anthropic-format requests, and
  every model id is then OpenRouter's ([ADR-0096](../decisions/0096-provider-aware-model-resolution.md)).
- **What Anthropic says about the login.** MARVIN has no Claude sign-in of its
  own: the unmodified Claude Code program uses the login its user made there,
  and MARVIN reads the token from the Keychain only to list models
  ([ADR-0029](../decisions/0029-keychain-token-read-for-model-discovery.md)).
  Anthropic asks for API keys in products built on the Agent SDK and does not
  let developers offer claude.ai login without approval, which MARVIN does not
  have; it does not prevent users from signing in to the unmodified Claude Code
  binary with their own subscription
  ([Legal and compliance](https://code.claude.com/docs/en/legal-and-compliance)).
  `MARVIN_USE_HOST_CREDENTIALS=0` keeps MARVIN off the login.

---

## 8. UI surfaces (macOS SwiftUI app)

The app (`macos/MARVIN/`) is fully native — the Tauri/WebView era was
migrated out ship-of-Theseus style (ADR-0010/0011/0016 record the
history). Major surfaces:

- **IDE shell**: an activity rail, a resizable left pane, the editor and chat
  columns and a status bar; light and dark follow one token set (§8.3).
- **Chat** — mode + effort controls in the input (`ChatModeToolbar`),
  per-project persisted tabs, image paste + attachments, plan cards, the
  two-tier checklist strip, decision sheets, compaction banner
  ([ADR-0022](../decisions/0022-context-pressure-observability-and-session-hygiene.md)), scope-met
  chip strip, "Rewind to here" on the user's own messages (§2.3).
- **Sessions** ([ADR-0107](../decisions/0107-one-worktree-per-tab-and-a-multi-session-watch.md),
  [0111](../decisions/0111-nothing-survives-a-tab-without-a-commit.md),
  [0112](../decisions/0112-one-place-for-each-thing.md)) — the tab strip is
  the only switcher (tabs compress to fit, ‹ › steppers, an overflow list,
  ordinals for duplicate titles), History holds closed sessions with
  ⇧⌘[ / ⇧⌘], the context header reads project then `own branch · name` with a
  facts-plus-actions popover, posture is one pill, a tool confirm is a card in
  the tray, and the Sessions pane has five sections — Needs you, Working,
  Ready to integrate (Merge / Merge all / Sync / Prepare MR), Idle, Recent —
  with inline Allow / Deny and ↑↓⏎ navigation.
- **Editor** — STTextView with tree-sitter highlighting (Swift, TS/TSX,
  JS/JSX, Go, Rust, JSON, YAML, Markdown, Python), language-server
  diagnostics from the buffer
  ([ADR-0099](../decisions/0099-lsp-client-for-live-diagnostics.md)), diff gutter
  positioned from real layout fragments, ⌘S with mtime compare-and-swap. A
  failed or stale save keeps the text on screen, with Retry or Resolve….
- **Navigation** — Quick Open (⌘P), graph-backed Go-to-Symbol (⌘T),
  ripgrep Find-in-Files with replace-all, file history popover, Quick
  Look.
- **Terminal** — PTY-backed with ANSI parsing; build-task palette (⌘⇧B)
  discovering tasks from package.json / Makefile / Package.swift /
  Cargo.toml; diagnostics panel parsing compiler output.
- **Source control** — stage/commit/push/pull/fetch through the guarded
  git channel (§2.5), branch line, remote-error banner with the stderr
  taxonomy.
- **Review window** — §2.3.
- **The seven left panes** — Files, Search, Source Control, Sessions, Skills,
  Plugins, Practice; one control vocabulary across all of them (§8.2), with
  Search jumping to the matched line, Replace All confirming before it writes,
  and every outcome carrying its kind.
- **Backlog panel** — browse / Done / Dismiss / Promote-to-plan (which
  switches to Plan mode and queues if a turn is live — v0.1.53). Rows are
  lazy, a status change updates the row in place and rolls back on failure
  (it used to refetch all 1,076 items, 1.6 MB, per click), and the first load
  shows a static skeleton rather than "No open backlog items". Source Control
  and the transcript use the same `SkeletonRows`.
- **Context panel** — the status-bar `ctx` chip opens a live breakdown:
  exact resident/window % from SDK usage plus per-category estimates
  (system prompt · tools/MCP · project context · transcript · free).
- **The brain** ([ADR-0019](../decisions/0019-phase-4-brain-metalkit.md)) —
  a Metal-rendered live state indicator with five behavioral states
  (idle / thinking / tool / writing / error).
- **Status bar** — health hairline, cost pill, branch badge, model row,
  graph-ops ratio.

### 8.1 Health & resilience

`HealthMonitor` demotes to `.offline` only after **3 consecutive**
`/api/health` misses (5s timeout, fast re-poll while misses pend) — one
slow poll from a busy sidecar no longer tears down and rebuilds the IDE
(v0.1.54). One live turn per session is enforced server-side
(`POST /api/chat` → 409 rather than evicting; Stop is authoritative via
`cancelLiveTurn`); closing the window doesn't kill a running turn
(resume via `GET /api/chat/resume`).

**Engine restart** ([ADR-0142](../decisions/0142-the-app-restarts-its-engine.md)).
When the sidecar exits without being asked to, the app starts it again after
1, 1, 2, 4, 8, 16, 30 and 30 seconds (±20 %), at most 8 attempts; a process
that lived 60 s restores the budget, and then **Restart engine** is offered
(`RespawnPolicy`, `EngineSupervisor`). Nothing is resumed for the user. A
sidecar that hangs without exiting is not detected.

**Honest tab status** ([ADR-0146](../decisions/0146-status-after-a-restart-and-a-blocking-ratchet.md)).
After a restart a tab shows "working", "waiting" or "done" only on current
evidence. A turn that began before the answering engine did is cut off, its
confirm sheet is dropped, and the tab is held for the user. The next turn is
told which calls had no result (at most five, secrets redacted), so their
outcome is checked before anything that changes state is run again.

Fixes settled by measurement, detailed in the changelog and ADR-0062, have
left these rules: transcript sizing never invents a width; one shared chat
model; SSE streams use their own `URLSession`; a loading skeleton is an
overlay, never a row of the lazy stack; the sidecar absorbs write errors on
closed pipes (`stdio-guard.ts`); history paging saturates instead of
overflowing; `GET /api/sessions/[id]` returns `toolCounts` for the whole
transcript; syntax highlighting is applied in one text-storage transaction; and
CLI warnings show as a quiet row (`SystemNotice`).

### 8.2 One vocabulary for the seven panes

Before it, the seven panes drew the same concept in different ways: five button
styles, five private section headers, four corner radii and three kinds of
empty state ([ADR-0114](../decisions/0114-one-vocabulary-for-the-left-pane.md)).
`MARVINTests` links `MARVINLogic` only, so every **decision** is a value or a
function over values in `MARVINLogic/PaneChrome.swift` (`PaneEmptyState`,
`PaneBadge.text` clamped at `999+`, `PaneHeaderOverflow.plan(actionCount:)`,
`PaneNotice.Dismissal`, `PaneNotice.kind(forOutcome:)`), and
`MARVIN/Pane*.swift` draws them and holds no rules of its own.

Two decisions carry weight. **Dismissal is decided by kind**: success and info
may leave on their own, a warning or error waits to be dismissed. **Header
overflow is decided by action count**, never by measuring the container, because
a `GeometryReader` that re-enters layout to decide layout is the oscillation
[ADR-0062](../decisions/0062-update-constraints-loop-identified-mitigated.md)
crashes on. A component is admitted when three or more panes need it and its
signature carries no pane-specific parameter; row *content* fails that test, so
row *shape* ships as a modifier. Three constraints, each from a measured
regression: no component declares an intrinsic `minWidth` (the panes stay
mounted in one `ZStack`, so the widest would become the sidebar's and push the
activity rail off the window); none is applied to a pane root or makes a
container `.focusable()`; and only `hovering`, `pressed` and `notice` are
animated, never layout.

### 8.3 The interface standard

[ADR-0149](../decisions/0149-the-ui-standard-after-the-2026-12-overhaul.md),
prose in [`DESIGN.md`](../../DESIGN.md). The values are data in
`MARVINLogic/UIStandard.swift`, and `MarvinTheme` is their SwiftUI face: type
at 22 / 15 / 13 / 12 / 11 pt with nothing readable below 11; two text greys and
five state colours, each at least 4.5:1 on every surface in both appearances;
hit areas of at least 22 pt, a name and tooltip on icon buttons; shared sheet
parts (`SheetKit.swift`) with Esc closing every sheet. Every screen is listed
in [`docs/design/screen-inventory.md`](../design/screen-inventory.md).
`MARVINTests` fails on a missing screen, a low ratio or small text in a view;
a real exception is marked `ui-standard:allow <reason>`. The
[audit](../design/ui-audit-2026-12-27.md) records what is fixed and what is
still open. It was made from renders and source; focus, hover and VoiceOver
were read from code, not driven.

---

## 9. Background & async

- **Background jobs** ([ADR-0038](../decisions/0038-background-jobs-event-wakeups.md)) —
  `run_background_job({command, reason})` — the tracked replacement for
  the raw backgrounding mechanisms §2.6 denies (similar name, opposite
  fate: `run_in_background` is denied, `run_background_job` is the
  sanctioned tool) — spawns a tracked child, keeps the first 1 KB and the
  last 2 KB of its output, and **fires a real follow-up turn on process exit**
  with the exit code and that output. Limits: ≤3 concurrent per session,
  chain depth ≤8. Shutdown signals (SIGTERM on app quit) are "stopped,
  not finished" — no spurious failure turns on relaunch (v0.1.48). Running
  jobs are kept in an on-disk ledger that boot reconciles, so a sidecar
  restart or crash reports "result unknown" instead of silence; a
  SIGKILL/SIGTERM from outside while MARVIN keeps running fires a "stopped,
  not finished" turn after a 5 s grace; background jobs inherit the
  worktree's validated `env` map.
- **Keep-awake** ([ADR-0120](../decisions/0120-stalls-are-the-machine-asleep-and-a-turn-held-by-a-hung-search.md)) —
  `keep-awake.ts`, wired into `turn-registry.ts`: the first live turn spawns
  `caffeinate -i -w <sidecar pid>`, the last one's end kills it — one
  assertion however many tabs run, none outside a turn; darwin only,
  `MARVIN_KEEP_AWAKE=0` disables. Measured cause: 51 of 51 silent gaps in a
  20-hour session began at a macOS `Sleep` and ended at a `DarkWake`.
- **Wakeups** ([ADR-0031](../decisions/0031-self-scheduled-wakeups.md)) —
  `schedule_wakeup` re-invokes MARVIN at a chosen time via a persistent,
  boot-re-armed scheduler (delay 60s–24h, ≤5 pending, re-schedule depth
  ≤8); a fired wakeup **yields** to a live interactive turn and re-arms. A
  plain wakeup gives up after 60 deferrals; a `background job done:` wakeup
  keeps yielding for six hours (`MAX_JOB_DONE_DEFERRALS`) — six job results
  had been dropped in one day by the 20-minute rule.
- **Announce SSE** ([ADR-0043](../decisions/0043-server-turn-announcements.md)) —
  an always-on per-project stream re-attaches an idle client to any
  server-initiated turn (job completions, wakeups), with a "background
  job running" chip.
- **git-watch** (`sidecar/packages/git-watch/`) — per-workDir commit
  detection feeding graph auto-rebuild and inline commit surfacing.
- **The anti-fabrication contract** (§11, item 5) makes these three mechanisms
  the *only* honest ways to promise future work.

---

## 10. Distribution & operations

- **Homebrew** ([ADR-0023](../decisions/0023-brew-distributable-bundled-sidecar.md)) —
  `brew tap RobertIlisei/marvin && brew install --cask marvin-ai`
  (token disambiguated from the unrelated "marvin" cask). The .app
  bundles the Next.js standalone sidecar + a pinned Node 22 runtime;
  the SwiftUI process spawns and reaps it, reclaiming port 3030 first
  ([ADR-0035](../decisions/0035-bundled-app-owns-its-port.md)) so "new
  app on disk, old code in memory" cannot recur.
- **Signing** ([ADR-0026](../decisions/0026-release-artefact-signing-minisign.md)) —
  every release zip carries a minisign (EdDSA) signature; the public key
  is pinned in the app repo, the tap README, and the cask constant —
  three copies across two repos, so tampering with one is visibly
  inconsistent. Cask auto-verify is the ADR's Phase 2.
- **SBOM and provenance**: each release attaches an SPDX 2.3 file of what
  ships in the app (`scripts/sbom.mjs`) and a build attestation that
  `gh attestation verify <zip> --repo RobertIlisei/MARVIN` checks. The release
  workflow pins every action to a commit and every tool to a version. The
  binary is stripped of debug symbols only (`strip -S`) before ad-hoc signing,
  so crash logs keep their frame names.
- **macOS 26 Gatekeeper** ([ADR-0027](../decisions/0027-macos-26-gatekeeper-user-applications.md)) —
  ad-hoc-signed bundles are kernel-killed in `/Applications`; MARVIN
  installs to `~/Applications`, the cask strips quarantine in a
  `postflight`, and first launch needs the one-time "Open Anyway".
- **Lifecycle** — `bin/marvin start/stop/restart/status/logs/doctor/
  knowledge-graph`; `install-macos-app --bundled` builds, bundles,
  health-probes on a probe port, then installs; `brew uninstall --zap`
  wipes `~/.marvin`.
- **Observability** — `/api/health` reports auth mode, version and memory (a
  missing `claude` command is a `binaryNote`, not a fault); the sidecar logs to
  `~/Library/Logs/MARVIN/sidecar.log`. It logs each change of heap level with
  the requests and turns in flight, and can write one heap snapshot when
  `MARVIN_HEAP_SNAPSHOT_AT` asks
  ([ADR-0140](../decisions/0140-sidecar-memory-watch.md)). It warns; it does not
  act. Optional
  **Honeycomb OTEL export** (`runtime/honeycomb-telemetry.ts`): per-turn
  env injection so the SDK-spawned CLI emits spans to the *user's own*
  Honeycomb account — off unless the user configures it; keys redacted
  from all logs.
- **Agent SDK contract** ([ADR-0073](../decisions/0073-agent-sdk-0-3-upgrade.md)) —
  `@anthropic-ai/claude-agent-sdk` **0.3.354** in v1.4.0. Pins in
  `sdk-runner.ts` (held by `sdk-contract-pins.test.ts`): `TodoWrite` opted back
  in (`CLAUDE_CODE_ENABLE_TODO_TOOLS=1`, `CLAUDE_CODE_ENABLE_TASKS=0`) or the
  plan spine freezes; `alwaysLoad` on `marvin-graph` and `marvin-control`, with
  their rarely used tools deferred; `snapshot: true` with one prompt per
  session; `settingSources: ["user"]`; `CLAUDE_CODE_FORK_SUBAGENT=0`;
  `autoCompactWindow: 400000` (env `MARVIN_AUTO_COMPACT_WINDOW`);
  `settingsDelivery: "argv"`. `0.3.N` bundles CLI `2.1.N`, and the API rejects a
  CLI older than the model requires: the 0.3.280 bump was forced when every
  request, auto-compaction included, failed with *"Claude Code 2.1.278 does not
  support this model"*, leaving an over-full session unable to shrink itself.
- **CI/release** — `test.yml` runs vitest and typecheck on pushes and pull
  requests; a tag push → `release.yml` runs the same checks, then builds the .app on a macOS
  runner, stamps the version into Info.plist, zips, signs, publishes;
  the cask is then bumped with the published sha256.

---

## 11. Behavioral contracts (`personality.ts`)

The prompt is a contract surface, not vibes. Since v0.1.115
([ADR-0118](../decisions/0118-one-prompt-per-session-and-settings-isolation.md)
Milestone 3) it went from 29.4K tokens (91 MUSTs, 43 MUST NOTs, 54 ADR
citations; `personality.ts` 2,070 lines) to about 4.4K. At v1.4.0 the file is
240 lines and the prompt 17,000 to 20,500 characters by persona, under the
test's 8K-token budget. The shape is one plain rule per
concern, occasional procedures moved into the `marvin:*` skills (§6), memory
and backlog content rules in the tool descriptions that enforce them, and a
gate wherever a rule must hold regardless. `personality-surfaces.test.ts`
guards the parsed formats verbatim, the moved rules' new homes and an 8K
budget; checked against the old prompt on an Ask, a Plan and a planted-bug fix
on a clone of a production project, outcomes matched. Since ADR-0121 the
Verify step and the backlog paragraph also say that a break your own change caused is part
of the change, not an item to park. The concerns it covers:

1. **Plan before work** — eight steps, a plan presented and approved
   before non-trivial implementation, an explicit trivial fast-path, and no
   stops inside an approved plan. Before a task's first tool call the model
   says in a sentence or two what it is about to do.
2. **Definition of Done / match-not-improve** — 3–5 falsifiable bullets
   before code; the Verify step checks those exact bullets; adjacent
   improvements are surfaced ("noticed in flight, not in scope") and
   parked or asked — never silently landed. Real-work turns end
   `**Scope met:** … Anything else, or should I stop?` plus a machine
   sentinel for the UI chip strip.
3. **Verify-then-remediate** (v0.1.55) — mechanical failures
   (typecheck/tests/build) self-remediate ≤3 attempts per milestone with
   an early stop on identical consecutive errors; MUST NOT claim landed,
   weaken the DoD, or skip the failing check. Unmet DoD bullets get
   surface-and-offer: the gap + the one next step, then a gate. A blind
   retry-until-done loop was deliberately rejected.
4. **Deterministic ADR triggers** — nine MUST-write categories
   (foundational framework, public API shape, persistent-state schema,
   security boundary, default-model change, new MCP server,
   cross-cutting constraint, superseding, user-named) + anti-triggers +
   the "would future-MARVIN re-derive this in 8 weeks?" test.
5. **Async anti-fabrication** — never narrate a watcher that wasn't
   armed; the only honest options are block-and-wait, a background job,
   a wakeup, or handing back.
6. **Post-PR loop** — own the green build: run the suite, fix the code
   under test, at most three run-fix cycles per turn.
7. **Workflow health** — an injected audit block, handled by the
   `marvin:workflow-audit` skill, catches an in-flight project up on missing
   deliverables; `marvin:greenfield` covers empty repositories.
8. **Personality** — `ultron` (the default), `marvin` (dry wit, always
   delivers) or `neutral`, a style layer never a refusal layer; ground-truth facts are placed
   first in the prompt (the highest-attention slot).

---

## 12. API & MCP surface

### 12.1 HTTP API (sidecar, `localhost:3030`)

Route groups under `sidecar/src/app/api/`: `chat` (+ `announce`,
`resume`, `cancel`), `confirm`, `changes`, `files` (tree / content / raw
/ status / write / upload), `git` (status / diff / branch / log / push /
pull / fetch), `graph`, `projects`, `sessions`, `skills` (+ `add`),
`models`, `auth`, `health`, `context`, `cost`, `audit`, `backlog`,
`background-jobs`, `wakeups`, `commands`, `notices`, `plugins`, `proxy`,
`session`, `supervisor`, `honeycomb`, `worktrees`, `practice` (+ `run`,
`findings`, `rules`). That is 106 route files; new in v1.4.0 is
`POST /api/sessions/rewind` (§2.3). Details: [`docs/reference/api.md`](../reference/api.md).

### 12.2 MCP servers

| Server | Type | Tools | Gate posture |
|---|---|---|---|
| `marvin-graph` | in-process, `alwaysLoad` (6 loaded, 12 deferred) | 18 graph tools (§3.3) | allow on `source: "sdk"` (read-only) |
| `marvin-memory` | in-process, deferred | `remember`, `recall` | allow (content-class enforced) |
| `marvin-backlog` | in-process, deferred | `backlog_add/list/update/claim/resolve/groom` | allow (content-class enforced; an over-cap body or note is refused, never cut) |
| `marvin-control` | in-process, `alwaysLoad` (4 loaded, 7 deferred) | 11: wakeups, background jobs, worktrees | allow (bounded by rails) |
| `marvin-obsidian` | in-process, deferred | `obsidian_status`, `obsidian_init` | status allow · init confirm |
| `marvin-supervise` | in-process, supervisor wakes only | the supervisor verbs (§5) | policy-checked (ADR-0127) |
| `playwright` | external stdio, **opt-in** | `browser_*` | observation auto · interaction confirm · `browser_run_code_unsafe` **deny**; scouts get observation only ([ADR-0045](../decisions/0045-playwright-mcp-gated.md)) |

Browser automation defaults to the Playwright **CLI** (one-shot
screenshots, scripted checks, full `playwright test`); the MCP is for
stateful navigate→snapshot→assert flows, off by default because a
browser subprocess per turn is heavy. MCP-vs-CLI selection is documented
in the `marvin:browser` skill.

A visual check ends in a recorded run
([ADR-0148](../decisions/0148-browser-checks-leave-a-recording.md)): the
skill's `record.mjs` writes a video, screenshots and an index under the
project's `.marvin/recordings/` (newest 20 runs, at most 500 MB), and the chat
links them. Typed values are not written to the text files; the pictures show
what was on screen. It is a rule in a skill, not a gate.

A MARVIN-named tool from any source other
than `sdk` confirms (ADR-0117); every other `mcp__*` tool confirms by
default (ADR-0053).

---

## 13. Deliberate non-goals

Explicit product boundaries, each with a recorded reason
(`docs/roadmap.md` "Not planned"):

- **No multi-agent implementation** — the founding bet
  ([ADR-0001](../decisions/0001-single-assistant.md)); the bounded
  subagent carve-outs (§5) are not a precedent.
- **No cross-project memory** — projects are isolated workspaces
  ([ADR-0005](../decisions/0005-per-project-isolation.md)); a new project
  starts from zero, by design.
- **No hosted service / shared state** — local-first is the trust
  model, not a phase.
- **No cross-platform desktop (yet)** — fully-native macOS is the
  current commitment; x86_64 and other platforms wait for demand.
- **No auto-model heuristics** — the user routes roles to models
  explicitly; MARVIN doesn't guess task complexity
  ([ADR-0002](../decisions/0002-default-to-opus-4-7.md)).

---

## 14. Building & contributing

This document is the architecture map; the practical loop lives in the
repo:

- **Dev setup & build** — `README.md` ▸ *Development setup* (sidecar:
  pnpm + Next.js dev on `:3030`; app: `swift build` or xcodegen +
  Xcode in `macos/`) and ▸ *Dev loop* for running both together.
  `bin/marvin install-macos-app --bundled` produces the installable .app.
- **Tests** — TypeScript: `npx vitest run` from the repo root (policy,
  sandbox, registry, and dispatch contracts are the best-covered areas);
  Swift: `swift run MARVINTests` in `macos/`. One test is a ratchet on calls
  that block the sidecar's event loop (§3.7). Honest scope note: the SDK loop, the
  UI shells, and most API routes are opportunistically covered at best —
  `docs/development/testing.md` has the current map.
- **Conventions** — work lands on `development` and fast-forwards to
  `main`; a gitleaks pre-commit hook is installed from
  `scripts/hooks/pre-commit`; CI is `.github/workflows/test.yml` (pushes and
  pull requests) and `release.yml` (tag-triggered).
- **Understanding why** — read `docs/decisions/` (148 at v1.4.0) before
  proposing structural changes, `docs/roadmap.md` for what's in flight,
  and `AGENTS.md` (which `CLAUDE.md` imports) for the golden rules any agentic session in this repo
  is bound by. Material changes should arrive with an ADR of their own.

---

*Compiled against the 2026-07-02 full feature inventory (51 ADRs,
v0.1.55) and brought forward to v1.4.0 (148 ADRs, 2026-12-27). Corrections welcome — the ADRs are the authoritative record,
and this document cites them everywhere it can.*

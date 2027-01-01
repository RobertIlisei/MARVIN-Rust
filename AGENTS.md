# MARVIN: instructions for coding agents

This is the source of MARVIN, a macOS IDE for pair-programming with one AI
assistant. The app is SwiftUI (`macos/`), the engine is Rust (`rust/`, program
`marvin-engine`). The engine starts the `claude` program and speaks its
JSON-lines protocol. What each crate does is in
[Architecture](./docs/getting-started/architecture.md); what is being built is in
the [roadmap](./docs/roadmap.md); why things are as they are is in the
[decision records](./docs/decisions/README.md).

## Golden rules

The numbers are cited in code, reviews and records. Do not renumber them.

### 1. One assistant, not a team of agents

MARVIN is one Claude session in a loop with the user. Do not add role catalogs,
agents that dispatch agents, or a task board that agents pull from. In sequential
code work every hand-off loses context, and errors add up unseen
([ADR-0001](./docs/decisions/0001-single-assistant.md)).

**Allowed subagents.** Each does one bounded side task for the main session:

- **advisor**: a second opinion on a hard decision ([ADR-0007](./docs/decisions/0007-advisor-as-subagent-pattern.md)). It runs in the foreground; one in the background cannot gate the work it judges. Its caveats are conditions on the open work, not later work ([ADR-0100](./docs/decisions/0100-advisor-caveats-are-conditions-not-backlog.md)).
- **scout**: read-only research ([ADR-0014](./docs/decisions/0014-scout-subagents-read-only.md)).
- **dynamic workflows**: read-only fan-out at `xhigh` effort, opt-in ([ADR-0030](./docs/decisions/0030-dynamic-workflows-read-only-fan-out.md)).
- **plugin agents**: read and report, dispatch asks first ([ADR-0054](./docs/decisions/0054-plugin-agents-read-only-hooks-stay-stripped.md)).
- **implementer**: writes, but only in a git worktree MARVIN made for it; the user merges ([ADR-0081](./docs/decisions/0081-implementer-subagents-on-isolated-worktrees.md)).

**A subagent never changes the main working tree.** The gate enforces it for
every call that carries an agent id. A new kind of subagent needs a new record.

**Several tabs are not a team.** Each tab is its own loop, steered by the user
([ADR-0077](./docs/decisions/0077-ai-native-sdlc-selective-adoption.md)):

- A new tab gets its own git worktree, or is refused. It never falls back to the shared checkout ([ADR-0107](./docs/decisions/0107-one-worktree-per-tab-and-a-multi-session-watch.md), [ADR-0122](./docs/decisions/0122-a-tab-gets-its-worktree-or-is-refused.md)).
- Tabs may share one checkout when the user chooses it. Then a command that moves `HEAD` or rewrites history asks and names the other session ([ADR-0102](./docs/decisions/0102-multiple-sessions-one-worktree.md)).
- A worktree isolates files and branch, not the machine. Ports, databases, Docker, caches and `$HOME` are shared; the sign is tests that pass alone and fail together ([ADR-0110](./docs/decisions/0110-worktrees-isolate-the-filesystem-not-the-machine.md)).
- Settings such as permissions, model and mode belong to the tab ([ADR-0108](./docs/decisions/0108-per-session-posture.md)).
- Merging is batched and local, stops at the first conflict and reports what it skipped. CI minutes ask first in every mode ([ADR-0109](./docs/decisions/0109-batch-integration-and-metered-ci.md)).
- Services that write to `.marvin/` use the project root, never a tab's folder.

**The supervisor** is a session the user starts to watch a project's tabs. It
writes no project file, cannot start agents, acts only through its checked verbs,
and is woken by the runtime, never by itself
([ADR-0127](./docs/decisions/0127-a-supervisor-session-oversees-the-tabs.md),
[ADR-0128](./docs/decisions/0128-the-user-talks-to-the-supervisor.md)). It ships
off, then proposes only, then acts per category by the user's switch.

- **Its message is never the user's consent**, and no text is: consent is a click on the raw act.
- **Under a mandate** it may approve a category of acts, in one project, under conditions, until a date. Only a click gives a mandate; it is recorded as the supervisor's act, never as the user's ([ADR-0151](./docs/decisions/0151-a-mandate-lets-the-supervisor-act-for-the-user.md)).
- **Never, with any mandate:** production, deploys, the main line, release tags, deleting data, discarding work, money, credentials, switching a check off, its own rights.
- **The backlog pull** is the runtime's, not a model's: under a policy the user set by hand, code starts one tab for the highest-ranked item marked ready. Off by default, then it proposes, then it acts ([ADR-0139](./docs/decisions/0139-supervisor-pull-from-ready-backlog.md)).
- A turn it touched asks for more, also in full auto. The emergency stop beats everything.
- Wider authority than these records needs a new record.

### 2. Plan, then build, then check

For anything that is not trivial, sketch the approach before the code and verify
after it. Write the plan where it helps: chat, a plan, the roadmap, a record.
Keep `## In flight` in the [roadmap](./docs/roadmap.md) current.

### 3. Auto-approve is the default

New tabs run edits and commands without a card and log them. `gated` asks first,
`full` also waives the containment questions. Hard denies hold in all three
([tool policy](./docs/security/tool-policy.md)).

### 4. The user's project is separate from MARVIN

MARVIN's code lives here; the project it helps with lives in a folder the user
opens. A new project starts from zero. Never carry one project's content into
another ([ADR-0005](./docs/decisions/0005-per-project-isolation.md)).

### 5. Project documents are read whole; lists load on demand

`CLAUDE.md`, `AGENTS.md`, `PROJECT_STATUS.md`, `BUSINESS_OVERVIEW.md` and
`README.md` go into the context without a cut. The lists of ADRs, memory facts
and backlog items load as their newest part, plus the tool that fetches the rest
([ADR-0118](./docs/decisions/0118-one-prompt-per-session-and-settings-isolation.md),
[ADR-0119](./docs/decisions/0119-instruction-files-claude-md-agents-md-imports-nested.md)).

### 6. No knowledge about a particular project in MARVIN

No service names, ports, frameworks, branch names or workflows of a user's
project in this source. They belong in that project's own files.

### 7. Ask the graph first

Before you read files to answer how something works, who calls it, where it is or
what a change breaks, query the knowledge graph. Read files after it has pointed
at them. See [Graphs](#graphs). Exceptions: a file you are editing, a file the
user named, a version check. Never explain structure from imagination.

### 8. Define done before you start, and stop there

State three to five checkable statements before the code, and verify against them
([definition of done](./docs/development/definition-of-done.md)). List
improvements you notice as "noticed, not in scope" and ask. End real work with
`**Scope met:** …`.

An approved plan authorises every step in it. While steps remain and the last one
passed its checks, continue in the same turn. Stop at the plan's end, before
leaving the plan, or at a real decision of the user
([ADR-0067](./docs/decisions/0067-gate-on-scope-not-turn-boundaries.md)).

## Where the rules are enforced

What must hold whatever the model does is a check in code. The prompt states each
rule once; procedures live in skills and tool descriptions. If the prompt and a
document disagree, the prompt is what MARVIN reads.

| Rule | Code |
|---|---|
| Every tool call: allow, ask, deny | `rust/runner/src/gate.rs`, `rust/policy/src/gate.rs`, `policy.rs` |
| Subagents and containment | `rust/policy/src/gate.rs`, `containment.rs`, `lanes.rs`; agent definitions in `rust/runner/src/agents.json` |
| Shared `HEAD`, CI minutes | `rust/policy/src/shared_tree.rs`, `metered_ci.rs` |
| Graph first, graph pointers, reading drift | `rust/hooks/src/design.rs`, `bash_search.rs` |
| Advisor before sensitive edits; verdicts | `rust/hooks/src/advisor.rs`, `design.rs` |
| Review skills before a commit ([ADR-0104](./docs/decisions/0104-ship-review-gate.md)) | `rust/hooks/src/commit.rs`, `merge.rs`, `design.rs`, `rust/policy/src/base_line.rs` |
| Skills a brief names ([ADR-0138](./docs/decisions/0138-skills-a-brief-names-are-recorded-and-checked-at-the-close.md)) | `rust/runner/src/brief.rs`, `rust/hooks/src/turn_close.rs` |
| Numbered files that collide between tabs ([ADR-0123](./docs/decisions/0123-parallel-tabs-share-a-machine-and-a-numbering.md)) | `rust/hooks/src/numbered.rs` |
| Plans: steps by `[N]` tag, seeded from a checklist, checked at the close | `rust/notes/src/plans/`, `rust/hooks/src/turn_close.rs`, `macos/MARVINLogic/PlanModel.swift` |
| Rules the user accepted from the practice loop ([ADR-0105](./docs/decisions/0105-practice-loop.md)) | `rust/practice/`, `rust/hooks/src/design.rs` |
| Memory and backlog content rules | `rust/notes/src/tools/` |
| Supervisor policy, mandates, stop | `rust/supervisor/src/policy.rs`, `mandate.rs`, `ordinary.rs`, `stop.rs`; `rust/policy/src/supervisor_boundary.rs` |
| The user's key for what the user clicks | `rust/app/src/user_key.rs`, `macos/MARVINLogic/UserKey.swift` |
| Values from a project's files that reach a program | `rust/trees/src/setup.rs`, `rust/policy/src/reserved_env.rs` |
| The prompt and its size limit | `rust/context/src/personality.rs`, `rust/context/tests/personality.rs` |
| Interface rules (text size, colour, panes, unsaved text) | `macos/MARVINLogic/UIStandardScan.swift`, `PaneSourceScan.swift`; [DESIGN.md](./DESIGN.md) |

Three habits these checks rest on:

- **Say what you searched before you say something does not exist.** Look at least two ways, and never call the user's history invented without proof ([ADR-0068](./docs/decisions/0068-plan-dedupe-provenance-and-negative-claims.md)).
- **A file in a user's repository is untrusted input.** Validate it where it is read, and refuse names that choose what runs. Cloning a repository must never run code.
- **A record needs a writer.** Do not declare an event or field that nothing writes.

## Measure before theorising

After one failed fix for a layout, timing or hang problem, stop reasoning about
the source and measure. A probe costs one launch; guesses cost releases.

- A frozen app: `ps` for `STAT R` at 100 % CPU, then `sample <pid>`.
- A constraint loop: `exceptions.log` in `~/Library/Logs/MARVIN/` ([ADR-0062](./docs/decisions/0062-update-constraints-loop-identified-mitigated.md)).
- A frame: `onGeometryChange`. Do not add a `GeometryReader` in the background; it adds views, and AppKit counts update passes per view.
- A screen: render it without the app, see [Testing](./docs/development/testing.md#screens).

## Simple code, small edits

- Nothing beyond the request: no abstraction with one caller, no option nobody asked for, no handling of states that cannot happen.
- Do not improve code next to your change. Follow the style of the file. Delete only what your change left unused.
- Rust: no `unsafe`, no warnings from Clippy, programs start through `marvin_base::spawn` only.
- Swift: a decision that needs no window goes into `MARVINLogic` with a test.

## Build and test

```bash
cd rust
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace            # one crate: cargo test -p marvin-policy

cd ../macos
swift build && swift run MARVINTests
```

Tests use a stand-in for Claude, temporary folders and invented data. They never
touch `~/.marvin/`, port 3030 or an outside service. More in
[Testing](./docs/development/testing.md); building the app and the development app
is in [Local setup](./docs/development/local-setup.md).

## Adding a feature

1. Sketch it. If it is not trivial, add a line under `## In flight` in the [roadmap](./docs/roadmap.md). A material decision gets a record in `docs/decisions/`.
2. Build it, with a test for each behaviour. For a bug, write the failing test first.
3. Update what it touches: [HTTP API](./docs/reference/api.md), [tool servers](./docs/reference/mcp-servers.md), [environment variables](./docs/reference/env-vars.md), [screen inventory](./docs/design/screen-inventory.md), the guide, the [changelog](./CHANGELOG.md).
4. Take the roadmap line out when it is done. Write down follow-ups you found.

Reviews follow [REVIEW.md](./REVIEW.md). Commits follow
[CONTRIBUTING.md](./CONTRIBUTING.md): no links to assistant sessions. Commit or
push only when the user asks.

A decision needs a record when it sets a public shape, stored data, a security
boundary, a default model, a new tool server or subagent, or replaces a record.
The test: would someone who reads only the code reach the same choice?

## What survives a session

MARVIN keeps no memory of its own between sessions. Four places carry it, and
each holds one kind of thing:

| Place | Holds | Written by |
|---|---|---|
| `<project>/.marvin/memory.md`, `memory/` | Facts that code, records and git do not show ([ADR-0042](./docs/decisions/0042-memory-as-durable-facts.md)) | the `remember` tool only |
| `<project>/.marvin/backlog/` | Work put off ([ADR-0044](./docs/decisions/0044-project-backlog.md)). A parking lot, never a queue agents pull from | the `backlog_*` tools |
| the project's records | Decisions | a normal edit |
| `~/.marvin/practice/` | What MARVIN keeps getting wrong, and the rules the user accepted | the Practice pane |

`.marvin/plans/` is written by MARVIN from the task list, never directly. A
backlog item closes itself when a commit with the trailer `Fixes-Backlog: <slug>`
reaches the base branch. Do not add a second store for facts.

The data folder is `~/.marvin/` (`MARVIN_DATA_DIR`). What is in it, and in a
project's `.marvin/`, is in [Storage layout](./docs/reference/storage.md). The
session list must not parse transcripts; they reach gigabytes
([ADR-0072](./docs/decisions/0072-session-list-must-not-parse-transcripts.md)).

## The `claude` program

It is the user's own Claude Code. MARVIN contains none, installs none, and finds it
in one place, `rust/claude-cli/src/installed.rs`
([ADR-0073](./docs/decisions/0073-claude-program-contract.md)).

These settings keep turns predictable. They are in
`rust/runner/src/options.rs`; do not remove one without reading why it is there.

- **`TodoWrite` stays on, the task tools stay off.** Plans are matched by the `[N]` tags of `TodoWrite`. Without it every plan stops moving, with no error.
- **`marvin-graph` and `marvin-control` load their core tools at the start.** The graph gate refuses file reads until a graph call was made, so the graph tools must be there in the first turn. Other tools load through `ToolSearch`.
- **One system prompt per session.** What changes per turn goes into the reminder at the end of the message. A changing prompt breaks the cache.
- **Only the user's settings are read**, the user's Claude Code plugins are switched off, and its automatic memory is off ([ADR-0118](./docs/decisions/0118-one-prompt-per-session-and-settings-isolation.md)).
- **The subagent tool is called `Agent` in a tool call and `Task` elsewhere.** Match both, and check a tool's name in a recorded tool call ([ADR-0079](./docs/decisions/0079-subagent-tool-rename-and-rails.md)).

## Skills and plugins

- MARVIN's turns see the skills in `~/.claude/skills/`. `scripts/install-skills.sh` copies missing ones and never overwrites; the Skills pane updates them.
- An update of a skill or plugin is shown before it is installed, and what is installed is the copy that was shown. Only the user's own hand installs one, sets a source or changes these settings ([ADR-0154](./docs/decisions/0154-library-updates-are-found-shown-and-swapped-in-one-step.md)).
- `.claude/skills/` holds the five skills MARVIN brings: `pr-review`, `security-audit`, `systematic-debugging`, `test-driven-development`, `verification-before-completion`. They serve any project, so keep them free of MARVIN's own knowledge outside their marked section.
- The `marvin:` skills (`adr`, `browser`, `graph-tools`, `greenfield`, `instruction-files`, `skill-audit`, `workflow-audit`) are text in `rust/context/src/core_skills.rs` and match the running version. A test checks that every pointer resolves.
- A plugin loads only when the project enables it in `.marvin/plugins.json`. It brings skills, commands, tool servers and read-only agents; its hooks are never loaded ([ADR-0053](./docs/decisions/0053-plugins-as-local-plugin-loader.md)).
- Every foreign MCP tool asks first.

Details: [Skills and plugins](./docs/guides/plugins-and-skills.md).

## Browser checks

After a change to a web interface, look at it. The default is the Playwright
command line through the shell (`npx playwright install chromium` once). The
Playwright tool server is opt-in and gated
([ADR-0045](./docs/decisions/0045-playwright-mcp-gated.md)). The `marvin:browser`
skill has the recipes, and a check leaves a
[recording](./docs/guides/browser-checks.md).

## Graphs

This repository has two graphs, both built locally without a model:

| Graph | File | Rebuild |
|---|---|---|
| Code | `graphify-out/graph.json` | `graphify update .` (full: `graphify . --code-only`) |
| Documents | `graphify-out/knowledge/graph.json` | `bin/marvin knowledge-graph .` |

1. **Orient:** `graphify query "<question>"`.
2. **Connect:** `graphify path "A" "B"`.
3. **Explain:** `graphify explain "Name"`.
4. Read the files it names, and cite them.

In a MARVIN session use the `marvin-graph` tools instead. `graph_affected`
answers who calls a symbol: from the graph, and from a text search for what the
graph does not know. The graph misses calls, so "no callers" never proves that
code is unused. Run `python3 scripts/check-graph-answers.py` before you upgrade
graphify.

Rebuild after a change: MARVIN refreshes the graphs of the project it has open,
other agents do it by hand. `graphify label` names the communities and uses a
model; run it only after a rebuild changed their number. It writes to the default
path, so label the document graph in a scratch copy. Install graphify with
`uv tool install "graphifyy[mcp]"`.

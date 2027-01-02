# MARVIN: technical reference

*What MARVIN does and where the code for it is. The [white paper](./WHITEPAPER.md)
explains why. This page gives the outline of each part and links to the page
that has the details. If it disagrees with the code, the code is right.*

## 1. The parts

A SwiftUI app (`macos/`) talks over localhost to an engine, `marvin-engine`
(`rust/`). For each turn the engine starts the `claude` program of the Claude Code
that the user installed, and speaks its JSON-lines protocol. The engine decides about every tool
call, and it serves files, git, sessions and settings to the app.

[Architecture](../getting-started/architecture.md) has the diagrams, the crates
and [one message from start to end](../getting-started/architecture.md#one-message-from-the-chat-to-the-finished-turn).

## 2. A turn

**Modes.** Each tab is in one of three modes.

| Mode | What the assistant may do |
|---|---|
| Ask | Read and answer. Edits, and commands that are not proven to only read, are refused. |
| Plan | Read and present a numbered plan for approval. The same calls are refused. |
| Agent | Do the work, within the tab's permissions. |

**What the program is started with** (`rust/runner/src/options.rs`):

- MARVIN's prompt and the project's context, as one text that stays the same for the whole session.
- Settings from the user level only. Claude Code plugins the user enabled there are switched off for the turn, and so is Claude Code's own memory.
- `TodoWrite` as the task list, because the plan is kept from it.
- MARVIN's MCP servers, its subagents and its hooks.
- Subagents at most two levels deep and eight at a time, unless the engine's environment says otherwise.

**What changes from turn to turn**, such as the mode, the tree and the active
plan, travels as a reminder with the message, not in the prompt.

**Questions.** A multiple-choice question from the assistant is a card in the
chat. It has no time limit. A message sent while a turn runs is kept and
delivered; it is never dropped.

**History.** Every turn is appended to a transcript as it happens. A session can
be reopened, resumed after an interruption, or taken back to an earlier message.
See [Sessions](../operations/sessions.md).

## 3. The plan

A plan the user approves is written to `.marvin/plans/` in the project. The
assistant marks its progress with `TodoWrite`, and the engine and the app carry
those marks to the plan by the step's tag, `[1]` or `[1.2]`. A mark that matches
no step is not guessed.

- The file is written by MARVIN. The assistant cannot edit it directly.
- A message that contains numbered steps or a definition of done becomes a plan at once, before the assistant's first tool call.
- A sub-step that is dropped when its step closes is marked as superseded, not as done.

Code: `rust/notes/src/plans/`, `macos/MARVINLogic/`.
Decisions: [ADR-0046](../decisions/0046-plan-as-durable-spine.md),
[ADR-0116](../decisions/0116-the-spine-has-two-writers.md).

## 4. Permissions

Each tool call is classified as allow, ask or refuse before it runs. The tab's
setting, `gated`, `auto` or `full`, decides how much is asked. Some calls are
refused in all three. In `gated`, an ordinary card that nobody answers counts as a
refusal after five minutes. Cards that `auto` raises too wait without a limit.

Subagents have a stricter rule: they cannot change the main working tree. An
implementer writes only in the worktree made for it, and the graph extractor only
under `graphify-out/`.

Details: [tool permission policy](../security/tool-policy.md),
[confirm gate](../concepts/confirm-gate.md),
[command sandbox](../security/command-sandbox.md). Code: `rust/policy/`.

### Direct actions by the user

Saving a file in the editor and using source control do not go through the
assistant's gate, because the user does them. They have checks of their own: the
path must lie inside the project, some paths are protected, and an action
that can lose work needs a confirmation that is valid once and for one minute. The routes are in the
[API reference](../reference/api.md#files-write-channel).

## 5. Working rules

Besides safety, the engine checks how the work is done, at three moments.

```mermaid
flowchart LR
  call["A tool call"] --> r1["Graph first<br/>Advisor before a sensitive edit<br/>Start skills first"]
  commit["git commit"] --> r2["Review ran<br/>Plan is current<br/>No duplicate file number"]
  stop["End of the turn"] --> r3["Scope stated as met<br/>No open steps<br/>Named skills ran"]
  r1 --> out{"Met?"}
  r2 --> out
  r3 --> out
  out -->|yes| go["Continue"]
  out -->|no| back["Refused or reminded,<br/>with what to do"]
```

- **The gates are rules the user chooses:** MARVIN's, their own, or none. Each stops or reminds; the user can change that, the message, or switch it off in the Practice pane. The list is in [What MARVIN's rules are](../guides/practice.md#what-marvins-rules-are). The permission gate is not among them and is always on.
- **Eight rules stop every time,** because MARVIN can see that they were met. When one cannot be met, for example without a code graph or a skill, the call runs and that is counted, so that a rule cannot lock a turn up. The other stops give way after one or two refusals. The user can let the eight give way too. A project can switch this off for the skills a tab is told to run (`strict` in `.marvin/skills.json`).
- **Long command output is cut** to its beginning and end before the assistant sees it. The full text goes to a file it can read.
- `MARVIN_DESIGN_HOOKS` sets all of them to `enforce`, `measure` or `off`.

Code: `rust/hooks/`. Decision:
[ADR-0104](../decisions/0104-ship-review-gate.md).

## 6. Review and undo

**Review.** Before the first change of a turn the engine takes a snapshot of the
tree, stored as git objects outside the user's branches. The Review Changes
window compares against it. The user accepts or rejects a hunk, a file or
everything, or comments on lines and sends the comments back.

**Rewind.** Each interval between two messages has its own snapshot, under
`refs/marvin/rewind/`. A tab can be taken back to a message: the conversation,
the files or both. The last 50 intervals are kept.

Code: `rust/trees/`. Decision:
[ADR-0034](../decisions/0034-agent-change-review-checkpoints.md).

## 7. Context

| Loaded at the start of a session | Loaded when needed |
|---|---|
| MARVIN's prompt | MARVIN's own skills, such as how to write a decision record |
| `CLAUDE.md` and `AGENTS.md`, with their imports | Instruction files of a subfolder, when work reaches it |
| `PROJECT_STATUS.md`, `BUSINESS_OVERVIEW.md` and `README.md`, whole | |
| The newest part of the lists of decisions, facts and open work | The rest of those lists, through a tool |

A test limits the size of MARVIN's own prompt. The status bar shows how full the
context is. Code: `rust/context/`. Decision:
[ADR-0118](../decisions/0118-one-prompt-per-session-and-settings-isolation.md).

## 8. Knowledge of the code

**Graphs.** Graphify builds one graph of the code and one of the documents, from
syntax and without a model. The assistant must query a graph before its first
search of the source. The graph is refreshed after a turn, one
refresh at a time on the whole Mac by default, and not when memory is short. A tab with its
own worktree has its own code graph.

`graph_affected` answers who calls a symbol. `graph_change_impact` does the same
for a whole branch. The graph does not know every call, so the engine also
searches the text of the source files and lists what only the text shows as not
confirmed. No answer says that a symbol is unused.

**Language servers.** For exact definitions, references and types the engine can
start servers that are installed on the Mac: sourcekit-lsp,
typescript-language-server, pyright, gopls, rust-analyzer and clangd. At most
four run at once, and one stops after ten idle minutes.

Details: [Graphify](../concepts/graphify-integration.md),
[code navigation](../guides/code-navigation.md),
[the graph tools](../reference/mcp-servers.md#marvin-graph). Code: `rust/graph/`.

## 9. Tabs and worktrees

The first message of a tab creates a git worktree and a branch for it. If that
fails, the tab is refused; it does not fall back to the main checkout. A tab uses
the shared checkout only when the user chose that.

- **Its own settings:** permissions, model, effort and personality belong to the tab.
- **Its own ports:** ten per tab, from the range 20,000 to 26,999.
- **State from git:** whether a branch is empty, ready or merged is read from git each time, because the user may merge outside MARVIN.
- **Integration is local.** A trial merge says whether a branch would conflict. Nothing is pushed.
- **Nothing with work in it is removed** without the user's choice. A discarded branch stays reachable under `refs/marvin/archive/`.

Details: [Tabs and sessions](../guides/tabs-and-sessions.md),
[Worktrees](../guides/worktrees.md). Code: `rust/trees/`. Decisions:
[ADR-0107](../decisions/0107-one-worktree-per-tab-and-a-multi-session-watch.md),
[ADR-0122](../decisions/0122-a-tab-gets-its-worktree-or-is-refused.md).

## 10. What is kept between sessions

| Kind | Where | Written by |
|---|---|---|
| Facts | `.marvin/memory/` | the `remember` tool |
| Work for later | `.marvin/backlog/` | the `backlog_*` tools and the Backlog pane |
| Plans | `.marvin/plans/` | MARVIN, from the plan and its progress |
| Decisions | `docs/decisions/` in the project | the assistant, as ordinary files |
| Rules about how MARVIN works | `~/.marvin/practice/` | the user, in the Practice pane |

The tools check what they are given: a fact has a length limit, and a status
report is refused as a fact and as a backlog item. Direct edits of the memory and
plan files by the assistant are refused.

Details: [Memory and decision records](../concepts/memory-and-adrs.md),
[Backlog](../guides/backlog.md), [Practice](../guides/practice.md),
[storage layout](../reference/storage.md). Code: `rust/notes/`, `rust/practice/`.

## 11. Subagents

| Agent | Purpose | May write |
|---|---|---|
| `advisor` | A second opinion on a plan or a hard decision. The turn waits for it. | no |
| `scout` | Broad research in the background | no |
| `graph-extractor` | Builds the detailed graph when the user asks for it | graph output only |
| `implementer` | One bounded task | only in its own worktree |
| Agents from plugins | What the plugin says; starting one asks first in `gated` | no |

The advisor and the other roles can use another model than the tab. See
[Executor and advisor](../concepts/advisor-strategy.md) and
[Single assistant](../concepts/single-assistant.md). Definitions:
`rust/runner/src/agents.json`.

## 12. The supervisor

An optional session over a project's tabs. It has no tool that writes files; it
acts through the tools of `marvin-supervise`, and each of them checks the policy
first. The user sets what it may do for each tab, and each category starts in
shadow, where it only proposes. Everything it does is written to a ledger, and an
auditor that it does not control reads that ledger for the user.

[Who decides what](../guides/supervisor.md#who-decides-what) lists what it may do
alone, with a mandate and never. The [plan](../plans/supervisor-mandate.md) says
what is built and what is not. Code: `rust/supervisor/`. Decisions:
[ADR-0127](../decisions/0127-a-supervisor-session-oversees-the-tabs.md),
[ADR-0128](../decisions/0128-the-user-talks-to-the-supervisor.md).

## 13. Skills and plugins

Skills come from `~/.claude/skills/`, from the project and from MARVIN itself. A
project can limit which are active. A `Skills:` line in the first message of a tab
is recorded, and the turn cannot close as done while a named skill has not run or
has not been declined with a reason.

Plugins are read from Claude Code's own registry and load only in projects that
list them in `.marvin/plugins.json`. Skills, commands, MCP servers and read-only
agents are used; hooks are not. MCP tools from plugins ask first in `gated`.

Details: [Skills and plugins](../guides/plugins-and-skills.md). Code:
`rust/settings/`. Decisions: [ADR-0053](../decisions/0053-plugins-as-local-plugin-loader.md),
[ADR-0138](../decisions/0138-skills-a-brief-names-are-recorded-and-checked-at-the-close.md).

## 14. Models and sign-in

A turn uses the first credential that exists: the one set in Settings, an
explicit choice of the host's login, `ANTHROPIC_API_KEY`, and then the login of
Claude Code on this Mac. OpenRouter works through a proxy in the engine. The model
list comes from the provider and is kept for ten minutes; a slow list does not
hold up a turn.

Details: [Credentials](../security/credentials.md),
[cost tracking](../operations/cost-tracking.md).

## 15. Work after a turn

A turn that ends cannot come back by itself. Two tools start a real new turn
later: a background job, when its command finishes, and a wake-up, after a set
time. Commands that hide a process from MARVIN are refused. If the assistant
promises to check something later and set neither, the engine sets a wake-up.

Limits and how to stop them: [Background jobs and wake-ups](../guides/background-work.md).
Code: `rust/followups/`.

## 16. The app

- **Resilience.** The app checks the engine's health and restarts it if it stops, with growing pauses and a limit. A turn does not depend on the window: the transcript has every event, and the app catches up.
- **Interface rules.** Colours, type, spacing and wording are in [DESIGN.md](../../DESIGN.md), the panes on the left in the [pane standard](../design/pane-standard.md). Each screen has a preview from invented data; see the [screen inventory](../design/screen-inventory.md).
- **Large transcripts and layout.** Rows are lazy and history loads from the end. AppKit stops a window whose layout does not settle, so a change to layout is measured, not argued; see "Measure before theorising" in [AGENTS.md](../../AGENTS.md).

## 17. Interfaces

- [HTTP API](../reference/api.md): what the app uses, on localhost only.
- [MCP servers](../reference/mcp-servers.md): the tools the engine gives the assistant.
- [Environment variables](../reference/env-vars.md).
- [Files on disk](../reference/storage.md).

## 18. Limits

- **The gate is not a sandbox.** It reads what a call says. A script that was allowed to run does what it does.
- **Localhost is not authentication.** Another program of the same user can call the engine. The supervisor's routes need a token, and the [guide](../guides/supervisor.md#the-token-and-what-it-does-not-protect-against) says what that is worth. Some routes, such as sign-in settings and installing skills, accept only the app itself.
- **A worktree separates files, not the machine.** Databases, containers and global caches are shared by all tabs.
- **The protocol of the `claude` program is not a public contract.** An update of Claude Code can change it. MARVIN refuses versions older than the one it was tested with, and cannot vouch for newer ones ([ADR-0073](../decisions/0073-claude-program-contract.md)).
- **One user, one Mac.** Apple Silicon and macOS 14 or later.

What MARVIN does not aim to be is in the
[white paper](./WHITEPAPER.md#10-what-marvin-is-not).

## 19. Building and testing

[Local setup](../development/local-setup.md),
[testing](../development/testing.md),
[workspace layout](../development/workspace.md) and
[CONTRIBUTING.md](../../CONTRIBUTING.md).

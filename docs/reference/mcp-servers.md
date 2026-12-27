# MCP servers

MARVIN mounts its own MCP servers in the sidecar process. Tool calls appear in the chat as `mcp__<server>__<tool>`.

| Server | Tools | Loaded in turn 1 | Source |
|---|---|---|---|
| `marvin-graph` | 18 | 6 (the rest deferred) | [`mcp-server.ts`](../../sidecar/packages/graphify-bridge/src/mcp-server.ts) |
| `marvin-control` | 11 | 4 (the rest deferred) | [`wakeup-tools.ts`](../../sidecar/packages/runtime/src/wakeup-tools.ts) |
| `marvin-memory` | 2 | none | [`memory-mcp.ts`](../../sidecar/packages/runtime/src/memory-mcp.ts) |
| `marvin-backlog` | 6 | none | [`backlog-mcp.ts`](../../sidecar/packages/runtime/src/backlog-mcp.ts) |
| `marvin-obsidian` | 2 | none | [`obsidian-mcp.ts`](../../sidecar/packages/runtime/src/obsidian-mcp.ts) |
| `marvin-supervise` | 22 | all, supervisor session only | [`supervisor-mcp.ts`](../../sidecar/packages/runtime/src/supervisor-mcp.ts) |

A deferred tool is listed by name and fetched with `ToolSearch` when needed. The first five servers are mounted by [`sdk-runner.ts`](../../sidecar/packages/runtime/src/sdk-runner.ts). Their calls run without a confirm, except `obsidian_init`. See [Tool policy](../security/tool-policy.md).

## `marvin-graph`

Queries the project's knowledge graph in `graphify-out/`. In a tab with its own worktree, code queries use that worktree's graph when it exists. Most query tools take `scope`: `code` (default), `knowledge` (docs, ADRs, memory) or `all`.

Loaded in turn 1:

| Tool | Arguments | What it does |
|---|---|---|
| `graph_search` | `query`, `limit?`, `scope?` | Finds nodes by label. |
| `graph_query` | `question`, `budget?`, `dfs?`, `context?`, `seed?`, `scope?` | Asks an architecture question through the graphify CLI. |
| `graph_lookup` | `kind`, `target`, `depth?` | Short `file:line` lookups: definition, callers, callees, call chain. |
| `graph_neighbors` | `node`, `limit?`, `scope?` | Direct relations of a node. Edges are undirected: do not read call direction from them. |
| `graph_affected` | `symbol`, `depth?`, `limit?` | Who calls a symbol, with file and line. |
| `graph_change_impact` | `files?`, `base?`, `limit?` | Blast radius of a branch or diff. |

Deferred:

| Tool | What it does |
|---|---|
| `graph_summary` | Counts, most-connected nodes and largest communities. |
| `graph_path` | Shortest path between two nodes. `relations` restricts which edges it follows. |
| `graph_community` | Members of one community. |
| `graph_explain` | One node and its neighbourhood. |
| `graph_god_nodes` | The most-connected symbols. |
| `graph_cycles` | File-level import cycles. |
| `graph_save_result` | Saves a question and answer with an outcome: `useful`, `dead_end` or `corrected`. |
| `graph_reflect` | Turns saved outcomes into `graphify-out/reflections/LESSONS.md`. |
| `graph_diagnose` | Health check of the code graph. |
| `graph_index_schema` | Adds a live PostgreSQL schema to the graph. It reads the connection string from an environment variable. |
| `graph_export_callflow` | Writes a Mermaid call-flow HTML page under `graphify-out/`. |
| `graph_benchmark` | Token cost of graph queries against reading the whole code base. |

The server is created anew for every turn, so it sees graph updates. Without a graph, build one first (see [Graphify integration](../concepts/graphify-integration.md)).

## `marvin-control`

Mounted when the turn belongs to a session and a project.

Loaded in turn 1:

| Tool | What it does |
|---|---|
| `schedule_wakeup` | Schedules a real follow-up turn. |
| `run_background_job` | Runs a long command and starts a turn when it finishes. |
| `list_background_jobs`, `cancel_background_job` | Lists or stops this session's jobs. |

Deferred:

| Tool | What it does |
|---|---|
| `list_wakeups`, `cancel_wakeup` | Lists or cancels pending wakeups. |
| `worktree_create` | Creates a worktree and branch for one implementer task (ADR-0081). |
| `worktree_list` | Lists worktrees with their state, read from git. |
| `worktree_merge` | Merges one ready branch into the current branch, locally. |
| `worktree_sweep` | Removes empty or already-merged worktrees. |
| `worktree_remove` | Removes a checkout and keeps its branch. |

## `marvin-memory`

| Tool | What it does |
|---|---|
| `remember` | Records a durable fact under `.marvin/memory/` (ADR-0042). |
| `recall` | Searches those facts. |

## `marvin-backlog`

| Tool | What it does |
|---|---|
| `backlog_add` | Parks deferred work in `.marvin/backlog/` (ADR-0044). |
| `backlog_list` | Lists items, open ones by default. |
| `backlog_claim` | Marks an item as being worked on by this tab. |
| `backlog_resolve` | Keeps, dismisses or closes an item. |
| `backlog_update` | Edits an item's fields. |
| `backlog_groom` | Reports items that look wrong, such as near-duplicates. |

## `marvin-obsidian`

| Tool | What it does |
|---|---|
| `obsidian_status` | Says whether the project is an Obsidian vault. Read-only. |
| `obsidian_init` | Creates or refreshes the vault. It writes `.obsidian/` into the project, so it asks first. |

## `marvin-supervise` (the supervisor session only)

The supervisor's only acting surface ([ADR-0127](../decisions/0127-a-supervisor-session-oversees-the-tabs.md)). Built by [`supervisor-mcp.ts`](../../sidecar/packages/runtime/src/supervisor-mcp.ts) and mounted by [`supervisor-dispatch.ts`](../../sidecar/packages/runtime/src/supervisor-dispatch.ts) in the supervisor's own SDK session — **never** in an executor turn: `sdk-runner.ts` does not register it, and `mcpToolPolicy` denies `mcp__marvin-supervise__*` in every turn it classifies. Inside the supervisor session it is admitted only when the SDK reports the in-process server (`mcpServer.source === "sdk"`, ADR-0117). `alwaysLoad: true`, because the supervisor's closed tool set has no `ToolSearch`.

Tools. In shadow mode nothing is performed. From milestone 4 a verb **performs** once the user switches its category to autonomous (`POST /api/supervisor` `autonomy`): `answer` (questions), `send` and `cancel` (nudges), `set_posture` (posture, narrowing only), and from milestone 5 `confirm` (confirms — the gated strategy's ordinary card only, in an `answer-confirms` tab). Every **escalation** becomes an item in the user's inbox (`GET /api/supervisor/inbox`) that shows the raw act — tool, input, digest, a server-built summary — with the supervisor's recommendation beside it; the line and the item name each other (`inboxItemId` / `ledgerId`). The performing services are injected (`VerbDeps.perform`), so `supervisor-mcp.ts` still imports nothing that resolves a confirm, starts a turn or changes a posture. An act's ledger line is named before it is performed, so the transcript can cite it; a perform that fails is ledgered as a refusal.

| Tool | What it does |
|---|---|
| `sessions` | The tabs the user delegated, with their pending questions and confirms (each with its raising rule), plan progress and last turn. Supervisor sessions are never listed. From milestone 7.2 an open tab the user did not delegate is listed as `{ marvinSessionId, title, delegation: "off" }` and nothing more (ADR-0128 §4), so a reply can say it is not delegated. |
| *grounds* | Milestone 7.1 adds `message:<id>#<quote>` (ADR-0128 §2): the quote (≥ 12 characters, two words) must appear verbatim in a message the **user** wrote; a reply never resolves. **Strong** only in the wake that message started, **weak** in any other. A message arriving mid-wake turns every later act in that wake into an escalation (`reasonCode: "message-hold"`). |
| `read` | One delegated tab's pending question, transcript tail, plan, or the supervisor's ledger for it. Tab content is wrapped as untrusted data. |
| `answer` | An answer to a pending `AskUserQuestion` (chosen labels / "Other" text) with `grounds`, or an `escalate`. Evaluated by the policy (delegation, grounds with provenance, the question heuristic, rate limits, the per-wake breaker, and — milestone 3 — a secret-shaped "Other" text) and ledgered with the target and the proposed labels, for pairing. Autonomous: answered through `answerQuestion` with `answeredBy: "supervisor"` — the transcript records the grounds and ledger id, the tab's model reads each value marked as the supervisor's, and the turn becomes supervisor-touched. A heuristic-flagged, ungrounded or weak-only question is never answered. |
| `set_posture` | Milestone 2. A proposed change to a tab's posture with `grounds`. A narrowing is a proposal; any widening — Plan → Agent included — escalates. Needs `answer-questions` delegation. Autonomous: applied through the posture service as `actor: "supervisor"` (which re-checks the direction against the stored posture). In shadow mode nothing changes. |
| `send` | Milestone 3. A proposed `nudge` or `instruction` to a tab, with `grounds`. Needs `answer-questions`. Refused for a tab the user stopped, one waiting on its own job or wakeup, a shared-checkout tab while another session works there, and secret-shaped text; a third nudge at one plan step without spine progress escalates (counted from the ledger's `planSignature`). Since 2026-12-26 it also refuses text still queued, undelivered, for the same tab (`duplicate-queued`) and, when the tab has been idle over an hour with a transcript over 500 KB, adds a note to its reply (the send still goes). Refused for a tab whose scope is met (`scopeMetAt`, milestone 4). Autonomous: sent through `sendAsSupervisor`. In shadow mode nothing is sent. |
| `cancel` | Milestone 3. A proposed cancel of a tab's running turn, with a `reason` and `grounds`. Needs `answer-questions` and a live turn. Autonomous: the turn is cancelled. In shadow mode nothing is cancelled. |
| `confirm` | Milestone 3. A proposed allow / deny on an ordinary permission confirm, with `grounds`. Needs `answer-confirms`. A confirm in a supervisor-touched turn is refused (only the user answers it, ADR-0127 §5); a containment or money confirm, one whose act is on the §4 list, or one any rule other than `gated` raised, escalates; a question belongs to `answer`. Autonomous (milestone 5): resolved through `resolveConfirm` with `answeredBy: "supervisor"` and the original input — the turn becomes supervisor-touched (`by: "confirm"`). In shadow mode nothing is answered. |
| `worktrees` | Milestone 5. `list` and `preview` (a `git merge-tree` dry run against the current branch) read live. `sweep` is **performed** in shadow too: it reclaims exactly what `worktree_sweep` does — empty or merged, clean, never an open tab's `session` tree — which is not discarding (§4 item 3) and what every tab close already does. `merge`, `merge-all`, `prepare-mr` and `drop` always escalate, with the preview on the item; an open tab's own tree is refused. |
| `close_session` | Milestone 5. A proposed close of a delegated, idle tab — `keep`, `merge` or `discard` — always escalated. A `keep` of a scope-met tab is keyed on its `scopeMetAt`, so it is raised once per close. |
| `review_scope` | Milestone 5. The answer to the scope-met wake (§2 trigger 4): `ready` proposes closing the tab with its branch kept; `missing` proposes sending the tab what is missing. Both escalate — reopening scope is the user's (§4 item 6). Refused for a tab with no scope-met claim. Since 2026-12-26 a `ready` is also refused (`facts-contradict`) when the runtime reads that the brief's skills never ran, the tab's tree has uncommitted changes, or its branch has no commit; a `ready` card shows what the runtime read beside the claim. |
| `new_session` | Milestone 5 (§4 item 7). Proposes ONE tab, only on a user request: `requestId` must be the id of a message the user wrote to the supervisor (`POST /api/supervisor/message`), unused by another open or opened proposal. A `tree` other than `worktree` is refused. The item shows the first message, the base ref and sha, the posture and which dimensions are wider than the user's latest tab; the verb never opens a tab. Milestone 7.3: the tab is followed for the user — `follow: "merge-ready"` only when they asked for the merge too (otherwise `scope-met`) — and the item carries the delegation it gets on the accept (`answer-questions`, lowerable on the card). For a `merge-ready` follow, `review_scope` `ready` also raises the `worktrees merge` card for the tab's branch with the follow's origin; for `scope-met` it ends the follow. |
| `reply` | Milestone 5. The supervisor's answer in its conversation with the user. Authorises nothing; a secret-shaped reply is refused. From milestone 7.1 (ADR-0128 §5) it exists only in a wake a user message started: anywhere else it is refused (`reasonCode: "no-conversation"`) and nothing reaches the conversation. A reply is ledgered (`kind: "message"`, `verb: "reply"`) and stored with its `wakeId` and `origin`. Milestone 7.2: `items` (≤ 10) names the inbox items this wake raised for the user's request; the server keeps only those whose `origin` is this wake's messages, and each renders under the reply as the card the user clicks. Since 2026-10-31 the server also attaches every open item this wake raised, under the same filter, whether or not the model lists it — the model's `items` only add to them. In a message wake, `answer`, `send` and `confirm` on a tab above its delegation (at `observe` or higher) escalate as `delegation-observe` instead of refusing, and any act verb whose category is in shadow escalates as `shadow` instead of proposing. Milestone 7.3 (ADR-0128 §5): in a wake one of a followed tab's existing triggers started, `reply` with `followId` is that follow's **report** (`kind: "report"`, ledgered `verb: "report"` with `origin: { kind: "follow", followId }`); its `items` keep only those with that follow's origin. `refs` (≤ 10, `{ kind: tab \| ledger \| item, id }`) are resolved by the server and dropped when they do not resolve. Milestone 7.4: the Supervisor workspace renders the reply's text with every link removed (a URL stays inert text), each `items` id as the inbox card itself, and each resolved `ref` as the reply's only links; the verb is unchanged. |
| `follow` | Milestone 7.3 (ADR-0128 §5). `{ marvinSessionId, until: scope-met \| merge-ready, grounds }` — a record, not authority. Needs a `message:` ground to a user message from the last 24 hours, a tab delegated at `observe` or higher, and room under the per-project cap of 5 (at the cap it is refused, listing the open follows). A tab has one open follow; asking again updates `until`. Adds no wake trigger and no read authority. |
| `unfollow` | Milestone 7.3. `{ marvinSessionId }` — ends the tab's open follow; no more reports on it. |
| `propose_queue` | Proposes a list of briefs the user approves once. The runtime opens each as a slot frees; the supervisor never opens one and cannot reorder them. |
| `propose_guard` | Proposes a shell command the runtime runs before each queued tab opens; a non-zero exit holds the queue. Only the user's click sets it. |
| `lower_cap`, `restore_cap` | Lowers the project's open-tab cap during a resource alarm, then restores it. It can never raise the cap. |
| `hold_queue_entry` | Holds one approved queue entry, with a reason. Only the user releases it. |
| `hold_merge`, `release_merge` | Holds a finished branch out of the user's standing merge, or undoes the supervisor's own hold. |
| `post_notice` | Posts a short project notice that tabs carry in their next turns. It is never consent. Text naming a human-only act becomes a card instead. |

Executor turns never hold this server, so `personality.ts` does not mention it. The supervisor's prompt is `supervisor-prompt.ts`.

## Browser automation

The default is the Playwright CLI through `Bash`, not an MCP server.

**Opt-in Playwright MCP (ADR-0045).** An external stdio server (`npx @playwright/mcp@latest`) that adds `mcp__playwright__browser_*` tools. It is off by default. Turn it on in Settings. Unlike MARVIN's own servers it is gated: observation runs, interaction and navigation ask first, `browser_run_code_unsafe` is denied, and subagents get the observation tools only.

One-time setup:

```bash
npx playwright install chromium
```

## Plugin MCP servers

A plugin enabled for a project can bring its own MCP servers. Every call to them asks first. See ADR-0053.

## Adding a server

1. Add a module in `sidecar/packages/runtime/src/` that builds an in-process server.
2. Register it in `sdk-runner.ts`, and add its prefix to the trusted list in `sidecar/packages/tools/src/policy.ts` if its calls should run without a confirm.
3. Keep its tools deferred unless the first turn needs them.
4. Document the tools here, and write an ADR if the server is material.

## Related

- [Graphify integration](../concepts/graphify-integration.md)
- [Tool policy](../security/tool-policy.md)

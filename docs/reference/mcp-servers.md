# MCP servers

The engine serves its own MCP servers to the `claude` program. Tool calls appear in the chat as `mcp__<server>__<tool>`.

| Server | Tools | Loaded in turn 1 | Source |
|---|---|---|---|
| `marvin-graph` | 8 | 5 (the rest deferred) | [`rust/graph/`](../../rust/graph/src/mcp.rs) |
| `marvin-control` | 11 | 4 (the rest deferred) | [`rust/followups/`](../../rust/followups/src/control.rs) |
| `marvin-memory` | 2 | none | [`rust/notes/`](../../rust/notes/src/tools/memory.rs) |
| `marvin-backlog` | 6 | none | [`rust/notes/`](../../rust/notes/src/tools/backlog.rs) |
| `marvin-obsidian` | 2 | none | [`rust/context/`](../../rust/context/src/obsidian.rs) |
| `marvin-supervise` | 30 | all, supervisor session only | [`rust/supervisor/`](../../rust/supervisor/src/program.rs) |

A deferred tool is listed by name and fetched with `ToolSearch` when needed. Calls to the first five servers run without a confirm, except `obsidian_init`, the command of a background job (judged like `Bash`), and some worktree merges and forced removals. See [Tool policy](../security/tool-policy.md).

## `marvin-graph`

Queries the project's knowledge graph in `graphify-out/`. In a tab with its own worktree, code queries use that worktree's graph when it exists. Most query tools take `scope`: `code` (default), `knowledge` (docs, ADRs, memory) or `all`.

Loaded in turn 1:

| Tool | Arguments | What it does |
|---|---|---|
| `graph_search` | `query`, `limit?`, `scope?` | Finds symbols, files and headings by the words in their names, with file and line. |
| `graph_lookup` | `kind`, `target`, `target2?`, `depth?`, `limit?`, `scope?` | One fact about a symbol or file: `def`, `callers`, `callees`, `chain`, `importers`, `tests`, `outline`, `section`, `implements`, `depends_on` or `neighbors`. Of a Markdown file, `outline` gives the headings and `section` one part, by the heading or line in `target2`. |
| `graph_affected` | `symbol`, `depth?`, `limit?` | Who calls a symbol, with file and line. Lines that only a text search finds are listed apart, as not confirmed. |
| `graph_change_impact` | `files?`, `base?`, `limit?` | Blast radius of a branch or diff: the tests to run, outside callers, references in text, import circles. A long answer shows the most important entries of each list with its full number; `limit` gives more. |
| `graph_query` | `question`, `budget?`, `dfs?`, `context?`, `seed?`, `scope?` | What lies around the symbols of a question, through the graphify command. |

Deferred:

| Tool | What it does |
|---|---|
| `graph_path` | Shortest path between two nodes. `relations` restricts which links it follows. |
| `graph_summary` | Counts, most-connected nodes and largest communities. `show` lists `hubs`, `cycles` or `duplicates`; `community` lists the members of one. |
| `graph_index_schema` | Adds a live PostgreSQL schema to the graph. It reads the connection string from an environment variable. |

A call to `graph_neighbors`, `graph_explain`, `graph_community`, `graph_god_nodes`, `graph_cycles` or `graph_diagnose` is answered by the tool that covers it, with a line that names that tool. These names are not listed. `graph_save_result`, `graph_reflect`, `graph_benchmark` and `graph_export_callflow` answer that they are gone. The `claude` program refuses a tool that is not listed before it reaches the server, so in a session these names give "No such tool available".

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
| `worktree_merge` | Merges one ready branch into the current branch, locally. A branch that this tab's own implementers did not write asks the user first, in every strategy. |
| `worktree_sweep` | Removes empty or already-merged worktrees. |
| `worktree_remove` | Removes a checkout and keeps its branch. |

## `marvin-memory`

| Tool | What it does |
|---|---|
| `remember` | Records a durable fact under `.marvin/memory/` (ADR-0042). `type: tried` records an approach with its `outcome` and what it was `tried_for`; `source` says where a fact comes from (ADR-0157). |
| `recall` | Searches those facts, the best match first, and says which ones to check again. |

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

The only way the supervisor can act ([ADR-0127](../decisions/0127-a-supervisor-session-oversees-the-tabs.md)). The server exists in the supervisor's own session; a call to it from a tab is refused.

Every verb is checked by the policy and written to the ledger. In shadow a verb records a proposal and does nothing. What the supervisor may not do becomes an item in the user's inbox that shows the raw act. See [Who decides what](../guides/supervisor.md#who-decides-what).

Most verbs take `grounds`: a quote from the charter or a message of the user, a plan step, an ADR, a memory fact or `file:line`. A quote must appear word for word. An act needs at least one ground the tab did not write itself.

**Reading**

| Tool | What it does |
|---|---|
| `sessions` | The tabs the user delegated, with their pending questions and cards, plan progress and last turn. A tab that is not delegated is listed by title only. |
| `read` | One tab's pending question, end of transcript, plan, or the ledger for it. Tab content is marked as untrusted. |

**Acting on a tab**

| Tool | What it does |
|---|---|
| `answer` | Answers a pending question, or escalates it. An answer without a strong ground is never given. |
| `send` | Sends a nudge or an instruction, marked as the supervisor's. Refused for a tab the user stopped, one that waits for its own job, one whose scope is met, and for text that looks like a secret. |
| `set_posture` | Narrows a tab's posture. A widening goes to the user, except model and effort under a mandate. |
| `cancel` | Stops a runaway turn. |
| `confirm` | Allows or denies an ordinary permission card in a tab delegated at `answer-confirms`. |
| `approve_plan` | Approves the plan a tab presents. Needs a mandate. |
| `review_scope` | Judges finished work: `ready` proposes closing the tab with its branch kept, `missing` proposes telling it what is missing. A `ready` is refused when the named skills never ran, the tree is dirty or the branch has no commit. |
| `close_session` | Proposes closing a tab. |

**Work and merging**

| Tool | What it does |
|---|---|
| `worktrees` | `list` and `preview` read. `sweep` removes trees that are empty or merged. `merge`, `merge-all`, `prepare-mr` and `drop` always go to the user. |
| `new_session` | Proposes one new tab for a message in which the user asked for one. |
| `propose_queue` | Proposes a list of briefs the user approves once. The runtime opens each as a slot frees. |
| `propose_guard` | Proposes a command that runs before each queued tab opens; a non-zero exit holds the queue. Only the user's click sets it. |
| `lower_cap`, `restore_cap` | Lowers the project's limit of open tabs and restores it. It can never raise it. |
| `hold_queue_entry` | Holds one queue entry. Only the user releases it. |
| `mark_ready` | Marks a backlog item ready for [the pull](../decisions/0139-supervisor-pull-from-ready-backlog.md), or takes the mark back. |
| `resolve_item` | Closes an item that a pulled tab finished, with the commit that did it. |
| `run_command` | Starts one of the project's [named commands](../decisions/0152-named-commands-the-user-approves-once.md) by name. It can add nothing to the text the user approved. |
| `hold_merge`, `release_merge` | Holds a branch out of the standing merge, or ends the supervisor's own hold. |

**Talking and remembering**

| Tool | What it does |
|---|---|
| `reply` | Answers the user in their conversation, or reports on a tab it follows. Cards it raised for the request are attached. |
| `follow`, `unfollow` | Follows a tab for the user until its scope is met or it is ready to merge. At most five. Adds no authority. |
| `post_notice` | Posts a short project notice that tabs read in their next turns. |
| `notes` | Keeps the supervisor's own notes. A note is never a ground. |
| `mandate` | Asks the user for a mandate, or gives one back. |

**Finding something out** ([ADR-0155](../decisions/0155-an-investigation-tab-a-web-helper-and-a-daily-report.md))

| Tool | What it does |
|---|---|
| `investigate` | Asks for one tab that answers one question, such as the cause of a failure. A card for the user without a mandate for opening tabs. |
| `look_up` | Asks a helper one question about public web pages. The helper knows only the question and reads only the sites the user named. |

## Browser automation

The default is the Playwright CLI through `Bash`, not an MCP server.

**Opt-in Playwright MCP (ADR-0045).** An external stdio server (`npx @playwright/mcp@0.0.88`) that adds `mcp__playwright__browser_*` tools. It is off by default. Turn it on in Settings. Unlike MARVIN's own servers it is gated: observation runs, interaction and navigation ask first, `browser_run_code_unsafe` is denied, and subagents get the observation tools only.

One-time setup:

```bash
npx playwright install chromium
```

## Plugin MCP servers

A plugin enabled for a project can bring its own MCP servers. Every call to them asks first. A server that uses a name of MARVIN's own servers, `playwright` included, is not loaded. See ADR-0053.

## Adding a server

1. Build the server in the crate it belongs to, as [`rust/followups/src/control.rs`](../../rust/followups/src/control.rs) does.
2. Mount it for a turn in [`rust/runner/src/run.rs`](../../rust/runner/src/run.rs). If its calls should run without a card, add its prefix to the trusted list in [`rust/policy/src/policy.rs`](../../rust/policy/src/policy.rs).
3. Set `anthropic/alwaysLoad` only for tools the first turn needs. The rest are found with `ToolSearch`.
4. Describe the tools here, and write an ADR if the server is material.

## Related

- [Graphify integration](../concepts/graphify-integration.md)
- [Tool policy](../security/tool-policy.md)

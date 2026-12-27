# Architecture at a glance

What runs where, and how data moves.

## Topology

```
╭──────────────────────────── your Mac ────────────────────────────╮
│                                                                  │
│  MARVIN.app (SwiftUI)          sidecar (Node, 127.0.0.1:3030)    │
│  ┌──────────────────┐  HTTP   ┌──────────────────────────────┐   │
│  │ chat, editor,    │── SSE ─▶│ /api/chat  /api/confirm  …   │   │
│  │ files, git,      │         │ runtime: Agent SDK + gate    │   │
│  │ terminal, panes  │         │ MCP: graph, memory, backlog, │   │
│  └──────────────────┘         │      control, obsidian       │   │
│                               └──────────────┬───────────────┘   │
│                                              │ Claude Code CLI   │
│  ~/.marvin/               <project>/         │                   │
│    sessions, costs,         CLAUDE.md, ADRs  │                   │
│    projects, supervisor,    .marvin/         │                   │
│    practice                 graphify-out/    │                   │
╰──────────────────────────────────────────────┼───────────────────╯
                                               ▼
                                 Anthropic API or OpenRouter
```

The app spawns the bundled sidecar, logs it to
`~/Library/Logs/MARVIN/sidecar.log` and restarts it if it stops
([ADR-0023](../decisions/0023-brew-distributable-bundled-sidecar.md),
[ADR-0142](../decisions/0142-the-app-restarts-its-engine.md)).

## The parts

### `macos/`

The whole user interface. It holds no model logic. It talks to the sidecar over
loopback.

### `sidecar/`

A Next.js server used only for its API routes
([ADR-0075](../decisions/0075-sidecar-drops-browser-ui.md)).

- [`turn-registry`](../../sidecar/packages/runtime/src/turn-registry.ts) keeps
  a turn running if the window closes.
- [`confirm-registry`](../../sidecar/packages/runtime/src/confirm-registry.ts)
  holds cards waiting for your answer.

### `sidecar/packages/runtime/`

Credentials, model resolution, session files, cost, worktrees, gates, the
supervisor and Practice. Entry point:
[`sdk-runner.ts`](../../sidecar/packages/runtime/src/sdk-runner.ts).

### Other packages

| Package | Role |
|---|---|
| `tools` | Tool permission policy |
| `project-context` | Project documents and indexes for the system prompt |
| `graphify-bridge` | Graph reading, refresh and the `marvin-graph` MCP server |
| `git`, `git-watch` | Source control routes and commit detection |

## One turn

1. The app posts the message, project folder, models and posture to `/api/chat`.
2. The sidecar resolves models and posture, prepares the tab's worktree on the
   first message, and builds the system prompt (the same for the whole session).
3. The runtime starts the turn with the permission gate and MCP servers.
4. Events stream back over SSE and are appended to the session's `.jsonl`. A
   call that needs you becomes a `confirm.request`.
5. The turn ends with cost and token figures.

If the window reconnects, `/api/chat/resume` streams the rest.

## Storage

```
~/.marvin/                         (MARVIN_DATA_DIR)
├── projects.json, active-project.json
├── auth-config.json, role-models.json
├── cost-tracker.json
├── sessions/<projectId>/          transcripts and tab metadata
├── supervisor/<projectId>/        ledger, queue, standing merge
└── practice/                      findings and rules

<project>/
├── .marvin/                       memory, backlog, plans, worktrees, settings
├── docs/adr/  (or docs/decisions/)
└── graphify-out/                  graphs
```

See [Storage reference](../reference/storage.md).

## Network

The sidecar listens on loopback. Outbound calls are listed in
[Data flow](../security/data-flow.md). MARVIN has no analytics or crash
reporting of its own.

## Limits worth knowing

- Permission gates read tool calls. They are not an OS sandbox.
- Loopback is not authentication. Code running as your user can call the
  sidecar. The supervisor routes need a token; see
  [Supervisor](../guides/supervisor.md#the-token-and-what-it-does-not-protect-against).
- One user, one machine.

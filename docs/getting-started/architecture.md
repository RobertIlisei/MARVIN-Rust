# Architecture at a glance

What runs where, how a message becomes a turn, and which part of the code does what.

## The parts

```mermaid
flowchart LR
  subgraph mac["Your Mac"]
    app["MARVIN.app<br/>SwiftUI"]
    engine["marvin-engine<br/>Rust"]
    gate{"Permission gate"}
    claude["claude program<br/>one per running turn"]
    repo[("Your project<br/>files, git, .marvin/")]
    data[("~/.marvin/<br/>sessions, settings, costs")]
  end
  api["Anthropic or<br/>OpenRouter"]

  app <-->|"HTTP on 127.0.0.1:3030"| engine
  engine <-->|"JSON lines"| claude
  claude -->|"every tool call"| gate
  gate -->|"allowed"| repo
  engine --> data
  claude <-->|HTTPS| api
```

| Part | Where | What it does |
|---|---|---|
| The app | `macos/` | The whole user interface. It holds no model logic. It starts the engine, writes the engine's log to `~/Library/Logs/MARVIN/` and restarts the engine if it stops ([ADR-0142](../decisions/0142-the-app-restarts-its-engine.md)). |
| The engine | `rust/`, program `marvin-engine` | Turns, permissions, sessions, git, worktrees, graphs, settings, the supervisor and Practice. It serves them over HTTP on localhost only. |
| The `claude` program | The Claude Code that the user installed | Runs the model loop and the tools. The engine starts one per turn and speaks its JSON-lines protocol (`rust/claude-cli/`). |

Anthropic does not describe that protocol as a public contract, so the engine refuses a version older than the one it was tested with, and recorded sessions are replayed in tests. Which program runs is in [ADR-0073](../decisions/0073-claude-program-contract.md).

## One message, from the chat to the finished turn

```mermaid
sequenceDiagram
  actor You
  participant App as MARVIN.app
  participant Engine as marvin-engine
  participant Claude as claude program
  participant Model as Model provider

  You->>App: send a message
  App->>Engine: POST /api/chat (message, project, posture)
  Engine->>Engine: first message: create the tab's worktree
  Engine->>Engine: build the prompt, open the transcript
  Engine->>Claude: start, with hooks, tools and limits
  loop until the answer is complete
    Claude->>Model: the conversation so far
    Model-->>Claude: text or a tool call
    Claude->>Engine: may this tool call run?
    alt the gate allows it
      Engine-->>Claude: allow
    else a rule refuses it
      Engine-->>Claude: deny, with the reason
    else it needs you
      Engine-->>App: permission card
      You->>App: allow or deny
      App->>Engine: POST /api/confirm
      Engine-->>Claude: your answer
    end
    Engine-->>App: events as they happen
  end
  Claude-->>Engine: result, tokens and cost
  Engine->>Engine: save the outcome, refresh the graph
  Engine-->>App: turn completed
```

- Events reach the app as server-sent events. The engine also appends them to the session's transcript.
- A turn does not depend on the window. If the window closes and comes back, `GET /api/chat/resume` streams the rest.
- The project part of the prompt is built once per session and stays the same. What changes from turn to turn, such as the mode and the plan, travels as a reminder with the message ([ADR-0118](../decisions/0118-one-prompt-per-session-and-settings-isolation.md)).

How a tool call is judged is described in the [tool permission policy](../security/tool-policy.md). How tabs and worktrees fit together is in [Worktrees](../guides/worktrees.md).

## The engine's crates

`rust/` is one Cargo workspace. Each folder is a crate.

| Folder | What it does |
|---|---|
| `app` | The `marvin-engine` program: routes, start-up checks, wiring |
| `base` | Shared units: JSON, dates, file errors, locks, starting programs, the data folder |
| `claude-cli` | The protocol of the `claude` program |
| `context` | What a session starts with: the prompt, project documents, MARVIN's own skills |
| `files` | Projects, the file tree, reading and writing files, git |
| `followups` | Wakeups, background jobs, the control tools, session routes and the session feed |
| `graph` | The code graph tools and graph refreshes |
| `hooks` | Working rules checked at tool calls, at a commit and at the end of a turn |
| `notes` | Backlog, memory and plans |
| `policy` | The safety rules: permission gate, write rules, containment |
| `practice` | Rules learned from past sessions, the session auditor, commit messages |
| `runner` | One turn of `claude` behind the gate |
| `sessions` | Transcripts, tab metadata, posture, cost |
| `settings` | Sign-in, models, helper roles, skills, plugins, slash commands |
| `supervisor` | The optional supervisor over several tabs |
| `trees` | Tab worktrees, their setup and integration, checkpoints and rewind |
| `turns` | Running turns, permission cards, questions, queued messages |
| `bench` | A development tool: measures the engine over whole invented turns |

`rust/guard/` is not a crate. It is what `cargo test` runs a test program with: stand-ins for the programs that write to outside services, and a git that reaches no remote.

The app is split the same way. `macos/MARVIN/` holds the views and services, and `macos/MARVINLogic/` holds decisions that need no window, so `macos/MARVINTests/` can test them.

## Choices that shape the code

- **The gate sees every tool call.** A hook runs before each call, so a permissive rule in your own Claude settings cannot skip it. A call that reached its tool without passing the gate stops the turn.
- **No `unsafe` code.** The workspace forbids it.
- **Programs are started in one place** (`marvin_base::spawn`). A lint refuses the other ways, because forking a process with many threads is not safe on macOS.
- **One engine per data folder.** The engine takes a lock on it and refuses to start if another engine answers on its port.
- **A damaged file is moved aside, never overwritten,** so nothing is lost when a file cannot be parsed.
- **A slow model list never holds up a turn.** The last known list is used while a new one loads.

## Storage

```
~/.marvin/                         (MARVIN_DATA_DIR)
├── projects.json, active-project.json
├── auth-config.json, role-models.json
├── cost-tracker.json
├── sessions/<projectId>/          transcripts and tab metadata
├── supervisor/<projectId>/        ledger, queue, mandates
└── practice/                      findings and rules

<project>/
├── .marvin/                       memory, backlog, plans, worktrees, settings
└── graphify-out/                  graphs
```

See [Storage layout](../reference/storage.md).

## Network

The engine listens on localhost. Outbound calls are listed in [Data flow](../security/data-flow.md). MARVIN has no analytics or crash reporting of its own.

## Limits worth knowing

- The permission gate reads tool calls. It is not an operating system sandbox. An optional [sandbox](../security/command-sandbox.md) limits what shell commands may write.
- Localhost is not authentication. Any program running as your user can call the engine. The supervisor's routes need a token, and some settings accept only the app itself; see [Supervisor](../guides/supervisor.md#the-token-and-what-it-does-not-protect-against).
- One user, one machine.

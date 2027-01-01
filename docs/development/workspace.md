# Workspace layout

A Cargo workspace for the engine and a Swift package for the app.

```
├── macos/                    the app
│   ├── MARVIN/               views and services (SwiftUI, AppKit, Metal)
│   ├── MARVINLogic/          decisions that need no window
│   ├── MARVINTests/          test program
│   ├── Vendored/             syntax grammars
│   ├── Package.swift
│   └── project.yml           XcodeGen manifest
├── rust/                     the engine
│   ├── app/                  the marvin-engine program and its routes
│   ├── <crate>/              one folder per part
│   └── guard/                what tests run under
├── scripts/                  build, check and maintenance scripts
├── packaging/                licence texts of copied files, and the Homebrew cask
├── bin/marvin                helper commands; `knowledge-graph` builds the document graph
├── .claude/                  commands, hooks and skills for coding agents
├── .github/                  issue forms, checks, Dependabot
├── docs/
└── AGENTS.md                 instructions for coding agents
```

What each crate does is in
[Architecture](../getting-started/architecture.md#the-engines-crates).

## Where to start reading

| Question | File |
|---|---|
| Which routes are there? | `rust/app/src/routes.rs`, `rust/app/src/turn/mod.rs` |
| How does a turn run? | `rust/runner/src/run.rs` |
| May this tool call run? | `rust/runner/src/gate.rs`, then `rust/policy/src/` |
| What does the model read? | `rust/context/src/personality.rs`, `rust/context/src/project.rs` |
| Which rules are checked during a turn? | `rust/hooks/src/design.rs` |
| How is a tab's worktree made? | `rust/trees/src/lifecycle.rs`, `rust/trees/src/setup.rs` |
| What does the supervisor do? | `rust/supervisor/src/` |
| How does the app talk to the engine? | `macos/MARVIN/ChatService.swift` and the other `*Service.swift` files |

## Boundaries

- The app and the engine share no code. They talk over HTTP and server-sent events on localhost.
- `rust/policy/` decides. It starts no turn and writes no project file.
- `rust/base/` depends on no other crate of the workspace.
- Decisions in the app belong in `MARVINLogic`, where they can be tested without a window.

## Adding a crate

Create `rust/<name>/` with `Cargo.toml` and `src/`, and add it to `members` in
`rust/Cargo.toml`. Take the lints from the workspace (`[lints] workspace = true`)
and add the crate to the table in
[Architecture](../getting-started/architecture.md#the-engines-crates).

## Related

- [Local setup](./local-setup.md)
- [Testing](./testing.md)
- [Architecture](../getting-started/architecture.md)

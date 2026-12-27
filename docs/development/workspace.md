# Workspace layout

A pnpm monorepo for the sidecar, plus a Swift package for the macOS app.

```
├── macos/                    native macOS app
│   ├── MARVIN/               app target (SwiftUI / AppKit / Metal)
│   ├── MARVINLogic/          pure logic library
│   ├── MARVINTests/          test executable
│   ├── Package.swift
│   └── project.yml           xcodegen manifest
├── sidecar/                  Next.js server, API only, port 3030
│   ├── src/app/api/          HTTP and SSE routes
│   ├── src/lib/              route helpers
│   ├── tests/                route and cross-package tests
│   └── packages/
│       ├── runtime/          agent runner, sessions, gates, worktrees, supervisor, practice
│       ├── tools/            tool permission policy
│       ├── project-context/  what goes into a session's context
│       ├── graphify-bridge/  graph reading, MCP server, refresh
│       ├── git/              git execution and write policy
│       ├── git-watch/        commit detector
│       └── ui/               React components left from the removed web UI; unused
├── bin/marvin                lifecycle script
├── scripts/                  build, install and maintenance scripts
├── .claude/skills/           skills MARVIN adapts and vendors
├── .github/workflows/        test and release
├── docs/
├── AGENTS.md                 instructions for coding agents
└── vitest.config.ts, turbo.json, biome.json, tsconfig.base.json
```

## Runtime package

Every turn goes through `sidecar/packages/runtime/src/`. Starting points:

| File | Responsibility |
|---|---|
| `sdk-runner.ts` | Runs a turn: options, gate, MCP servers, hooks |
| `personality.ts` | The core system prompt |
| `auth.ts`, `models.ts` | Credentials and model resolution |
| `session.ts`, `session-meta.ts` | Transcripts and per-tab state |
| `worktrees.ts`, `worktree-setup.ts` | Tab and implementer worktrees |
| `design-hooks.ts` | The gates (graph first, review before commit, …) |
| `supervisor*.ts`, `practice*.ts` | Supervisor and Practice |
| `cost-tracker.ts` | Cost ledger |

`tools/src/policy.ts` classifies tool calls.

## Boundaries

- `packages/*` do not import from `sidecar/src/`.
- `tools/` imports nothing else from the workspace.
- `macos/` shares no code with `sidecar/`. It talks to it over HTTP and SSE on
  loopback.

## Adding a package

Create `sidecar/packages/<name>/` with `package.json`, `tsconfig.json` and
`src/`. The workspace glob covers it. Run `pnpm install`, then import it as
`@marvin/<name>`.

## Related

- [Local setup](./local-setup.md)
- [Testing](./testing.md)
- [Architecture](../getting-started/architecture.md)

# Testing

## What to run

```bash
pnpm typecheck                        # all TypeScript packages
pnpm test                             # Vitest, one run
pnpm test:watch
pnpm lint                             # Biome
cd macos && swift build && swift run MARVINTests
```

## Where tests live

| Area | Location |
|---|---|
| Runtime, tools, graph bridge, project context | `sidecar/packages/<name>/tests/` |
| Git package | next to the source, `*.test.ts` |
| API routes and cross-package behaviour | `sidecar/tests/` |
| Swift logic (`MARVINLogic`) | `macos/MARVINTests/` |

Vitest is configured in [`vitest.config.ts`](../../vitest.config.ts) at the root,
with a Node environment.

## CI

[`.github/workflows/test.yml`](../../.github/workflows/test.yml) runs type-check
and Vitest on pushes and pull requests to `main` and `development`. The release
workflow runs the same job before building.

CI does **not** run the Swift tests or Biome. Run them yourself.

## Not covered

- The SwiftUI views have no UI tests. Check them by building and using the app.
- Turns against a real model are not part of the suite.

## Writing tests

Add a test with every behaviour change, and a failing test first for a bug. Use
a temporary directory for file and git tests. Do not let a test depend on the
machine's disk space, port 3030, or your `~/.marvin`.

The repository ships the
[`test-driven-development`](../../.claude/skills/test-driven-development/SKILL.md)
and [`systematic-debugging`](../../.claude/skills/systematic-debugging/SKILL.md)
skills.

## Related

- [Workspace layout](./workspace.md)
- [Contributing](../../CONTRIBUTING.md)

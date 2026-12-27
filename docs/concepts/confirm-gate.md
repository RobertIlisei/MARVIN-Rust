# The confirm gate

Every tool call passes through a gate before it runs. The gate is a callback the
Agent SDK invokes before executing the tool (`canUseTool`). It is not a prompt
instruction and not a wrapper around a command already running. A refused tool
does not run.

## Three strategies

| Strategy | UI name | Behaviour |
|---|---|---|
| `gated` | asks first | Edits, writes, web access and non-read-only shell commands show a card and wait |
| `auto` (default) | auto-approve | Those run without a card and are logged. Actions that reach outside the tab still ask. |
| `full` | full auto | As `auto`, and also waives the tree and shared-`HEAD` confirms |

The strategy belongs to the tab. Change it in the input toolbar. New tabs start
from the app default. The gate is installed in **every** strategy: hard denies
apply to all three.

The full table of classes, deny patterns and exceptions is in
[Tool permission policy](../security/tool-policy.md).

## How a confirm works

```
SwiftUI app             sidecar (127.0.0.1:3030)        Agent SDK
    │  POST /api/chat            │                          │
    ├───────────────────────────▶│  runAgent({ canUseTool })│
    │                            ├─────────────────────────▶│
    │                            │◀── canUseTool(Edit, …) ──┤
    │  confirm.request (SSE)     │  class = confirm         │
    │◀───────────────────────────┤                          │
    │  card with diff or command │       … waits …          │
    │  POST /api/confirm         │                          │
    ├───────────────────────────▶│  resolve(allow | deny)   │
    │                            ├─────────────────────────▶│
```

- [`sdk-runner.ts`](../../sidecar/packages/runtime/src/sdk-runner.ts) installs the callback.
- [`confirm-registry.ts`](../../sidecar/packages/runtime/src/confirm-registry.ts) holds pending confirms per turn and tool call.

The turn waits for your answer. Closing the window does not drop it; the card is
replayed when you reconnect. A card nobody answers is denied after 5 minutes. A
denial can carry a note that goes back to the model.

## When to use `gated`

Use it for sensitive code (auth, billing, migrations), or before you trust the
current line of work. Use **Plan** mode when you want to approve the approach
before any file changes. See [Workflows](../guides/workflows.md#modes).

## Related

- [Tool permission policy](../security/tool-policy.md)
- [ADR-0004](../decisions/0004-structural-confirm-gate.md), [ADR-0115](../decisions/0115-full-auto-is-the-third-posture.md)

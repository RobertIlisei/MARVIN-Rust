# The confirm gate

Every tool call passes through a gate before it runs. The gate is code in the
engine that the `claude` program must ask before it executes a tool. It is not an
instruction in a prompt, and not a wrapper around a command that is already
running. A refused tool does not run.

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

```mermaid
sequenceDiagram
    participant A as MARVIN app
    participant E as Engine
    participant C as claude program
    A->>E: POST /api/chat
    E->>C: message, tools and rules
    C->>E: may I run Edit on this file?
    Note over E: policy says: ask the user
    E-->>A: confirm.request
    Note over A: card with the diff or command
    A->>E: POST /api/confirm (with the user key)
    E->>C: allow, or deny with a note
```

- [`gate.rs`](../../rust/runner/src/gate.rs) answers the question for every call.
- [`rust/policy/`](../../rust/policy/src/) holds the rules it applies.
- [`confirms.rs`](../../rust/turns/src/confirms.rs) holds the cards that wait.

After a call has run, a second check compares it with what the gate allowed. A
call that did not pass the gate stops the turn.

The turn waits for your answer. Closing the window does not drop it; the card is
replayed when you reconnect. An ordinary card in `gated` is
denied after 5 minutes without an answer; cards that `auto` raises too wait. A
denial can carry a note that goes back to the model.

## When to use `gated`

Use it for sensitive code (auth, billing, migrations), or before you trust the
current line of work. Use **Plan** mode when you want to approve the approach
before any file changes. See [Workflows](../guides/workflows.md#modes).

## Related

- [Tool permission policy](../security/tool-policy.md)
- [ADR-0004](../decisions/0004-structural-confirm-gate.md), [ADR-0115](../decisions/0115-full-auto-is-the-third-posture.md)

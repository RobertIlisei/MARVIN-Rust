# Sessions — persistence and resume

Every conversation is a **session**: one tab, one transcript on disk, a
lifecycle that does not depend on the app window being connected.

## Files

| Path under `~/.marvin/` | Content |
|---|---|
| `sessions/<projectId>/<sessionId>.jsonl` | Transcript, one JSON event per line, append-only |
| `sessions/<projectId>/<sessionId>.meta.json` | The tab's tree (worktree or shared, lane), posture, last turn outcome, `closedAt` |
| `sessions/<projectId>/.summaries.json` | Cache for the session list; safe to delete |

`MARVIN_DATA_DIR` moves the whole directory. Transcripts are not rotated or
deleted on their own. To prune, delete old `.jsonl` files (and their
`.meta.json`) while MARVIN is closed.

## The transcript

```jsonl
{"type":"turn.user","at":"2026-04-19T15:02:13.180Z","message":"add a logout button"}
{"type":"turn.started","at":"…","model":"…","permissionStrategy":"auto","turnId":"…"}
{"type":"cli.event","at":"…","event":{…}}
{"type":"turn.completed","at":"…","sessionId":"…","durationMs":8923,"costUsd":0.042,"tokenUsage":{…}}
```

| `type` | Meaning |
|---|---|
| `turn.user` | A message arrived. `author` is `supervisor` when the supervisor sent it. |
| `turn.started` | Model, posture and checkout the turn ran with |
| `turn.supervisor-touched` | The supervisor acted inside this turn |
| `cli.event` | An Agent SDK message, stored as received |
| `confirm.request` / `confirm.decision` | A permission card and its answer |
| `turn.completed` / `turn.error` | How the turn ended |
| `worktree.finished` | The tab's worktree was merged, kept or discarded |

`sessionId` inside `turn.completed` is the Agent SDK's session id. It is not the
MARVIN session id in the file name.

Transcripts contain your prompts, file contents and command output. The data
directory is created with mode `0700`. Treat it as sensitive.

## Listing sessions — never parse the transcripts (ADR-0072)

`GET /api/sessions?projectId=…` returns one summary per transcript
(`sessionId`, `updatedAt`, `bytes`, `firstUserMessage`, `turnCount`), newest
first. It **must not** load the transcripts to do so: on a real project (347
sessions, 2.6 GB) the old `loadSession`-per-file implementation took **23 s**,
which the native client cancelled and restarted on every SwiftUI rebuild —
the picker stayed empty forever and, because hydration waited on the list, the
open chat rendered blank. Nothing on disk was lost; it only looked that way.

`listSessionSummaries` (`session.ts`) counts `"type":"turn.user"` markers with
`Buffer.indexOf`, parses only the first user-turn line from a bounded head
read, and caches the result in `sessions/<projectId>/.summaries.json` keyed on
`(mtime, size)`. Sessions are append-only, so the hit rate is near-total. The
native client now hydrates the saved session id **before** the list arrives.

## Turns outlive the window

[`turn-registry.ts`](../../sidecar/packages/runtime/src/turn-registry.ts) holds
the live turns in memory, keyed by MARVIN session id. Closing the window only
drops the listener. The turn keeps running until it ends or you stop it
(`POST /api/chat/cancel`).

A client that reconnects calls `GET /api/chat/resume?marvinSessionId=…`. If a
turn is live it streams the rest, and replays any confirm card still waiting.
If not, it answers `204` and the client loads the transcript with
`GET /api/sessions/<sessionId>?projectId=…`.

## When the engine restarts

A turn cannot survive the sidecar stopping. At the next start, unfinished turns
are marked interrupted and show up as such in the Sessions pane. Nothing resumes
on its own.

## Related

- [Chat tabs and the Sessions pane](../guides/tabs-and-sessions.md)
- [HTTP API](../reference/api.md)
- [Storage layout](../reference/storage.md)

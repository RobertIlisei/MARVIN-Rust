# ADR-0043 — The app hears about every turn it did not start

**Status:** Accepted · **Date:** 2026-06-18

## Context

The app reads a turn over the request that started it. A turn that a background job, a wakeup or the supervisor starts has no such request, so an open chat would show nothing until the user switches the session and comes back.

## Decision

1. **One feed per project.** `GET /api/chat/announce?projectId=…` is a stream of server-sent events that stays open. Its first event is `announce.attached`. After that come the project's events from that moment on. Without a `projectId` the answer is 400.
2. **Every turn is announced.** `turn.registered` goes out when a turn starts, whoever started it, and `turn.ended` when it is over.
3. **The feed says that a turn exists; it does not carry the turn.** To read the turn, the app attaches with `GET /api/chat/resume?marvinSessionId=…`. That gives the open cards and the events from then on, or 204 when there is no turn. A turn that ended can still be asked for during 60 seconds; the answer is then a note to load the transcript.
4. **The app attaches only when it should.** The event has to be about the session on screen, and no stream of the app may be carrying that turn. So a turn that the user started is not shown twice.
5. **The connection is kept alive.** The engine sends a comment every 25 seconds. The app connects again 1.5 seconds after the stream ends.
6. **A slow reader is cut off.** A reader that is more than 10,000 events behind loses its connection, and a turn never waits for a reader.
7. **Other project events use the same feed**, such as `session.posture`, `backlog.changed` and the supervisor's. The Sessions pane is built on it ([ADR-0107](./0107-one-worktree-per-tab-and-a-multi-session-watch.md)).
8. **The chat shows a running job.** A chip appears when MARVIN starts a background job, and goes away when a turn that the app attached to has ended.

## Consequences

- The report of a job or a wakeup appears in the open chat by itself.
- The feed has no memory. What happened while the app was not connected is read from the transcript and from `GET /api/sessions/watch`.
- The app holds two connections per project, one for the chat and one for the session list. Both are on the same machine.

## Where it is enforced

- `rust/turns/src/registry.rs`: `register`, `announce`, `feed`, `MAX_BEHIND`, `ENDED_KEPT`. Tests: `rust/turns/tests/registry.rs`.
- `rust/app/src/turn/routes.rs`: `announce`, `resume`. `rust/app/src/turn/sse.rs`: `open`, `HEARTBEAT`.
- `macos/MARVIN/ChatService.swift`: `announceStream`, `liveFeed`. `macos/MARVIN/ChatPreviewView.swift`: `ensureAnnounceLoop`, `onAnnouncement`, `backgroundJobChip`.

## Alternatives not taken

- **Ask `/api/chat/resume` on a timer:** a short turn falls between two questions.
- **Send the whole turn over the feed:** a second copy of the path that a turn already has.
- **Only a system notification:** it says that something happened and leaves the chat empty.

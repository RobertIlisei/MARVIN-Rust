# ADR-0048 — A session opens with its last 200 lines, and the rest is one click away

**Status:** Accepted · **Date:** 2026-06-22

## Context

The transcript of a long session has tens of thousands of lines. Reading, sending and drawing all of it on every click on a tab takes seconds, and a list with that many rows can hold the main thread. Showing only a part without saying so is worse: the user believes that the rest is lost.

## Decision

1. **A session is opened with its last 200 lines** (`historyPage`), whether the user clicks a tab or the app restores one at start.
2. **`GET /api/sessions/<id>?projectId=…&tail=N` returns the last N lines** and says what is missing: `turns`, `truncated`, `totalTurns`, and `toolCounts` for the whole transcript. Without `tail` it returns everything, and the smallest `tail` is 1. The engine parses only the lines that it returns, and counts the others. A line that cannot be read is passed over. An unknown session is 404.
3. **A session that was rewound is read whole,** because the taken-back part must be left out before the lines are counted ([ADR-0144](./0144-rewind-to-a-message.md)).
4. **The app says how much is shown** ("N of M lines") **and offers the rest:** "Show 200 Earlier Lines" and "Show Full Log".
5. **The number of rows that are drawn has its own limit,** also 200 at first. A running turn can add hundreds of rows, and only the last ones are drawn. "Show 200 Earlier Lines" first draws rows that are in memory, and asks the engine only when there are none left.
6. **While a turn runs, earlier lines are not loaded.** The request is remembered, the app says "Earlier lines load when this turn finishes.", and loads them then. An answer is used only if the same session is still open.
7. **The rows of the last 6 sessions stay in memory,** so that going back to a tab shows something at once. Closing a tab drops its rows.
8. **The plan does not depend on the part that is shown.** It is restored from the stored plan ([ADR-0052](./0052-durable-plan-spine-and-plan-file-ownership.md)).

## Consequences

- Opening a session costs about the same for a short and a long one, except for the reading of the file.
- Each step back asks for all lines again, the ones on screen included.
- The place in the list is not kept when earlier lines come in.
- "Show Full Log" of a very long session can be slow. The user asked for it.

## Where it is enforced

- `rust/sessions/src/transcript.rs`: `load_session_tail`. Tests: `rust/sessions/tests/transcript.rs`.
- `macos/MARVIN/ChatPreviewView.swift`: `hydrate`, `renderWindow`, `loadMoreHistory`, `messageCacheCapacity`. `macos/MARVINLogic/HistoryWindow.swift`.

## Alternatives not taken

- **Load everything, always:** the wait grows with the session.
- **A fixed cut without a way to the rest:** it reads as lost history.
- **Load more by scrolling up:** a long session would grow while the user looks for a place in it.

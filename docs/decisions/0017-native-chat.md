# ADR-0017 — The chat is a native view

**Status:** Accepted · **Date:** 2026-05-16

## Context

The chat is where the user reads most and waits longest. It has to stay smooth while text streams in and while a session holds a thousand messages.

## Decision

1. **The transcript is SwiftUI:** a scroll view with a `LazyVStack` of message rows. The engine sends events; the app keeps the message list.
2. **A row that did not change is not laid out again.** `ChatMessageRow` is `Equatable` on its message, and the list applies `.equatable()`.
3. **A long session shows a window of its newest messages,** and the user widens it.
4. **The pane is given an ideal height,** so that a size question from outside does not walk all rows.
5. **`NSCollectionView` is not used.** It is the next step only if a measurement on a real session shows that this shape is too slow.
6. **A tool confirm offers Allow and Deny.** There is no "Always allow": the engine has no such answer. Standing choices belong to the permission mode ([ADR-0015](./0015-auto-mode-policy-floor-and-audit-log.md)).

## Consequences

- Streaming costs the layout of one row.
- Every new kind of content in a message has to take part in the equality of `ChatMessage`, or its row will not update.

## Where it is enforced

- `macos/MARVIN/ChatPreviewView.swift`, `macos/MARVIN/ChatMessageRow.swift`, `macos/MARVINLogic/HistoryWindow.swift`, `macos/MARVIN/ConfirmSheet.swift`.

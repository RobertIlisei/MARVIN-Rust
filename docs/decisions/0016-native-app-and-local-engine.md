# ADR-0016 — A native macOS app and a local engine

**Status:** Accepted · **Date:** 2026-05-16

## Context

MARVIN needs two things that do not fit in one program. The window has to feel like a Mac app and must be free to redraw. The work behind it (turns, git, files, sessions, permission checks) has to go on when a view is closed, and must not be able to block the window.

## Decision

1. **Two programs.** `MARVIN.app` is written in SwiftUI and AppKit. The engine, `marvin-engine`, is written in Rust. The app starts the engine and ends it ([ADR-0023](./0023-engine-bundled-in-the-app.md), [ADR-0142](./0142-the-app-restarts-its-engine.md)).
2. **The engine is the boundary.** The `claude` program, transcripts, the permission gate and every write that a turn makes go through the engine. The app shows and asks.
3. **They talk over HTTP and server-sent events on `127.0.0.1`,** port 3030 unless `MARVIN_PORT` names another. Bodies are JSON. The engine listens on no other address.
4. **A request that changes something carries the app's client header,** and its origin has to be this machine. That stops a web page, not a program: what counts as the user's own act needs the user key ([ADR-0151](./0151-a-mandate-lets-the-supervisor-act-for-the-user.md)).
5. **Missing optional fields do not fail an answer,** so one side can gain a field before the other reads it.
6. **Logic without a view lives in `macos/MARVINLogic/`,** which is what `MARVINTests` links. A view holds no rule that needs a test.
7. **macOS 14 or later, and macOS only.**

## Consequences

- A turn goes on without a window, and the window stays open when the engine dies.
- The app can be built and looked at without an engine; the engine can be tested without a window.
- There is no build for another system.

## Where it is enforced

- `macos/MARVIN/ServerConfig.swift` (address), `macos/MARVIN/SidecarManager.swift` (the engine process), `macos/Package.swift` (the split and the macOS version).
- `rust/app/src/lib.rs` (binds `127.0.0.1`), `rust/app/src/csrf.rs` (header, origin, `Sec-Fetch-Site`).

## Alternatives not taken

- **A web interface in a shell window.** See [ADR-0021](./0021-no-web-view.md).
- **The engine inside the app process.** One crash or one blocked thread would take the window and all running turns.

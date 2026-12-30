# ADR-0035 — One engine per port and data folder, and the app stops only its own

**Status:** Accepted · **Date:** 2026-06-03

## Context

An app that was killed can leave an engine behind. The next app would then talk to an engine of another version, or fail to start its own. Ending "whatever listens on the port" solves that, and can also end a program that has nothing to do with MARVIN.

## Decision

1. **The app writes down the engine that it started,** in `app-engine.json` in the data folder: process id, start time and path, for the engine and for the app itself.
2. **A leftover engine is ended before a new one starts,** if all three still match and the app that started it is gone. It gets SIGTERM, 20 seconds for running turns to write their end, then SIGKILL.
3. **If that app is still running, the new one says so and quits.** There is one MARVIN per data folder.
4. **If something else has the port, the app says so and quits.** It ends nothing. "Has the port" means that it cannot be bound on `127.0.0.1`, or that something answers there on IPv4 or IPv6: a program that listens on all addresses leaves `127.0.0.1` free to bind.
5. **The engine checks for itself:** whether something answers on its port, before it writes anything, and then a lock on `engine.lock` in the data folder. If either fails, it does not start.
6. **The health answer carries the version of the app that started the engine.**

## Consequences

- No program is ended because of its name or its port.
- Somebody who runs an engine by hand has to stop it before opening the app.

## Where it is enforced

- `macos/MARVINLogic/EngineRecord.swift` (`stopLeftover`, `portIsFree`), `macos/MARVINLogic/RustEngine.swift` (`somethingAnswers`), `macos/MARVIN/SidecarManager.swift` (`claimPort`, `recordEngine`).
- `rust/app/src/lib.rs` (`nothing_answers`, `lock_data_dir`), `rust/app/src/health.rs`.

## Alternatives not taken

- **End the listener on the port.** It takes the port from another MARVIN, or from the user's own server, together with its unsaved work.

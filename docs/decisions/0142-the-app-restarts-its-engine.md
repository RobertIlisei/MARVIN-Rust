# ADR-0142 — The app restarts its engine, and nothing it started stays behind

**Status:** Accepted · **Date:** 2026-12-27

## Context

When the engine dies, every tab stops, and the window alone does not show why. And what the engine started does not die with it: a `claude` program and the command it is running go on writing, after the tab was reported as interrupted.

## Decision

**Restart**

1. **An engine that ends without being asked to is started again,** after 1, 1, 2, 4, 8, 16, 30 and 30 seconds, each ±20 %. After 8 attempts the app stops trying. An engine that ran for 60 seconds gives all attempts back.
2. **Only `stop()` ends it on purpose,** and it also cancels a restart that is waiting. The end of a process that was already replaced counts for nothing.
3. **The user sees it where the connection is shown:** the offline screen names the attempt, and after the last one it offers **Restart Engine** with all attempts new. The status bar shows a restart that is too short for that screen.
4. **A restart is an ordinary start.** Turns that were cut off are marked as interrupted, and the app resumes none of them by itself.
5. **The engine writes straight to its log file,** which the app opens for appending. Its last words are not lost in a pipe. A log over 10 MB is moved to `.1` at the next start.
6. **An app with a bundled engine never starts another one** through `bin/marvin start`.

**What the engine started**

7. **Every `claude` program carries a mark in its environment** (`MARVIN_ENGINE_CHILD`, made from the data folder) and the id of its tab.
8. **A second small process watches the engine.** It learns which processes the programs have started. When the engine is gone, however it went, it stops what is left.
9. **An engine that starts stops leftovers too,** before it marks the cut-off turns. The note in the tab then says that its program was stopped.
10. **A process is signalled only if it is certain what it is:** it belongs to this user, and either it has no parent and carries the mark of this data folder, or it was seen as a descendant and still has the same start time. What runs below such a process is included. Never by name. SIGTERM first; SIGKILL after 5 seconds to the same process only.
11. **An engine whose app is gone ends itself,** within about a second.

## Consequences

- An engine that hangs without ending is not restarted.
- The user's own `claude` is never a target.
- macOS does not show the environment of its own programs such as `/bin/zsh`. A command that was not seen while its parent lived can stay.
- `strip -x` would remove the names of the frames in `exceptions.log`, so the app is stripped with `strip -S` only ([ADR-0062](./0062-update-constraints-loop-identified-mitigated.md)).

## Where it is enforced

- Rules 1 to 6: `macos/MARVINLogic/RespawnPolicy.swift`, `macos/MARVINLogic/EngineSupervisor.swift`, `macos/MARVINLogic/SidecarLaunch.swift`, `macos/MARVINLogic/StartupScreenText.swift`, `macos/MARVIN/SidecarManager.swift`, `macos/MARVIN/ContentView.swift`, `macos/MARVIN/AppStatusBar.swift`.
- Rules 7 to 11: `rust/turns/src/reaper.rs`, `rust/app/src/turn/mod.rs`, `rust/app/src/lib.rs` (`watchdog`, `orphaned`), `rust/sessions/src/recovery.rs`.
- `strip -S`: `bin/marvin`, `.github/workflows/release.yml`, `scripts/build-rust-app.sh`.

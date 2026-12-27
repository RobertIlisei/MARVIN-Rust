# ADR-0142 — The app restarts its engine when it dies

- **Status:** Accepted (2026-12-27)
- **Date:** 2026-12-27
- **Extends:** [ADR-0023](./0023-brew-distributable-bundled-sidecar.md) (bundled sidecar), [ADR-0035](./0035-bundled-app-owns-its-port.md) (the app owns its port), [ADR-0062](./0062-update-constraints-loop-identified-mitigated.md) (`exceptions.log`)

## Context

`SidecarManager` spawned the bundled Node process once and never learned that it had exited. An out-of-memory crash left the window open with no engine for hours; [ADR-0140](./0140-sidecar-memory-watch.md) records three such deaths, each ending only when a person restarted the app.

## Decision

1. **An exit the app did not ask for is followed by a respawn.** Delays 1, 1, 2, 4, 8, 16, 30, 30 s, each ±20 %, at most 8 attempts; a process that lived 60 s gives the whole budget back. `RespawnPolicy` (pure, random injected) and `EngineSupervisor` (one child process, its exit handler, the pending respawn) are in `MARVINLogic`. The idea of a budgeted, backed-off respawn is from Paradev's `host-service-respawn.ts` (MIT); the code is our own.
2. **`stop()` is the only deliberate end.** It cancels a pending respawn, including one inside the port reclaim. An exit handler counts only for the process the supervisor currently holds.
3. **The port is reclaimed before every spawn** (ADR-0035), off the main thread for a respawn: `lsof` plus up to 1.5 s.
4. **The child writes straight to `sidecar.log`** through an `O_APPEND` descriptor; the pipe and its drain are gone. The app closes its copy after spawn, V8's last words cannot be lost in a pipe, and each exit and attempt is one line in the same log.
5. **A respawn is a normal boot.** The sidecar marks interrupted turns as it does on any start. The app resumes nothing: interrupted tabs stay held for the user.
6. **The state is visible where the connection already is:** the offline screen names the attempt, and after the last one offers **Restart engine** (fresh budget); the status bar pip reads `restarting (n)`. No notification: `NotificationManager` posts tab events only.
7. **A bundled app no longer auto-starts `bin/marvin start`** when the sidecar is offline; that would put a second server on the port it is respawning into.
8. **The release executable is stripped with `strip -S`, not `-Sx`,** before signing (`bin/marvin install-macos-app`, `release.yml`). Measured on the 56 MB binary: `-Sx` gives 29 MB and removes all 50,005 local text symbols; of the MARVIN frame names in `exceptions.log` that resolve against that binary, 18 of 18 resolve after `-S` (52.6 MB) and 1 after `-Sx`. A dSYM kept beside the build would not repair this: `exceptions.log` records absolute addresses and no image load address.

## Consequences

- `bin/marvin stop`, or anything else that kills the listener on the port, is undone by a running bundled app after about a second.
- Two bundled MARVINs on one port now take the port from each other until one has used its 8 attempts.
- A sidecar that hangs without exiting is not detected.
- The other 23 MB of `strip -x` need `exceptions.log` to record the load address and a dSYM kept per release. Not done.

## Scope of Done

- A killed sidecar is running again without user action, on the delays above; after 8 failed attempts the app says so and offers Restart engine.
- Quit never respawns, pending respawn included; a late exit of an old process changes nothing.
- The port reclaim of a respawn is off the main thread; the log is appended, never truncated.
- The policy and the supervisor are covered by `MARVINTests` against real processes.
- Both install paths strip with `-S` before signing.

## Addendum (2026-12-27): no Claude CLI is left working behind a stopped engine

An engine that stops leaves its CLI running under launchd. The fail-closed hooks refuse new tool calls, but a shell command already running finishes and writes, after the tab was reported interrupted. A normal quit did the same: Next holds its exit until open streams end, so the app's SIGKILL came first and the SDK's exit hook never ran.

1. **At boot, before the cut-off turns are marked,** the engine sends SIGTERM to a process only if it is this user's, its parent is PID 1, `argv[0]` is exactly the engine's own bundled CLI, and its environment carries `MARVIN_ENGINE_CHILD` with this data folder's value (`buildSubprocessEnv` sets it; `ps -E` shows it for our own processes, the hardened CLI binary included). SIGKILL follows 5 s later only for the same pid, start time and path. Never by name. macOS only.
2. **The interrupted-turn note of that tab says the process was stopped** (`MARVIN_SESSION_ID` in its environment names the tab).
3. **On SIGTERM or SIGINT the engine stops its own CLI children at once** (same path, parent is this process) and starts no queued turn.

Why the marker as well as the path: the path alone would also match the bundled binary started by hand and left behind by its terminal, or the CLI of another engine with another data folder. The user's own `claude` is never a target; turns do not run it.

Measured on the packaged engine with a real model turn (`sleep N && echo x > file`, times from the signal):

| Case | Before | After |
|---|---|---|
| SIGKILL, restart 2 s later, `sleep 25` | no sweep: file written at +24.9 s, CLI gone at +29.9 s | shell stopped at +2.4 s, CLI gone at +5.3 s, no file |
| SIGKILL, restart 2 s later, `sleep 5` | no sweep: file written at +4.9 s | shell stopped at +2.4 s, no file |
| Quit (SIGTERM, SIGKILL after 3 s), `sleep 25` | file written at +24.9 s, CLI gone at +29.5 s | shell stopped at +0.2 s, CLI gone at +1.0 s, no file |

Still not covered:

- A command that ends before the new engine boots still writes.
- With no restart (the 8 attempts used up, or a crash with the app gone) nothing stops it until the next start.
- A CLI from a different install (app moved, or an update that changed the SDK's path) or another data folder is not matched.
- A CLI that ignores SIGTERM is killed, and a shell it was running then survives; the CLI stopped its shell on SIGTERM in every run.
- What a command detached on purpose (`nohup`) keeps running.

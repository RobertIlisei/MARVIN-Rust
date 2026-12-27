# ADR-0140 — The sidecar watches its own heap: levels, what was running, an opt-in snapshot

- **Status:** Accepted (2026-12-20).
- **Date:** 2026-12-20
- **Extends:** the `process.memory` telemetry line (`memory-telemetry.ts`, 2026-12-03, no ADR of its own) and [ADR-0041](./0041-project-graph-lifecycle-and-context-budget.md) addendum (graph-refresh memory guard).

## Context

The sidecar died of "Reached heap limit" on 03.12, 06.12 and 19.12 (~21:56Z). The 19.12 log shows two signals: a baseline creeping to 4.4-5.6 GB over ~28 h of uptime, then a burst (heapUsed 4443 MB at 21:45Z, 5834 MB at 21:55Z, Mark-Compact 7953 -> 7937 MB, dead within a minute). Nothing said what was running when the burst began. When the sidecar dies every open tab stops until a human restarts the app.

## Decision

All in `sidecar/packages/runtime/src/memory-watch.ts`, driven by the existing 15 s sampler:

1. **Levels.** `ok < 0.6 <= warn < 0.75 <= high < 0.9 <= critical` of heapUsed / heap limit. Every change, up or down, emits `process.memory.level` at once with the sample, the previous level, the in-flight work and the top 10 recent requests by heap delta. The 10-minute `process.memory` line carries the same context when the level is `warn` or above.
2. **What was running.** An in-memory registry, pinned on `globalThis`: in-flight `/api/*` requests (path without query, method, start), live turns (session id, project id, start; hooked in `registerLiveTurn` / `endLiveTurn`), and the last 50 finished requests with duration and heap delta. Requests are intercepted at `http.Server.prototype.emit("request")`, installed from `instrumentation.ts`, because the 105 route files share no wrapper and Next's middleware has no completion hook. No bodies, prompts, headers or file contents. The heap delta is a process-wide difference across the request's lifetime: concurrent work blurs it, so it ranks suspects, it does not convict.
3. **Readable from outside.** `GET /api/health` gains `memory` (`heapUsedMb`, `heapLimitMb`, `share`, `level`, `rssMb`, `uptimeMin`, `levelSince`); the same object is written atomically (temp + rename) to `<MARVIN_DATA_DIR>/memory-state.json` on each level change.
4. **Opt-in snapshot.** `MARVIN_HEAP_SNAPSHOT_AT` in [0.5, 0.85] (anything else is ignored) writes one `v8.writeHeapSnapshot()` into `<MARVIN_DATA_DIR>/heap/` the first time the share crosses it, once per process, and only when the volume has more than 3x heapUsed free. Off by default: a snapshot of a 6 GB heap can itself push the process over.

Nothing here is project-specific; it observes the process and the sidecar's own routes.

## Consequences

- Covers `/api/*` requests that start after boot; misses non-API requests, work that is neither a request nor a turn (timers, graph refresh, practice loop, wakeups, background jobs), and requests begun before instrumentation ran.
- Level lines can repeat if the share oscillates around a threshold (no hysteresis); at one sample per 15 s this is bounded and informative.
- It warns; it does not act. Shedding load at `critical` is a separate decision.

## Scope of Done

- A level change emits `process.memory.level` immediately, in both directions (tested with an injected sampler).
- The line names in-flight requests and turns and the top 10 recent by heap delta; the registry is bounded.
- `GET /api/health` returns `memory`, existing fields unchanged; `memory-state.json` is written atomically on a level change.
- The snapshot is off unless the env value is valid, happens at most once, and checks the disk first.

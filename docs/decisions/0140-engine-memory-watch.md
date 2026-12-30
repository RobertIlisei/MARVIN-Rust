# ADR-0140 — The engine measures its memory and its stalls

**Status:** Accepted · **Date:** 2026-12-20

## Context

The engine runs for days. When it grows or stops answering, the question is always the same: since when. Without a record the answer is lost with the process.

## Decision

1. **Every 15 seconds the engine reads its resident memory.** Every 10 minutes, and once at the start, it writes a `process.memory` line to its log of events: memory, highest value since the last line, minutes running.
2. **A sample that comes 5 seconds late or more is written as `process.eventloop.stall`.** Either the engine was blocked or the Mac was asleep.
3. **The numbers can be read from outside:** in the `memory` part of `GET /api/health`, and in `memory-state.json` in the data folder, which is written once at the start.
4. **There is no alarm level.** The engine has no memory ceiling to compare with. The fields for one (`heapUsedMb`, `heapLimitMb`, `share`) are always 0 and `level` is always `ok`.

## Consequences

- It records; it does not act. Graph refreshes have their own limit on free memory ([ADR-0041](./0041-project-graph-lifecycle-and-context-budget.md)).
- `memory-state.json` shows the value at the start, not the value now.

## Where it is enforced

- `rust/context/src/memory.rs`, `rust/app/src/health.rs`.

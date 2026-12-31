# ADR-0140 — The engine measures its memory and its stalls

**Status:** Accepted · **Date:** 2026-12-20

## Context

The engine runs for days. When it grows or stops answering, the question is always the same: since when. Without a record the answer is lost with the process.

## Decision

1. **Every 15 seconds the engine reads its physical footprint**, the number Activity Monitor shows, with `/usr/bin/footprint` (0.03 s). It is what macOS charges to the process, with the pages it compressed or swapped out. The resident size leaves those out: on 2026-12-31 an engine that held 2,338 MB had 544 MB resident. Only when `footprint` gives no answer is the resident size taken. The field keeps its name, `rssMb`. Every 10 minutes, and once at the start, a `process.memory` line goes to the log of events: memory, highest value since the last line, minutes running. macOS keeps the highest value itself, so a peak between two readings is in the line too.
2. **A sample that comes 5 seconds late or more is written as `process.eventloop.stall`.** Either the engine was blocked or the Mac was asleep.
3. **The numbers can be read from outside:** in the `memory` part of `GET /api/health`, and in `memory-state.json` in the data folder, written again at each reading.
4. **There is no alarm level.** The engine has no memory ceiling to compare with. The fields for one (`heapUsedMb`, `heapLimitMb`, `share`) are always 0 and `level` is always `ok`.

5. **What the engine frees goes back to the system.** The app starts it with `MallocLargeCache=0`, a setting of macOS's own `malloc`. Without it, a block of more than about 4 MB that grew and was then freed stays counted to the process: measured on 2026-12-31, 40 lists that grew to 25 MB each and were freed left 1,009 MB, with the setting 1 MB. Apple's manual page of `malloc` does not name the setting; the engine works the same without it and only counts more memory. The price is about 0.08 s for each read of a large graph. The programs the engine starts do not get it.
6. **A graph is read a piece at a time, at most two at once, and once for each state of the file where a summary is enough.** Its text is never held whole. The start of a turn needs two answers from the graph; the summary in the system prompt is kept for the next turns.

## Consequences

- It records; it does not act. Graph refreshes have their own limit on free memory ([ADR-0041](./0041-project-graph-lifecycle-and-context-budget.md)).
- `memory-state.json` is at most about 15 seconds old while the engine runs. After it ends, the file keeps the last value.
- No limit uses this figure. The limits of the Mac (ADR-0152) and of graph refreshes read the free memory of the whole Mac, and the limit per program reads the programs of the tabs.

## Where it is enforced

- `rust/context/src/memory.rs`, `rust/app/src/health.rs`; for 5 `macos/MARVINLogic/RustEngine.swift` and `rust/base/src/spawn.rs`; for 6 `rust/graph/src/read.rs` and `rust/graph/src/doc.rs`.

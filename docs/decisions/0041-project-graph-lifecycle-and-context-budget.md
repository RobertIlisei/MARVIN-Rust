# ADR-0041 — MARVIN keeps the project's graphs fresh and its first context small

**Status:** Accepted, rules 2, 5 and 7 partly replaced by [ADR-0159](./0159-a-text-search-beside-the-graph-and-fewer-graph-tools.md) (proposed) · **Date:** 2026-06-14

## Context

A mature project has hundreds of decision records and a long memory. Putting all of them into the first prompt can fill the window before the user's words are read. The answer is to give the titles and let MARVIN look up the rest. That only works when there is a graph to look things up in, and when it is not weeks old.

Keeping the graph fresh has a price. One refresh of a large project can take several gigabytes of memory, and with many tabs open several of them could start at the same time and take the machine down. A refresh that fails quietly is as bad: the graph keeps describing code that was deleted.

## Decision

### The graphs

1. **Each chat message asks for a refresh of both graphs of its project** ([ADR-0028](./0028-multi-graph-architecture.md)). The turn never waits for it. The folder is the checked folder of the open project, never MARVIN's own.
2. **Most of these requests do nothing.** A graph is not refreshed again within 10 minutes (`GRAPHIFY_REFRESH_MIN_INTERVAL_MS`), and not when HEAD has not moved. The code graph waits at least ten times as long as its last run took. The graph of a tab's worktree has its own rules ([ADR-0124](./0124-shell-reads-worktree-graphs-and-a-seeded-plan-spine.md), part B).
3. **All refreshes of an engine pass one gate:** the code graph, the knowledge graph and the graphs of worktrees, of every project.
   - At most `MARVIN_GRAPH_REFRESH_MAX` run at once: 1 to 4, default 1. The others wait in order.
   - A second request for the same graph joins the first. A request that waited more than 10 minutes is dropped, and the next turn may ask again.
   - No refresh starts while less than `MARVIN_GRAPH_REFRESH_MIN_FREE_PCT` percent of the memory is available: 5 to 90, default 30. Available is free, inactive, speculative and purgeable memory together. When it cannot be read, the refresh runs.
   - Refreshes run at low priority. The gate handles only processes that it started itself.
4. **A refused update is not silent.** `graphify` refuses to replace a graph with a smaller one.
   - When git shows that source files were deleted or renamed since the graph was built, the update is forced once, in the same place of the gate.
   - It is never forced when nodes that a model extracted would be lost.
   - Otherwise every answer about the code says that the graph is out of date, until an update succeeds.
5. **A refresh never changes the user's installed `graphify` skill** (`GRAPHIFY_NO_AUTO_REFRESH=1`), and uses at most half of the processor cores, between 2 and 6, unless `GRAPHIFY_MAX_WORKERS` is set.

### The context

6. **Documents are given whole:** the instruction files ([ADR-0119](./0119-instruction-files-claude-md-agents-md-imports-nested.md)), `PROJECT_STATUS.md`, `BUSINESS_OVERVIEW.md` and `README.md`. MARVIN never cuts them.
7. **Indexes are given in part, with the tool that fetches the rest:**
   - decision records: the titles of the 20 that changed last, from `docs/adr/`, `docs/adrs/` or `docs/decisions/`;
   - memory: the whole index up to about 400 tokens, above that the number of facts and the 5 newest;
   - backlog: the end of the index, about 1,000 tokens;
   - what earlier sessions learned about the graph: about 1,200 tokens ([ADR-0066](./0066-graphify-directed-call-index-and-work-memory.md)).
8. **A context above 90,000 tokens gets a note** that asks MARVIN to fetch details when needed. Nothing is cut because of it.
9. **A document that is a link out of the project is not read,** and is named.

## Consequences

- The first message fits, also in a project with hundreds of records.
- What is not in the slice has to be looked up. MARVIN can miss an old record when it does not search.
- With one refresh at a time, a graph can be some minutes behind when many tabs work.
- On a machine that is short of memory the graphs get old. The skip is written to the log, at most once a minute.
- **Limit:** MARVIN refreshes the graph with a message and installs no hook of its own in git, so outside MARVIN nothing keeps the graph fresh. After commits in a terminal it is behind until the next message.

## Where it is enforced

- `rust/app/src/turn/chat.rs`: asks for both refreshes. `rust/graph/src/refresh.rs`: the waiting times and the builds; tests in `rust/graph/tests/refresh.rs`.
- `rust/graph/src/gate.rs`: the gate; `rust/graph/tests/refresh_gate.rs`.
- `rust/graph/src/stale.rs`: `guarded_update`; `rust/graph/tests/stale_guard.rs`.
- `rust/graph/src/graphify.rs`: the environment; `rust/graph/tests/graphify_bin.rs`.
- `rust/context/src/project.rs`: the documents, the slices and `CONTEXT_TOKEN_BUDGET`; tests `decisions_are_the_recent_slice`, `memory_index_short_whole_long_by_date` and `long_backlog_keeps_its_newest_end` in `rust/context/tests/project.rs`, and `rust/context/tests/links.rs`.

## Alternatives not taken

- A model with a larger window: every request would carry all of it, and the project keeps growing.
- Cut the documents as well: they are short, and a rule that was cut off is a rule that is not followed.
- One limit per project instead of per engine: two projects would still refresh side by side.

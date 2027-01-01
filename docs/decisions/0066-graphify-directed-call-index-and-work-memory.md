# ADR-0066 — The graph tools: who calls this, what a change touches, and what earlier answers were worth

**Status:** Accepted, rules 1, 2, 6, 8, 9, 10 and 12 partly replaced by [ADR-0159](./0159-a-text-search-beside-the-graph-and-fewer-graph-tools.md) (proposed) · **Date:** 2026-08-15

## Context

"What breaks when I change this" needs a direction: who calls whom. The graph that `graphify` writes has none. Its edges come out in any order, so the arrows of a neighbour list mean nothing, and a tool that reads them as calls gives a wrong answer that looks right.

A second loss is quieter. A wrong answer of the graph is noticed, worked around and forgotten, and the next session meets it again.

## Decision

### Questions about calls

1. **`graph_affected` answers "who calls this",** with file and line, up to 3 levels. It reads the `calls` edges, which it gives a direction from the file in which the call stands. For a graph without them it uses the call lists in the cache of `graphify`.
2. **It says how sure it is.** Callers are matched by name. Above 40 places for one name it gives a warning instead of a list and does not go further. Places in files that are gone are left out and counted. "No callers" is not presented as dead code.
3. **`graph_neighbors` has no direction** and is not a tool for this question.
4. **`graph_change_impact` answers the same for a whole change:** the symbols and communities in the changed files, the central nodes among them, and the callers outside the change. Without arguments it compares the tab's tree with its base, including files that are not committed. It uses `git` only, so it works with every host. Its search for references that are not calls, and the rule that a commit needs it, are in [ADR-0121](./0121-own-change-consequences-are-not-parked.md).
   - The base is the nearest of `main`, `master`, the branch of the main checkout, and the copies of each on a remote: the remote the branch follows, or every remote when it follows none. The nearest is the one with the fewest commits from its merge base to the tab. So the line merged into a tab does not count as the tab's work, whether the local branch or its remote copy is ahead. Nothing is fetched. The answer names the base.
   - While a merge is open (`git merge --no-commit`), the other side of it counts as merged. Files it brought in unchanged are not listed, and the answer says how many. A file counts when its conflict was solved by hand or is still open, or when it was changed on top of the merge.
   - At most 5,000 files are analysed. Above that the answer gives both numbers.
   - Two checks of a whole branch run at a time, because each holds its tab's graph. A third waits up to 8 seconds for its turn and then runs beside them.
5. **The prompt says when:** `graph_affected` before a symbol is changed, `graph_change_impact` for a change over several files. Nothing refuses an edit without it.
6. **`graph_lookup` is one tool for seven exact questions:** definition, callers, callees, chain, importers, tests and outline. One tool and not seven, because each description is paid for in every session.

### Large graphs

7. A graph above `MARVIN_GRAPH_INPROC_MAX_MB` (8 to 1024, default 400) is not read into the engine. The `graphify` program answers instead, at most 3 at once and 30 seconds each. For `graph_change_impact` a separate process cuts out the needed part: at most 2 at once, and it refuses when the machine is short of memory. The answer says when it is incomplete.

### Learning from answers

8. **`graph_save_result` stores a question with its outcome:** `useful`, `dead_end` or `corrected`. `corrected` without the correction is refused, because it would teach distrust and not what is right.
9. **`graph_reflect` turns the outcomes into `graphify-out/reflections/LESSONS.md`,** without a model. The end of that file is part of the project context of later sessions, with the instruction to trust a correction over a first guess.

### More than search

10. **The state of the graph can be asked for:** `graph_god_nodes` (the central nodes), `graph_diagnose` (relations that were merged into one edge), `graph_cycles` and `graph_benchmark`. Further tools are `graph_summary`, `graph_search`, `graph_query`, `graph_path`, `graph_community`, `graph_explain` and `graph_export_callflow`.
11. **`graph_index_schema` adds the schema of a PostgreSQL database.** It takes the name of an environment variable and never the address itself. When the variable is not set it says so and tells MARVIN not to ask for the address in the chat. The address is replaced in everything that the tool returns, errors included.
12. **Six tools are loaded in every session:** `graph_search`, `graph_neighbors`, `graph_query`, `graph_lookup`, `graph_affected` and `graph_change_impact`. The other twelve are found through the tool search. The server itself is always there, because the rule of [ADR-0060](./0060-graph-drift-nudge-rearm-graphify-first.md) refuses other reads until the graph was asked.

## Consequences

- The question of what a change touches has an answer with lines to look at.
- A name that is used everywhere has no answer. This is common for short names of libraries.
- MARVIN depends on the format of the files of `graphify`. When it changes, the tools report that there is no index.
- Nothing makes MARVIN save an outcome. Without outcomes there are no lessons.
- `graph_index_schema` extracts the whole graph again and can take minutes. It is for a changed schema, not for every turn.
- **Limit:** while `graph_index_schema` runs, the address of the database is an argument of the `graphify` process, so other programs of the machine can see it in the list of processes.

## Where it is enforced

- `rust/graph/src/calls.rs`: the call index; `rust/graph/tests/call_index.rs`. `rust/graph/src/callers.rs`: the answer; `rust/graph/tests/callers.rs`.
- `rust/graph/src/impact.rs`: the change; `rust/graph/tests/change_impact.rs`.
- `rust/graph/src/read.rs`, `rust/graph/src/terse.rs`, `rust/graph/src/slice.rs`: large graphs; `rust/graph/tests/large_graph.rs`.
- `rust/graph/src/mcp.rs` and `rust/graph/src/tools.json`: the tools, the schema tool. Test of what is loaded: `offers_eight_tools_and_defers_all_but_five`.
- `rust/context/src/project.rs`: the lessons in the context. `rust/context/src/texts.rs`: `GROUND_TRUTH`, the prompt text.

## Alternatives not taken

- The `affected` command of `graphify` on a graph without directions: it returns what a function calls under the heading of who calls it.
- Refuse an edit until `graph_affected` ran: a new file, a test or a leaf function would be blocked for nothing.
- The graph of `graphify` over all projects: it mixes projects, which [ADR-0005](./0005-per-project-isolation.md) forbids.

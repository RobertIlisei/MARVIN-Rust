# Graphify — knowledge graph first

For a structural question ("how does X work", "who calls Y", "what breaks if I
change Z") MARVIN asks a knowledge graph before it reads files. A query costs
far less context than reading files, and it finds couplings a keyword search
misses.

## What graphify is

[graphify](https://github.com/safishamsi/graphify) is a separate tool that turns
a folder into a graph of entities and relationships: functions, types,
documents, and `calls`, `imports` and `references` edges. It groups related nodes
into communities and names the most connected ones.

MARVIN does not bundle it. Install it yourself, for example
`uv tool install "graphifyy[mcp]"`.

## Two graphs per project

| Scope | File | Source |
|---|---|---|
| `code` | `graphify-out/graph.json` | AST extraction of source files |
| `knowledge` | `graphify-out/knowledge/graph.json` | Headings and links in docs and ADRs |

Every graph tool takes `scope: "code" | "knowledge" | "all"`. A tab in its own
worktree queries that worktree's graph.

## The tools

The in-process `marvin-graph` MCP server
([`mcp-server.ts`](../../sidecar/packages/graphify-bridge/src/mcp-server.ts))
includes:

| Tool | For |
|---|---|
| `graph_summary` | Overview: hubs and communities |
| `graph_query` | A question in words |
| `graph_search`, `graph_lookup` | Find nodes by name |
| `graph_neighbors`, `graph_community` | What sits around a node |
| `graph_path` | The path between two things |
| `graph_affected`, `graph_change_impact` | Who calls a symbol; the blast radius of a diff |
| `graph_explain`, `graph_cycles`, `graph_god_nodes`, `graph_diagnose` | Single node, cycles, hubs, graph health |
| `graph_save_result`, `graph_reflect` | Record whether an answer held up, and learn from it |

`graph_neighbors` is not a blast-radius tool: the built graph is undirected. Use
`graph_affected` for that. See
[MCP servers](../reference/mcp-servers.md) for the catalog.

## Enforcement

A gate refuses the first file search of a turn until a graph query has been made,
and limits reading far beyond what the graph pointed at. Shell reads (`cat`,
`grep`, …) count as reads. Each gate can be tuned on the Practice pane. See the
[Practice guide](../guides/practice.md#built-in-gates).

## When graphs are built

With a project open, MARVIN refreshes its code and knowledge graphs in the
background after a turn. This is AST-only and uses no model. Refreshes are
debounced and limited across the machine:

- `MARVIN_GRAPH_REFRESH_MAX` — how many run at once (default 1).
- `MARVIN_GRAPH_REFRESH_MIN_FREE_PCT` — skip a refresh below this free memory
  (default 30).

By hand, in the project folder:

```bash
graphify . --code-only   # full code graph
graphify update .        # incremental
```

The semantic `/graphify` pass uses a model and is never run on its own.

## Related

- [Memory and ADRs](./memory-and-adrs.md)
- [ADR-0028](../decisions/0028-multi-graph-architecture.md), [ADR-0041](../decisions/0041-project-graph-lifecycle-and-context-budget.md), [ADR-0066](../decisions/0066-graphify-directed-call-index-and-work-memory.md)
- [`graphify-bridge`](../../sidecar/packages/graphify-bridge/)

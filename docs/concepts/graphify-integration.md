# Graphify — knowledge graph first

For a structural question ("how does X work", "who calls Y", "what breaks if I
change Z") MARVIN asks a knowledge graph before it reads files. A query costs
far less context than reading files, and it shows how files hang together.

## What graphify is

[graphify](https://github.com/Graphify-Labs/graphify) is a separate tool that turns
a folder into a graph of entities and relationships: functions, types,
documents, and `calls`, `imports` and `references` edges. It groups related nodes
into communities and names the most connected ones.

It reads one file at a time and then matches names, so it misses calls: into
another package, inside a macro, or of a name that exists twice. MARVIN
therefore searches the text of the source files beside the graph and shows what
only the text knows as not confirmed.

MARVIN does not bundle it. Install it yourself, for example
`uv tool install "graphifyy[mcp]"`.

## Two graphs per project

| Scope | File | Source |
|---|---|---|
| `code` | `graphify-out/graph.json` | AST extraction of source files |
| `knowledge` | `graphify-out/knowledge/graph.json` | Headings, with their lines, and links in docs, ADRs, memory, backlog and plans |

Every graph tool takes `scope: "code" | "knowledge" | "all"`. A tab in its own
worktree queries that worktree's graph.

## The tools

The in-process `marvin-graph` MCP server
([`mcp.rs`](../../rust/graph/src/mcp.rs))
has eight:

| Tool | For |
|---|---|
| `graph_search` | Words in, files and symbols out, best match first |
| `graph_lookup` | One fact about a symbol or file: definition, callers, callees, tests, implementers, outline, importers, package dependencies, neighbours; of a Markdown file, its headings or one section |
| `graph_affected` | Who calls a symbol: from the graph, through its interface, and beside it from the text; and the tests to run |
| `graph_change_impact` | What a whole branch or diff touches, and the tests to run |
| `graph_query` | What lies around the symbols of a question |
| `graph_path` | The path between two things |
| `graph_summary` | Overview: hubs, communities, import cycles |
| `graph_index_schema` | Add the schema of a PostgreSQL database |

The links of the graph have no direction. "Who calls this" is a question for
`graph_affected`, not for the neighbours of a node.

See [MCP servers](../reference/mcp-servers.md) for the catalog.

## Reading an answer about callers

- **Callers** come from the graph, with file and line.
- **Also mentioned here** are lines that call the name and that the graph does
  not know. They are not confirmed: the line may mean another symbol of the same
  name.
- **No caller found** is said only when the graph and the text search both found
  none. It does not prove that a symbol is unused. Reflection, a name that is put
  together at run time and a caller outside the project are not seen.
- A name with several definitions is answered for each of them. Name one as
  `Class.name`, `module::name` or `path/to/File.ext:name`.
- When source files changed after the graph was built, the answer names them.

## Which tests to run

`graph_change_impact` names them for a change, and `graph_lookup` with kind
`tests` for a symbol or a file. They come in three groups:

- **they import, render or call it**: shown by an import, a mock of the file, a
  package or a call, also through an index file or under another name;
- **one step further**: they use code that uses it, and the answer says which;
- **not confirmed**: only the name stands there.

With more than 60 tests, a change of several files is answered in short: the
number that use the change and the number one step further, the widely used files
that bring most of them, and first the tests of files that few tests use. The
tests one step further are then a number; ask with one of the files to see them.

For a function or method, kind `tests` starts with the tests that call it, by
function and line. Next come tests that use its file or class and have a call of
that name on a line; when other definitions share the name, the answer says how
many. A test of a class that implements an interface counts for the interface as
one step further, and so does a test that uses a fixture or a helper of the
tests. When more than 25 tests use one helper, they are a number, with the file
to ask for. Outside scripts an import names a file, not always the symbol asked
about, and the answer says so.

A file counts as a test by the usual names and folders (`*.test.tsx`,
`test_*.py`, `*_test.go`, `src/test/java`, `tests/`). The list is no proof that
nothing else breaks: a test that starts the whole program reaches everything.

## Reading one section of a document

`graph_lookup` with kind `outline` lists the headings of a Markdown file with
their lines and sizes, and kind `section` gives the text under one of them. Both
read the file as it is now, so they are right when the graph is older. A heading
that occurs twice is answered with the lines of both.

## Enforcement

A gate refuses the first file search of a turn until a graph query has been made,
and limits reading far beyond what the graph pointed at. Shell reads (`cat`,
`grep`, …) count as reads. These are working rules: the Practice pane can change
them or switch them off, and the graph is still built, refreshed and searched. See the
[Practice guide](../guides/practice.md#what-marvins-rules-are).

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

The document graph is rebuilt when a document changed, not only after a commit.
The runs that MARVIN starts never use a model. The semantic `/graphify` pass
does, and is never run on its own.

## A new version of graphify

Its answers can change with a version. Check them before you upgrade:

```bash
python3 scripts/check-graph-answers.py
```

The command works on a copy of this repository, without a network and without a
model. It asks a fixed list of questions, and compares the callers of functions
picked at random with a text search that is made at the same time.
`GRAPHIFY_BIN` names the version to check.

## Related

- [Memory and ADRs](./memory-and-adrs.md)
- [ADR-0028](../decisions/0028-multi-graph-architecture.md), [ADR-0041](../decisions/0041-project-graph-lifecycle-and-context-budget.md), [ADR-0066](../decisions/0066-graphify-directed-call-index-and-work-memory.md), [ADR-0159](../decisions/0159-a-text-search-beside-the-graph-and-fewer-graph-tools.md)
- [`rust/graph/`](../../rust/graph/src/)

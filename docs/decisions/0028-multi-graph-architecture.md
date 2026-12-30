# ADR-0028 — Two graphs per project: one for the code, one for the documents

**Status:** Accepted, rule 3 extended by [ADR-0159](./0159-a-text-search-beside-the-graph-and-fewer-graph-tools.md) (proposed) · **Date:** 2026-05-21

## Context

A graph that holds both the code and the documents answers neither question well. One decision record can become dozens of nodes, and then the most connected nodes of the project are headings and not the functions that a change goes through. The summaries get long and say little.

The two also need different builders. Code is parsed. Documents have headings and links.

## Decision

1. **Two files at fixed places.** The code graph is `graphify-out/graph.json`. The knowledge graph is `graphify-out/knowledge/graph.json`.
2. **The code graph** comes from `graphify`, which parses the source files.
3. **The knowledge graph** comes from MARVIN's own builder, which runs with the Python of `graphify`. It reads `CLAUDE.md`, `AGENTS.md`, `README.md`, `docs/`, and `.marvin/memory.md`, `.marvin/memory/`, `.marvin/backlog/` and `.marvin/plans/`. Files and headings are nodes, links between documents are edges.
4. **Neither build asks a model.** Both are free, so both can be refreshed without asking ([ADR-0041](./0041-project-graph-lifecycle-and-context-budget.md)). A deeper pass that reads the meaning of documents is only run when the user asks for it.
5. **The graph tools take a `scope`:** `code` (the default), `knowledge` or `all`. With `all` the answer has one section per graph and says which is which. A tool that makes sense for one graph only says so.
6. **One exclusion list.** Both builders honour `.graphifyignore` of the project.
7. **The graphs are never joined.** There are no edges made from equal names, because names like `get` or `string` would join everything.
8. **The graphs of two projects are never joined either.** MARVIN holds no knowledge of one project while it works on another ([ADR-0005](./0005-per-project-isolation.md)).

## Consequences

- The summary of the code names functions and classes, and that of the documents names decisions.
- "Which document explains this function" is two questions and not one path.
- The knowledge graph knows headings and links, not what a paragraph means.
- The builder is a separate script. When it or the Python of `graphify` is missing, there is no knowledge graph, and the code graph still works.

## Where it is enforced

- `rust/graph/src/mcp.rs`: `scope` on the tools and the section per graph.
- `rust/graph/src/refresh.rs`: how both are built and where the builder is looked for.
- `scripts/build-knowledge-graph.py`: the builder and its list of inputs; `scripts/build-rust-app.sh` puts it into the app.

## Alternatives not taken

- One graph with a kind on each node: every summary would have to filter, and one that forgets to is useless again.
- One graph per folder: many output folders in the project, and no clear way to ask for code or documents.
- More than two graphs: the model has to pick one for each question, and it picks worse the more there are.

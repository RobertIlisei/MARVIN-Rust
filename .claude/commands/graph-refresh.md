---
description: Rebuild both MARVIN graphs (code + knowledge) after a milestone.
---

Refresh MARVIN's two graphs so that the next session starts with an accurate
picture of the code and the documents
([ADR-0028](../../docs/decisions/0028-multi-graph-architecture.md)). Neither is
rebuilt by a commit.

Run both, from the repository root:

1. `graphify update .` updates the code graph (`graphify-out/graph.json`) from
   the source files. No model, no cost.
2. `bin/marvin knowledge-graph .` rebuilds the knowledge graph
   (`graphify-out/knowledge/graph.json`) from `docs/`, `README.md`, `AGENTS.md`,
   `CLAUDE.md` and `.marvin/memory.md`. No model, no cost.

Then ask for a summary of each graph (`graph_summary`, or
`graphify query "what are the main parts"`), confirm that the node counts moved,
and name any new hub that appeared.

# ADR-0014 — Scouts are read-only research subagents

**Status:** Accepted · **Date:** 2026-04-21

## Context

A question about a whole codebase needs many searches. Done one by one in the main session they are slow and fill its context with text it does not need later. A subagent can do the reading and return the conclusion. Without limits it could also change files, search blindly instead of asking the knowledge graph, or start more subagents.

## Decision

1. **One registered research type, `scout`.** The main session starts it with `Agent` and `subagent_type: "scout"`. It starts without asking.
2. **Use one for:** three or more independent searches, a breadth-first survey of an unfamiliar area, or keeping a large body of text out of the main context.
3. **Do not use one for:** a single lookup, implementation, or anything that talks to the user. The main session owns the answer that a scout informs.
4. **Its tools are a list.** `Read`, `Grep`, `Glob`, `LSP`, `Skill`, `ToolSearch`, the servers `marvin-graph`, `marvin-memory`, `marvin-backlog` and `marvin-obsidian`, and the other MCP servers of the turn, except `marvin-control`. The advisor has the same list. `Grep` and `Glob` must be named: a subagent gets them only from its own list ([ADR-0098](./0098-the-rail-must-outlive-the-tool-surface.md)).
5. **Its definition refuses** `Edit`, `Write`, `Bash`, `NotebookEdit` and `WebFetch`.
6. **The gate is the second lock.** Any call from a scout that would ask or be refused in the main session is refused ([ADR-0030](./0030-dynamic-workflows-read-only-fan-out.md)). This is what stops a write through an MCP server, such as `remember` or `backlog_add`, and an interactive browser tool. Browser tools that only observe run.
7. **Graph first.** Its prompt requires a graph call before it reads files on a structural question. Its searches count in the graph rules like those of the main session.
8. **It runs in the background** ([ADR-0080](./0080-background-subagents-and-builtin-readonly-agents.md)) and stops after 40 turns.
9. **Its model** is the session's own model, unless the user picked one for the role ([ADR-0126](./0126-a-model-for-every-helper-role.md)).
10. **It starts no subagents.** `Agent` is not on its list, and its prompt says so.
11. **It returns a synthesis:** the finding, the source locations that support it, and caveats. Not file excerpts.

## Consequences

- The brief decides the quality. The main session should say what it already knows and what it has already asked the graph.
- A scout costs more than one search, so a single lookup belongs in the main session.
- A scout has no shell and no web access. What needs either is done by the main session.

## Where it is enforced

- `rust/runner/src/agents.json`: the `scout` entry. `rust/runner/src/options.rs`: `agents`, which adds the turn's servers and the model.
- `rust/policy/src/policy.rs`: `SANCTIONED_SUBAGENT_TYPES`, `marvin_tool_refusal`. `rust/policy/src/gate.rs`: `classify_tool_call`.
- `rust/context/src/texts.rs`: `CORE_BEHAVIOR` ("Subagents"), rules 2 and 3.
- Tests: `the_agents` and `the_scout_and_the_advisor_can_search` in `rust/runner/tests/originals.rs`; `a_helper_changes_no_tree_starts_nothing_and_writes_no_record` in `rust/policy/tests/marvin_tools.rs`.

## Alternatives not taken

- **Only the prompt says "do not write":** a brief such as "fix the bug you find" would then be enough to change files.
- **`general-purpose` for research:** it has no graph-first prompt, no tool list and no turn limit.

# ADR-0098 — A rule about searching covers the shell, and an agent's tools are checked by name

**Status:** Accepted · **Date:** 2026-08-30

## Context

The rules that ask for the knowledge graph first look at search calls. Whether a session has `Grep` and `Glob`, or searches with `rg` and `find` through `Bash`, depends on the version of the `claude` program and its settings. If the rules only know the search tools, they stop working when the tools go away, without an error. In the same way, an agent definition that names a tool that is not there gives an agent that cannot search.

## Decision

1. **A shell search is a search.** A `Bash` command that searches or reads source files in the project counts like `Grep` or `Read` in the graph rules: graph first, the reminder after 7 new files, and the refusal after 25 ([ADR-0060](./0060-graph-drift-nudge-rearm-graphify-first.md), [ADR-0083](./0083-graph-drift-rail-rearms-and-escalates.md), [ADR-0124](./0124-shell-reads-worktree-graphs-and-a-seeded-plan-spine.md)).
   - Search programs: `rg`, `ripgrep`, `grep`, `egrep`, `fgrep`, `ack`, `ag`, `find`, `fd`. Reading programs: `cat`, `nl`, `less`, `more`, `bat`, `head`, `tail`, `sed`, `awk`.
2. **It is careful about what it counts.** Only the first command of a pipe counts, so filtering another program's output is free. A target outside the project, an excluded folder and a file that is not source do not count.
3. **`Grep` and `Glob` stay in the rules and in the gate.** They are read-only tools and may come back at any time.
4. **An agent that must search names its search tools.** The scout and the advisor list `Grep` and `Glob`; a subagent gets them only when its own list has them.
5. **The names are tested.** A test compares the gate's tables with the list of tools of the `claude` program, so that every built-in tool is classified. Another test checks the tools of each registered agent.

## Consequences

- The graph rules do not depend on how a session searches.
- The reader of commands is a text rule. A search inside a script, or through an interpreter, is not counted.
- The list of built-in tools in the test is a copy. It has to be renewed with each new version of the `claude` program.

## Where it is enforced

- `rust/hooks/src/bash_search.rs`: `classify_bash_source_access`. `rust/hooks/src/design.rs`: `is_structural_search`, `check_graphify_first`, `check_graph_drift`, `check_graph_drift_deny`. Tests: `rust/hooks/tests/bash.rs`, `rust/hooks/tests/design.rs`.
- `rust/runner/src/agents.json`. Test: `the_scout_and_the_advisor_can_search` in `rust/runner/tests/originals.rs`.
- `rust/policy/tests/constants.rs`: `every_builtin_the_sdk_ships_is_classified`.

## Alternatives not taken

- **Force the search tools on in every session:** the rules would still depend on one setting.
- **Refuse shell searches:** they are often the right tool, once the graph was asked.

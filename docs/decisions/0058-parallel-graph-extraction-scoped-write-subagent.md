# ADR-0058 — Graph extraction runs in parallel, with writes only under graphify-out/

**Status:** Accepted · **Date:** 2026-07-24

## Context

The semantic pass of graphify reads documents and prose and writes nodes and edges. On a large project it is slow unless many subagents each take a part of the files. Each of them must write its part to disk, and the gate refuses every write from a subagent ([ADR-0030](./0030-dynamic-workflows-read-only-fan-out.md)).

Extraction is discovery, not parallel implementation: it reads sources and writes a generated folder. So the exception can be very small.

## Decision

1. **One narrow write exception.** A subagent may use `Write`, `Edit` or `NotebookEdit` on a file under a `graphify-out/` folder.
   - The path must be under `graphify-out/` however it is read: as written, and after links are followed.
   - `Bash` is not part of the exception, because a command cannot be tied to one folder.
   - It does not hold in an Ask or Plan turn.
   - Everything else a subagent tries to change stays refused.
2. **The merged results are protected.** Even there, a subagent may not write `graph.json` at any depth, or anything in a `memory/` folder. Those are what later questions read. Only the main session merges the parts.
3. **A registered `graph-extractor` agent** with a low-cost model: the newest Haiku of the active provider, unless the user picks another for the role ([ADR-0126](./0126-a-model-for-every-helper-role.md)). It runs in the background, stops after 15 turns, may not use `WebFetch`, and starts without asking.
4. **The dispatch is corrected.** A `general-purpose` dispatch whose prompt or description names a `graphify-out/` path and also uses an extraction word (extract, chunk, nodes, edges, hyperedges, semantic) is changed to `graph-extractor` by the gate, in every permission mode, and marked `[remapped → graph-extractor, ADR-0058]` in the audit log. Both conditions are needed. Other `general-purpose` dispatches are left alone.
5. **All parts go out in one message**, so that they run at the same time. This is an instruction to the model.

## Consequences

- The slow pass runs in parallel on a cheap model, and the graphify skill does not have to be changed.
- The exception belongs to the folder, not to the agent type: any subagent may write there.
- A document can contain text that makes an extractor write wrong nodes. The merge takes them, as it would in a serial run.
- A dispatch with unusual wording is not corrected. It still runs in parallel, on its own model.

## Where it is enforced

- `rust/policy/src/gate.rs`: `writes_under_graph_out`, `remap_graph_extraction_dispatch`, and the exception in `classify_tool_call`.
- `rust/runner/src/gate.rs`: applies the change and marks it. Test: `a_stock_extraction_dispatch_is_remapped` in `rust/runner/tests/gate.rs`.
- `rust/runner/src/agents.json`: the `graph-extractor` entry. `rust/settings/src/roles.rs`: `ROLES`.
- `rust/context/src/texts.rs`: `CORE_BEHAVIOR` ("Subagents") and the skill `marvin:graph-tools`, checked in `rust/context/tests/personality.rs`.

## Alternatives not taken

- **A changed copy of the graphify skill:** the user's installed skill would overwrite it or drift from it.
- **Shell writes limited to the folder:** a command cannot be shown to touch only one folder.

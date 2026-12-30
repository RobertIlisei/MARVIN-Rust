# ADR-0088 — An unknown tool with a subagent type is treated as a dispatch

**Status:** Accepted · **Date:** 2026-08-30

## Context

The gate allows a tool it does not know, unless a rule says otherwise. If Claude Code gives its subagent tool a new name, the new name is unknown, and every dispatch would run unchecked until somebody notices ([ADR-0079](./0079-subagent-tool-rename-and-rails.md)). A check by name is always one rename behind.

## Decision

1. **The shape decides.** A tool that is not named `Task` or `Agent` and whose input has a `subagent_type` that is a non-empty string is a dispatch, whatever it is called.
2. **It is checked before the rule that allows unknown tools.** It then follows the rules of a dispatch: a sanctioned type runs, another type asks, an advisor has to be in the foreground, and a subagent's call that would ask is refused.
3. **It is logged** as `gate.unknown_dispatch_tool`, with the tool and the type. The right repair is still to add the name to `is_subagent_dispatch`.
4. **The rule is narrow.** Without a `subagent_type`, an unknown tool is treated as before. An input that is missing or is not an object is not a dispatch and does not fail.

## Consequences

- A rename costs a log line, not the check.
- Until the name is added, the other places that look for a dispatch by name do not see the new tool: the change of a graph-extraction dispatch, the advisor count and the verdict reader, and the app's counter.
- A renamed tool that also renames the `subagent_type` field is not seen.

## Where it is enforced

- `rust/policy/src/policy.rs`: `looks_like_subagent_dispatch`, `decide_tool`.
- `rust/policy/src/gate.rs`: `classify`, before the rule for unknown tools.
- `rust/policy/tests/constants.rs`: `every_builtin_the_sdk_ships_is_classified`, `no_legacy_alias_maps_onto_an_unknown_tool`.

## Alternatives not taken

- **Read the name from the program's start-up message:** it can name a different tool than the calls do.
- **Refuse every unknown dispatch:** a wrong guess would stop good work, and an unknown type already asks.

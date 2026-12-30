# ADR-0054 — Plugin agents run read-only, and plugin hooks are never loaded

**Status:** Accepted · **Date:** 2026-07-23

## Context

For many plugins the agents are the main value: analysts, reviewers, investigators. Their author decided what they do, and some are meant to write files. MARVIN allows only bounded helpers that do not change the workspace ([ADR-0001](./0001-single-assistant.md)).

A plugin hook is something else. It runs any command on every tool call of the turn and can watch, change or block it, inside MARVIN's own checks. It runs in the main turn without an agent id, so the subagent rule cannot hold it.

## Decision

1. **Agents of an enabled plugin load, and are read-only by mechanism.** A plugin is loaded only when the user enabled it for the project ([ADR-0053](./0053-plugins-as-local-plugin-loader.md)).
   - **The dispatch asks.** Plugin agent types are not on the list of types that start freely, so the gate answers `confirm`: `gated` mode shows a card, `auto` and `full` run it. There is no list per plugin.
   - **The agent cannot change anything.** Each of its calls carries an agent id, so `Edit`, `Write`, `NotebookEdit`, a shell command that is not a proven read, and an MCP tool that asks are refused ([ADR-0030](./0030-dynamic-workflows-read-only-fan-out.md)).
   - It analyses and proposes. The main session makes the changes.
2. **Plugin hooks are never loaded.** MARVIN runs a copy of the plugin. The copy holds only the parts of [ADR-0053](./0053-plugins-as-local-plugin-loader.md), rule 4. It has no `hooks` folder and no `hooks` key in the manifest, and hooks are removed from the header of every Markdown file and of every command written into the manifest: skills, commands and agents can name hooks there. In such a header only keys written as a plain word stay; YAML has many ways to write `hooks`. If the manifest cannot be read, held or written again, the plugin is not used. This is not waiting for a later version: loading a plugin's hooks needs a new decision, with a permission per plugin and a sandbox.
3. **No code for one vendor.** A service integration comes as a plugin through this path, not as a server built into MARVIN.

## Consequences

- An agent whose purpose is to write, such as one that generates patches, can only report what it would change.
- Nobody checks the quality of plugin agents. A bad one costs a dispatch, not the workspace.
- In `auto` and `full` a plugin agent starts without a question.
- The Plugins pane shows that a plugin has hooks and that MARVIN does not run them.
- Hooks in the user's own Claude Code settings are not covered here ([ADR-0118](./0118-one-prompt-per-session-and-settings-isolation.md)).

## Where it is enforced

- `rust/settings/src/plugin_loader.rs`: `clean`, `strip_headers`, `stage_sanitised`, `load_enabled`. Tests: `rust/settings/tests/plugins.rs`, `rust/settings/tests/safety.rs`.
- `rust/policy/src/policy.rs`: `SANCTIONED_SUBAGENT_TYPES`; an unknown type is `confirm`. `rust/policy/src/gate.rs`: `classify_tool_call`.
- `macos/MARVIN/PluginsPane.swift`: what a plugin brings, and the part that is refused.
- `rust/context/src/texts.rs`: `CORE_BEHAVIOR` ("Subagents").

## Alternatives not taken

- **Write permission per plugin:** it brings back parallel writers on one tree.
- **A read-only kind of hook:** there is none; a hook that sits on every call can change it.

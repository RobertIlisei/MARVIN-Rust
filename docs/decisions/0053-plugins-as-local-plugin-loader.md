# ADR-0053 — Plugins are on per project, and MARVIN loads its own copy

**Status:** Accepted · **Date:** 2026-07-23

## Context

Users install Claude Code plugins for all their projects. A plugin brings skills, commands, agents, MCP servers and hooks: text, tools and programs from somebody else. If every installed plugin ran in every MARVIN turn, one project would get the tools of another, each turn would grow, and foreign hooks would sit between the model and MARVIN's checks.

## Decision

**What loads**

1. **Installed is not active.** Installed plugins are read from `~/.claude/plugins/installed_plugins.json`, the same registry that Claude Code writes. A plugin is loaded only when `enabled` in `<project>/.marvin/plugins.json` names it. No file, a damaged file or an empty list: nothing loads.
2. **The project must be registered** in MARVIN, or nothing loads.
3. **Plugins that the user switched on in Claude Code stay off in MARVIN.** All of them are set to `false` for each turn, so only this file decides ([ADR-0118](./0118-one-prompt-per-session-and-settings-isolation.md)).
4. **MARVIN loads a copy that holds only the parts it knows, never the installed folder.** The copy is `.marvin/plugins-stage/<name>.<key>/<name>`. The `claude` program starts or reads more in a plugin than MARVIN uses, and a later version may add to it, so the list says what goes in and not what stays out:
   - the folders `skills`, `commands` and `agents`, `.mcp.json`, a `SKILL.md` at the top, and the folders and files that the manifest names for these;
   - the files at the top that one of those names with `${CLAUDE_PLUGIN_ROOT}/…` or by a way up (`../`), and what these name in turn. When a server runs from the plugin's folder, also what such a program needs and does not name: its package files, `node_modules`, `src`, `lib`, `dist` and the like;
   - a manifest that MARVIN writes itself, with the fields that only describe the plugin, `skills`, `commands`, `agents`, `mcpServers` and `userConfig`.

   Everything else stays out: hooks, language servers, monitors, `bin/`, output styles, themes, workflows, channels, dependencies on other plugins, `settings.json`, and every name MARVIN does not know. None of the places the program reads by itself comes in because a file names it. A server in an MCP bundle (`.mcpb`, `.dxt` or an address) stays out too: MARVIN cannot say what it starts. Folders named `hooks` or `.git` are left out at any depth, and hooks in the headers of skills, commands and agents are removed. The same cleaning runs again before a copy is used a second time. A changed plugin gets a new key and so a new copy. A copy that was not used for a day is removed.
5. **A plugin that cannot be copied safely is not loaded:** a name with a slash or a dot segment, a folder of the copies, `.claude-plugin` or the manifest that is a link out, and a manifest that MARVIN cannot read, hold or write again. The program reads more JSON than MARVIN can hold, and would run the hooks in it. A plugin without a manifest is fine. The reason goes with the turn's list of plugins that were left out.
6. **Skills, commands and agents come from the copy.** Agents only read, and hooks are never loaded ([ADR-0054](./0054-plugin-agents-read-only-hooks-stay-stripped.md)).
7. **MCP servers of the plugin are added to the turn,** from `mcpServers` in its manifest or from its `.mcp.json`. When two plugins name the same server, the first one counts. **A server under a name of MARVIN's own is refused,** `playwright` included, also while the browser server is switched off. Names are compared the way the gate reads tool names. `GET /api/plugins` lists them in `refusedServers`, and the Plugins pane shows them. `leftOut` in the same answer names the parts of rule 4 that stay out, or why the whole plugin does; hooks have a field of their own, `hasHooks`.

**What its tools may do**

8. **Every tool of a foreign MCP server asks** (`confirm`). A plugin server cannot get the trust of MARVIN's own servers by taking their name: the gate looks at where the server comes from ([ADR-0117](./0117-mcp-trust-by-provenance.md)). A subagent may not use a tool that asks.

**How plugins get there**

9. **The Plugins pane lists, switches, installs and updates.** `GET /api/plugins` shows the installed ones and the catalogs of the marketplaces known on this machine, without network. `POST /api/plugins` writes the list of the project, at most 16 KB. Only the user does that: in an engine that has the app's key, a request without it is refused. `POST /api/plugins/install` clones, checks and copies a plugin to `~/.claude/plugins/cache/<marketplace>/<plugin>/<version>` and registers it, with the same rules as for skills ([ADR-0039](./0039-fetch-skills-from-git.md)). Nothing is run by the install.
10. **An install in Claude Code or in MARVIN is seen by both.** MARVIN changes only the entries of the plugin it installs or updates, and keeps every field it does not know. Updates have a record of their own ([ADR-0154](./0154-library-updates-are-found-shown-and-swapped-in-one-step.md)). A registry that it cannot read is never written over.
11. **What MARVIN itself leaves out is named with the reason:** a plugin that is not installed or that rule 5 refuses, and a server that rule 7 refuses. It is a row in the chat, once per session and again when it changes.
12. **A copy that the `claude` program could not load is reported** as a row in the chat and in the telemetry (`plugin.load_error`).

## Consequences

- Switching a plugin on is a decision per project. The file can be committed, and then holds for everybody who has installed the plugin.
- An MCP server of a plugin is a program that starts with every turn of the project. The confirm is about its tools, not about its start. In `auto` and `full` mode the confirm does not stop the call ([ADR-0015](./0015-auto-mode-policy-floor-and-audit-log.md)).
- The MCP server is started as the plugin declares it, not from the cleaned copy.
- A plugin that needs one of the parts that stay out works without it. A server that needs a file nobody names, and that is not one of the usual names, does not start.
- A line in a skill or a command that runs a shell command when it is called (`` !`…` ``) is switched off for the whole turn, not cut out of the copy ([ADR-0118](./0118-one-prompt-per-session-and-settings-isolation.md)).

## Where it is enforced

- `rust/settings/src/plugin_loader.rs`: `load_enabled`, `staged_copy`, `clean`, `user_plugins_off`. `rust/settings/src/plugin_parts.rs`: the list of parts. `rust/settings/src/plugin_installer.rs`, `rust/settings/src/registry.rs`.
- `rust/runner/src/run.rs`: `set_up` adds the copies and the servers, `left_out` is rule 11. `rust/policy/src/policy.rs`: `mcp_tool_policy`.
- `macos/MARVIN/PluginsPane.swift`; `macos/MARVINLogic/SystemNotice.swift` for rules 11 and 12.
- Tests: `rust/settings/tests/plugins.rs`, `rust/settings/tests/safety.rs`.

## Alternatives not taken

- **Name what stays out:** the program learns new parts, and the first plugin with one of them would start it unseen.
- **Let the program load the user's plugin settings:** it brings permissions, hooks and instruction files that MARVIN keeps out on purpose.
- **All installed plugins active, with a list of exceptions:** a new plugin would run in every project before anybody decided it.
- **Trust MCP tools that MARVIN does not know:** then a plugin's tools would run without a question even in `gated` mode.

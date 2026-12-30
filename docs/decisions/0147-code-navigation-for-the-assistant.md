# ADR-0147 — The assistant can ask language servers

**Status:** Accepted · **Date:** 2026-12-27

## Context

The graph knows where something is and what touches it. It does not know types, overloads or names that are exported again. A language server does. The `claude` program has a tool for this, `LSP`, that stays unused until a plugin names a server.

A language server is also a program that reads the project and in part obeys it. A project is written by whoever wrote it. If the project could choose which program starts, opening a cloned repository would be enough to run its code.

## Decision

1. **MARVIN uses the tool of the `claude` program.** It writes a plugin, `marvin-code-nav`, into its own data folder and gives it to each tab turn. The tool only reads: definition, references, hover, symbols, implementations and calls.
2. **The plugin names a launcher and not the server.** The launcher keeps the limits:
   - at most 4 servers on the machine at once (`MARVIN_CODE_NAV_MAX`, 1 to 16);
   - a server stops after 10 minutes without use (`MARVIN_CODE_NAV_IDLE_MS`), together with the processes that it started;
   - when it refuses or fails, that one `LSP` call fails and the turn goes on.
3. **The project never chooses the program.** A server is looked for on the engine's `PATH` and in a few known folders. Skipped are relative folders, every `node_modules/.bin`, and everything inside the project or the tab's tree, also through a link.
4. **The environment is a short list,** taken from the engine and never from the turn, because the turn has the project's own variables. A value that points into the project is dropped. No token is passed on.
5. **What a server would run on its own is switched off where it can be:**
   - `typescript-language-server` gets a `tsserver` outside the project, or is not offered, and does not download types;
   - `rust-analyzer` runs no build scripts, no macros and no check on save;
   - `gopls` downloads no toolchain and no modules and does not use cgo;
   - `pyright` starts Python without the project on its path;
   - `clangd` reads no configuration of the project.
6. **The launcher does not start a server beside a file that names a program for it:**
   - for `sourcekit-lsp`: `buildServer.json`, `.bsp/*.json`, `.sourcekit-lsp/config.json`, and a `compile_commands.json` with a compiler that is relative or inside the project, or that cannot be read;
   - for `rust-analyzer`: `rust-analyzer.toml`, `.rust-analyzer.toml`, and a `rust-toolchain` file with a `path`.
   It looks in the tree, and from a worktree up to the project folder. When the tree is too large to look through, it refuses.
7. **The servers** are `sourcekit-lsp`, `typescript-language-server`, `pyright`, `gopls`, `rust-analyzer` and `clangd`, each when it is installed. `jdtls` is offered only when `MARVIN_CODE_NAV` names it, because opening a Java project runs its build.
8. **The switch is `MARVIN_CODE_NAV`:** off, or a list of servers. It is read from the environment of the engine, which a project cannot set.
9. **The rules about the graph stay as they are** ([ADR-0060](./0060-graph-drift-nudge-rearm-graphify-first.md)). An `LSP` call is never refused by them and never counted as a read. It does not count as asking the graph either. The files that it names count as places the graph pointed to ([ADR-0124](./0124-shell-reads-worktree-graphs-and-a-seeded-plan-spine.md)).
10. **It is allowed in every mode and to subagents,** because it only reads.

## Consequences

- MARVIN can follow a name through types, where the graph would only guess.
- The launcher needs Node. The app brings one. An engine that runs without the app and finds no Node on its `PATH` offers no code navigation.
- **Limit:** some servers evaluate project code, because they need the build to know the types. `sourcekit-lsp` evaluates `Package.swift` and prepares the package, and writes `.build/`; `clangd` writes `.cache/clangd/`. This also happens in a turn that only reads.
- The files of rule 6 are checked when a server starts, not while it runs.
- In a fresh worktree the first answers can be incomplete until the server has its index. Each worktree has its own.
- A plugin that the user switched on and that brings its own language server is not covered.
- The editor has its own connection. There the user can allow the programs of a project ([ADR-0099](./0099-lsp-client-for-live-diagnostics.md)).

## Where it is enforced

- `rust/context/src/code_nav.rs`: the servers, where they are looked for, their environment and settings. `rust/context/src/texts/launcher.mjs`: the launcher.
- `rust/policy/src/reserved_env.rs`: the names of variables that choose a program. `rust/policy/src/gate.rs`: `HARMLESS_BUILTIN_TOOLS`.
- `rust/app/src/turn/around.rs`: the plugin in each turn. `rust/runner/src/agents.json`: the scout and the advisor.
- Tests in `rust/context/tests/plugins.rs`: `code_navigation_switch`, `the_project_never_chooses_the_binary`, `typescript_from_outside_and_no_config_from_the_project`, `a_server_gets_no_secret_and_nothing_from_the_project`, `the_launcher_does_not_start_on_a_project_that_names_programs`.

## Alternatives not taken

- An own connection of the engine to the servers: a second client to write and to keep, for a tool that exists.
- Look in the project first, as the editor does: that is code from the repository.
- Switch off the background index of `sourcekit-lsp`: "no references" would then be the answer when nothing was built yet.

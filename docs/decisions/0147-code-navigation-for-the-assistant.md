# ADR-0147 — Exact code navigation for the assistant, through language servers

- **Status:** Accepted (2026-12-27)
- **Date:** 2026-12-27
- **Extends:** [ADR-0099](./0099-lsp-client-for-live-diagnostics.md) (the editor's own LSP client), [ADR-0118](./0118-one-prompt-per-session-and-settings-isolation.md) (MARVIN's generated plugins), [ADR-0030](./0030-dynamic-workflows-read-only-fan-out.md) (the subagent read-only invariant)

## Context

The graph answers "where is it and what touches it" from an AST. It does not resolve types, overloads or re-exports. The Swift app has an LSP client, but only for editor diagnostics; the model got nothing from it.

Claude Code has a built-in `LSP` tool that stays inactive until a plugin names a language server. Checked live on 2026-12-27 with the bundled CLI (2.1.354, Agent SDK 0.3.354), a plugin passed through `plugins:`, the machine's login and a fake server: `LSP` was listed in `system/init` (deferred, loaded with `ToolSearch`), `goToDefinition` returned the server's answer, the server was started on first use with the session's `cwd` as its working directory and stopped with the session. No environment flag was needed. The server also inherited the CLI's `CLAUDE_*` variables, including a messaging token.

## Decision

1. **Use Claude Code's tool, not a second MCP client.** MARVIN generates a plugin, `marvin-code-nav`, under `<MARVIN_DATA_DIR>/code-nav/plugins/<content hash>/` and passes it with its other plugins. The tool offers only read operations (definition, references, hover, document and workspace symbols, implementations, call hierarchy); diagnostics arrive after the model's edits. There is no rename or code action.
2. **What Claude Code cannot do is done by a launcher** the plugin names instead of the server (`code-nav-launcher.ts`): at most 4 servers on the machine (`MARVIN_CODE_NAV_MAX`, 1 to 16; pid files under `code-nav/slots`), stop after 10 idle minutes (`MARVIN_CODE_NAV_IDLE_MS`), a process group so children go with it, and the environment below. A refusal or a failure is an error result on one `LSP` call, never a broken turn.
3. **The project never chooses what runs.**
   - A server is resolved from the sidecar's `PATH` and well-known directories only. Relative entries, any `node_modules/.bin`, and anything inside the project or the tab's tree, as written or through a link, are skipped.
   - No project config file is read by MARVIN for this.
   - The server's environment is built from the sidecar's own, from a short list of names, never from the turn's (which carries the project's `worktree.json` `env`). Values pointing into the project are dropped. No tokens.
   - `typescript-language-server` gets an explicit `tsserver.path` outside the project, or is not offered; automatic type download is off.
   - The launcher refuses to start beside a file a server would obey: `buildServer.json`, `.bsp/*.json`, `.sourcekit-lsp/config.json`, a `compile_commands.json` naming a compiler inside the project (sourcekit-lsp); `rust-analyzer.toml`, a `rust-toolchain` file with a `path` (rust-analyzer). `clangd` runs with `--enable-config=false` and without `--query-driver`.
   - rust-analyzer runs with build scripts, proc macros and check-on-save off; gopls with toolchain and module downloads and cgo off; pyright with `PYTHONSAFEPATH`.
4. **Servers:** sourcekit-lsp, typescript-language-server, pyright, gopls, rust-analyzer, clangd, each only when installed. **jdtls is opt-in** (`MARVIN_CODE_NAV` must name it): importing a Java project runs its Gradle or Maven build.
5. **Switch:** `MARVIN_CODE_NAV=off`, or a comma list of server ids. It is read from the sidecar's environment, which a project cannot set.
6. **Graphify first is unchanged.** A navigation call is a precise lookup, not a file read: it is never refused and never counted as a read or a drift charge. It does not count as a graph call either, so it cannot discharge graphify-first. The files its answer names become graph pointers ([ADR-0124](./0124-shell-reads-worktree-graphs-and-a-seeded-plan-spine.md)).
7. **Subagents may use it.** `LSP` is in `HARMLESS_BUILTIN_TOOLS`: allowed in the main loop, in Ask and Plan, and to a subagent.

## Rejected

- **An in-process MCP server with its own LSP client.** It would give an on-demand diagnostics call and finer lifecycle control, for a protocol client to write and keep. The launcher covers the bounds; the built-in tool works.
- **Resolving project-local servers first**, as the editor does (ADR-0099): that is code from the repository.
- **Turning sourcekit-lsp's background indexing off.** Without it `findReferences` returned nothing on an unbuilt fixture, which reads as "no callers".

## Consequences

- Language servers analyse project code, and some evaluate it. sourcekit-lsp evaluates `Package.swift` and prepares the package in the background (macros and build plugins run under SwiftPM's sandbox) and writes `.build/`; clangd writes `.cache/clangd/`. This also happens on a read-only turn.
- The start-up checks run when a server starts, not while it runs. sourcekit-lsp 6.4 also ignores workspace configuration from a client with no trust prompt; older versions may not.
- The first answer in a fresh tab worktree can be incomplete while the index builds, and each worktree has its own index.
- A launcher that finds no free place makes that `LSP` call fail; the model falls back to the graph and reading.
- A Claude Code plugin the user opted into that ships its own language server is not covered by any of this.
- The editor's client (ADR-0099) is unchanged and still resolves project-local binaries first.

## Scope of Done

- [x] With sourcekit-lsp installed, a definition in another file of a small Swift package is found through the generated launcher (test).
- [x] A server inside the project, linked into it, on a relative `PATH` entry or in `node_modules/.bin` is never offered (tests).
- [x] A server's environment holds no secret and nothing from the turn (tests).
- [x] Each file in decision 3 stops the start (tests).
- [x] The cap, the idle stop and the release of a place work with a fake server (tests).
- [x] `claude plugin validate` accepts the generated plugin.
- [ ] A live turn in the installed app calls `LSP` against sourcekit-lsp.
- [ ] typescript-language-server, pyright, gopls, rust-analyzer and jdtls run against real installs (none is installed on the build machine).

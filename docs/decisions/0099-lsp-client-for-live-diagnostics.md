# ADR-0099 — The editor gets its problems from language servers

**Status:** Accepted · **Date:** 2026-08-31

## Context

A checker that runs from the command line reads the files on disk and takes seconds or minutes. It cannot say anything about the text that is being typed, and it goes on reporting an error that the user has already fixed in the editor. A list that is wrong and looks certain is worse than an old one.

A language server knows the open text and answers while the user types, with exact ranges. But it only knows well what is open. It does not say that a module elsewhere has stopped compiling.

## Decision

1. **Both are kept.** The language server is responsible for open files, the command line checkers of the Problems pane for the whole project. Both fill one list, in which the same problem appears once and each entry names its source.
2. **The app holds the connection, not the engine.** The text of the editor is in the app, and each change of it goes straight to the server.
3. **Six servers are known:** `sourcekit-lsp`, `typescript-language-server`, `gopls`, `rust-analyzer`, `clangd` and `pyright`. A server starts when the first file of its language is opened, once per language and project. When another project is opened, the servers of the old one end.
4. **The whole text is sent on a change,** 150 ms after the last key. Sending only the differences is faster, and it is where client and server get out of step.
5. **A failure is shown as an entry in the list.** A server that is not installed or stops is named there. No entries must mean no problems.
6. **After three crashes a server is not started again** for that project.
7. **MARVIN never installs a server, and a project never brings one unasked.** Servers and checkers are looked for outside the project. One that lies inside it, `node_modules/.bin` included and also through a link, runs only after the user allowed it for this project in the Problems pane. The answer is kept in the app's own preferences, never in a file of the project.
8. **"Go to Definition" uses the same connection** and is offered only when a server is ready.
9. **The reading of the protocol is logic without a view** and lives in `MARVINLogic` ([ADR-0022](./0022-context-pressure-observability-and-session-hygiene.md)). One wrong byte in a header stops the stream without an error, so this part is tested without a server.

## Consequences

- Problems appear while typing, at the right place in the text.
- Each language of an open project can cost a process that stays.
- What the user sees depends on which servers are installed.
- A project whose checkers come only with its own packages shows no problems until the user allows them. The pane says so.
- **Limit:** a server gets the environment of the app, without the keys of MARVIN and of the model. And a server from outside the project can read files of the project that say what to run: `sourcekit-lsp` evaluates `Package.swift` and `buildServer.json`.
- A file that is opened while its server is still starting is announced when the server is ready, with the text it has then.
- Quick fixes, renaming, completion and hover are not offered.

## Where it is enforced

- `macos/MARVIN/LSPClient.swift`: one connection, the crash limit. `macos/MARVIN/LSPService.swift`: the servers and the open files.
- `macos/MARVIN/FileViewerView.swift`: opening, changing and closing. `macos/MARVIN/Bridge.swift`: `applyLSPDiagnostics`. `macos/MARVIN/DiagnosticsService.swift`: `dedupeAndSort`, and where a program is looked for.
- `macos/MARVINLogic/ProjectPrograms.swift`: which programs belong to the project; the suite `project-programs` in `macos/MARVINTests/main.swift`.
- `macos/MARVIN/CommandRegistry.swift`: "Go to Definition".
- `macos/MARVINLogic/LSPMessageFraming.swift`, with tests in `macos/MARVINTests/main.swift`.

## Alternatives not taken

- Send the text through the engine: one more process between a key and its answer.
- Only the syntax errors of the highlighter: those are the ones the user sees anyway. The useful ones need the types.
- Only language servers: nobody would check the files that are not open.

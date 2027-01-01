# The MARVIN app

The window of MARVIN: a native macOS app in SwiftUI and AppKit, with Metal for
the brain. It shows and asks. Turns, permissions, git, files and sessions are
the work of the engine in [`rust/`](../rust), a program of its own called
`marvin-engine`. The two talk over HTTP and server-sent events on
`127.0.0.1:3030` ([ADR-0016](../docs/decisions/0016-native-app-and-local-engine.md)).

```
MARVIN.app  ── HTTP, server-sent events ──▶  marvin-engine  ── JSON lines ──▶  claude
```

The app starts the engine from its own bundle, restarts it when it stops, and
ends it when you quit ([ADR-0023](../docs/decisions/0023-engine-bundled-in-the-app.md),
[ADR-0142](../docs/decisions/0142-the-app-restarts-its-engine.md)). It shares no
code with it.

How to build it, run its tests and check its screens is in [BUILD.md](./BUILD.md).

## What is where

| Path | Content |
|---|---|
| `MARVIN/` | The app: views, services that call the engine, resources |
| `MARVINLogic/` | Decisions that need no window, so that tests can reach them |
| `MARVINTests/` | The test program. It tests `MARVINLogic` and scans the sources of the views for the design rules |
| `Vendored/` | Three syntax grammars that cannot be used as packages (Markdown, Python, YAML) |
| `Package.swift` | The package for `swift build` and the tests |
| `project.yml` | The project for Xcode, made by XcodeGen. Both files name the same packages; change them together |

In names, "sidecar" means the engine: `SidecarManager.swift` starts it, and its
log is `~/Library/Logs/MARVIN/sidecar.log`.

## Libraries

The editor's text view is [STTextView](https://github.com/krzyzanowskim/STTextView).
Its licence is GPLv3 or a commercial one, not MARVIN's MIT licence. The syntax
colours come from tree-sitter, the terminal's drawing from
[SwiftTerm](https://github.com/migueldeicaza/SwiftTerm).

## Rules for a change

- A decision that needs no window goes into `MARVINLogic`, with a test.
- Text sizes, colours and the structure of panes follow [DESIGN.md](../DESIGN.md) and the [pane standard](../docs/design/pane-standard.md). Scans in the tests hold them.
- Every view is listed in the [screen inventory](../docs/design/screen-inventory.md).
- Layout problems are measured, not guessed ([AGENTS.md](../AGENTS.md#measure-before-theorising)).

# ADR-0020 — Editor, preview and graph inside the window

**Status:** Accepted · **Date:** 2026-05-17

## Context

Next to the chat the user reads and changes code, looks at a running page and follows the code graph. Each of these is a large component that others have already written.

## Decision

1. **One component for each job, native where one exists.** The editor uses AppKit's `NSTextView` ([ADR-0160](./0160-the-editor-is-nstextview-on-textkit-1.md)) and Tree-sitter grammars; the terminal uses SwiftTerm ([ADR-0078](./0078-pty-terminal-in-process.md)). Grammars and terminal are Swift packages.
2. **Highlight queries are copied into the app,** because a package's own resources cannot be found from the app in both kinds of build.
3. **A language gets a grammar when its package builds as a dependency.** Python and Markdown do not, and are highlighted by patterns.
4. **The file tree can create, rename, move and delete.** The engine does it and asks for a confirm token where that is needed ([ADR-0008](./0008-user-initiated-write-channel.md)).
5. **The preview pane and the graph pane show web documents** ([ADR-0021](./0021-no-web-view.md) says why these two may). The graph page is served with a sandbox that allows scripts and nothing else.

## Consequences

- A language without a grammar loses precision, not colour.

## Where it is enforced

- `macos/Package.swift`, `macos/MARVIN/Resources/Queries/README.md`, `macos/MARVIN/SyntaxHighlighter.swift`, `macos/MARVIN/RegexHighlighter.swift`, `macos/MARVIN/FileViewerView.swift`, `macos/MARVIN/FileTreeView.swift`, `macos/MARVIN/PreviewPaneView.swift`, `macos/MARVIN/GraphPaneView.swift`.
- `rust/graph/src/routes.rs` (`content-security-policy: sandbox allow-scripts`).

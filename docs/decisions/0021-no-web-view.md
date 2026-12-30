# ADR-0021 — No part of MARVIN's interface is a web page

**Status:** Accepted · **Date:** 2026-05-18

## Context

A window that is half native and half web has two sets of state, two kinds of focus and two themes, and a bridge in the middle that has to keep them equal.

## Decision

1. **Every control, pane and sheet of MARVIN is SwiftUI, AppKit or Metal.**
2. **State belongs to Swift services.** `NativePrefs` writes settings, `ProjectsService` the active project, `BranchService` the branch, `CostService` the cost, and the chat model what the turn is doing. `MarvinBridge` is the one observable object from which the views read; it talks to no page.
3. **Two panes contain a web view, because what they show is a web document and not MARVIN:** the preview of the user's own page, and the graph that graphify writes as HTML.

## Consequences

- One theme, one focus order, one set of shortcuts, and VoiceOver sees the whole window.
- A new view reads from the bridge or from a service. It does not keep a copy.

## Where it is enforced

- `macos/MARVIN/Bridge.swift`, `macos/MARVIN/NativePrefs.swift`, `macos/MARVIN/ProjectsService.swift`, `macos/MARVIN/BranchService.swift`, `macos/MARVIN/CostService.swift`.
- `macos/MARVIN/PreviewPaneView.swift` and `macos/MARVIN/GraphPaneView.swift` are the only panes with a `WKWebView`. No check prevents a third.

# IDE parity — menu bar comparison

A menu-by-menu comparison of MARVIN with Antigravity IDE, a VS Code fork, so it doubles as a VS Code and Cursor comparison. First made 2026-08-31. Statuses rechecked against the code on 2026-12-27.

✅ shipped · 🟡 partial · ⬜ not started · 🚫 not planned, with the reason.

"Needs LSP" means a request over the existing language-server connection ([ADR-0099](../decisions/0099-lsp-client-for-live-diagnostics.md)) plus UI. "Needs DAP" means a Debug Adapter Protocol client, which MARVIN does not have.

Keys are listed in [Keyboard shortcuts](./shortcuts.md).

## File

| Item | Status | Note |
|---|---|---|
| New Text File | ✅ | Asks for a path at the project root. There are no untitled buffers. |
| New File… | 🟡 | From the file tree; no separate menu entry. |
| New Window, profiles | 🚫 | MARVIN has one main window and no profiles. |
| Open / Open Folder, Open Recent | ✅ | |
| Workspaces, Add Folder to Workspace | 🚫 | One project root at a time. |
| Save / Save As | 🟡 | Save works. No Save As. |
| Save All, Auto Save | ✅ | Auto save is off by default and keeps the on-disk conflict check. |
| Revert File | ✅ | Asks first. |
| Close Editor, Close All Editors | ✅ | |
| Reveal in Finder, Copy Path | ✅ | |
| Share | 🚫 | |

## Edit and Selection

Undo, redo, cut, copy and paste come from AppKit.

| Item | Status | Note |
|---|---|---|
| Find, next, previous | ✅ | |
| Find in Files | ✅ | Search pane. |
| Replace in Files | ✅ | Search pane, with a confirmation. It cannot be undone from there. |
| Toggle line and block comment | ✅ | |
| Move line, copy line, duplicate selection | ✅ | |
| Expand and shrink selection | ✅ | Based on brackets and lines, not syntax trees. |
| Multiple cursors, column selection | ⬜ | |
| Emmet | 🚫 | |

## View

| Item | Status | Note |
|---|---|---|
| Command Palette | ✅ | Built on the command registry. |
| Appearance | 🟡 | Theme toggle only. |
| Editor layout, split editors | ⬜ | One editor column. |
| Explorer, Search, Source Control | ✅ | |
| Extensions | 🚫 | Skills and Plugins panes instead ([ADR-0053](../decisions/0053-plugins-as-local-plugin-loader.md)). |
| Problems, Terminal | ✅ | Plus the knowledge graph and browser preview. |
| Output, Debug Console | ⬜ | |
| Word Wrap | ✅ | |

## Go

| Item | Status | Note |
|---|---|---|
| Back / Forward | ✅ | |
| Last edit location | ⬜ | |
| Go to File, Go to Symbol in Workspace | ✅ | Symbols come from the knowledge graph. |
| Go to Symbol in Editor | ⬜ | Needs LSP. |
| Go to Definition | ✅ | Over LSP, when a language server is ready. |
| Declaration, type definition, implementations, references | ⬜ | Needs LSP. |
| Go to Line/Column, Go to Bracket | ✅ | |
| Next / previous problem and change | ✅ | |

Diagnostics are also underlined in the editor.

## Run

| Item | Status | Note |
|---|---|---|
| Debugging, stepping, breakpoints, launch configurations | ⬜ | Needs DAP, and an ADR first. |

The Run menu holds what MARVIN can run today: build task, diagnostics, the active file, stop session and audit session.

## Terminal

| Item | Status | Note |
|---|---|---|
| New terminal | ✅ | Several tabs per project. |
| Split terminal | ⬜ | |
| New terminal window | 🚫 | Single window. |
| Run build task | ✅ | Finds tasks in `package.json`, `Makefile`, `Package.swift` and `Cargo.toml`. |
| Run active file | ✅ | For languages that can run a single file. |
| Run selected text, running-task management, task configuration | ⬜ | |

## Help

| Item | Status | Note |
|---|---|---|
| Show all commands | ✅ | Command Palette. |
| Keyboard shortcuts | ✅ | |
| Welcome | 🟡 | Help ▸ Show Onboarding. |
| Report an issue, project page | ✅ | Links to GitHub. |
| Diagnostics | ✅ | Copy App Diagnostics. |
| Walkthroughs, playground | 🚫 | |
| Developer tools | 🚫 | No web view. |
| Process explorer | ⬜ | |

## Biggest gaps

1. Language-server features beyond diagnostics and definition: references, hover, symbols, quick fixes.
2. Multiple cursors.
3. Split editors.
4. Debugging.

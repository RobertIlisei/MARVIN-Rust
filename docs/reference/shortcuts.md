# Keyboard shortcuts

Most commands are defined in [`CommandRegistry.swift`](../../macos/MARVIN/CommandRegistry.swift), which feeds the menu bar, the Command Palette (`⇧⌘P`) and the Keyboard Shortcuts window (`⌘/`). Commands without a key are in the menus and the palette.

`⌘` Command, `⇧` Shift, `⌥` Option, `⌃` Control.

## Files and tabs

| Keys | Action |
|---|---|
| `⌘O` | Open Project |
| `⌘N` | New text file |
| `⌘S` | Save the active file |
| `⌥⌘S` | Save all |
| `⌘W` | Close the active editor tab |
| `⌥⌘R` | Reveal the project in Finder |
| `⌥⌘T` | Open Terminal.app at the project folder |
| `⇧⌘N` | New chat session |
| `⌃⌘N` | New isolated tab (own worktree and branch) |
| `⌥⌘N` | New chat in the shared checkout |
| `⇧⌘[` / `⇧⌘]` | Previous / next session |
| `⌥⌘]` | Next tab that needs you |
| `⌘0` | Show the main window |

## View

| Keys | Action |
|---|---|
| `⇧⌘P` | Command Palette |
| `⌘B` | File tree |
| `⇧⌘F` | Search in files |
| `⌃⇧S` | Source control |
| `⌘J` | Open or close the bottom panel |
| `` ⌃` `` | Terminal tab |
| `⇧⌘M` | Problems tab |
| `⌃⇧G` | Knowledge graph tab |
| `⌃⇧P` | Browser preview |
| `⇧⌘K` | Project backlog |
| `⌥⌘P` | Plans |
| `⌥Z` | Word wrap |
| `⇧⌘T` | Light / dark theme |

Pressing the key of the bottom-panel tab that is already showing closes the panel.

## Go

| Keys | Action |
|---|---|
| `⌘P` | Go to file |
| `⌘T` | Go to symbol in the workspace (uses the knowledge graph) |
| `F12` | Go to definition (needs a language server) |
| `⌃G` | Go to line and column |
| `F8` / `⇧F8` | Next / previous problem |
| `⌃-` / `⌃⇧-` | Back / forward |
| `⇧⌘\` | Go to bracket |
| `⌥⌘↓` / `⌥⌘↑` | Next / previous change |

## Editor

| Keys | Action |
|---|---|
| `⌘'` | Toggle line comment |
| `⌥⇧A` | Toggle block comment |
| `⌥↑` / `⌥↓` | Move line |
| `⌥⇧↑` / `⌥⇧↓` | Copy line |
| `⇧⌘D` | Duplicate selection |
| `⌃⇧⌘→` / `⌃⇧⌘←` | Expand / shrink selection |
| `⌘F`, `⌘G`, `⇧⌘G`, `⌘E` | Find, next, previous, use selection |
| `⇧⌘V` | Markdown preview |

## Run

| Keys | Action |
|---|---|
| `⇧⌘B` | Run build task |
| `⇧⌘.` | Stop the session: turn, background jobs and wakeups |

## Chat

| Keys | Action |
|---|---|
| `↩` or `⌘↩` | Send (goes into the running turn, or waits for the next one) |
| `⇧↩` or `⌥↩` | New line |
| `⌘.` | Cancel the running turn |
| `⇧⌘A` | Attach a file |
| `↑` `↓`, `⇥` or `↩`, `Esc` | In the slash-command popup: move, accept, dismiss |

Confirm cards and question sheets use `⌘↩` for the main action, and `Esc` to cancel where a Cancel button is shown.

## Supervisor

| Keys | Action |
|---|---|
| `⌃⌥⌘S` | Show the Supervisor workspace |
| `⌃⌥⌘.` | Stop everything |
| `⌃⌥⌘P` | Pause / resume |
| `⌃⌥⌘K` | Kill this wake |
| `⌥⌘J` | Go to the next escalation |

## Lists and panes (when focused)

| Where | Keys |
|---|---|
| File tree | Arrows, `Home`, `End` move. `↩` opens a file or expands a folder. `Space` is Quick Look. Rename and Move to Trash (`⌘⌫`) are in the right-click menu. |
| Source control list | Arrows move. `Space` stages or unstages. `↩` opens. `⌘↩` in the commit box commits. |
| Terminal | `⌘K` clears. Other keys go to your shell. |
| Backlog and Plans windows | `⌘F` search, `⌘W` or `Esc` close. |
| Backlog window, narrow | `→` shows the selected item, `⌘[` goes back to the list. |
| Offline screen | `⌘R` retry. |

Standard macOS keys also work: `⌘,` Settings, `⌘Q` Quit, `⌘H` Hide, `⌘M` Minimize, and the usual text editing keys.

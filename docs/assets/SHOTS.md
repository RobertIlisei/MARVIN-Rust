# Pictures still to take

The README and the guides use pictures from this folder. This list says which
pictures are missing and what each must show. When one is taken, add it to the
page named here and delete its entry.

## Rules for every picture

- **Two files each:** `<name>-light` and `<name>-dark`, the same state in both. The brain is the exception, see below.
- **Invented data only.** The project is "Atlas", a small Swift app that counts API usage. No real project, person, path, address or session link. Paths start with `~/Atlas`.
- **The app is called "MARVIN".** No version number in the picture.
- **Nothing half loaded:** no spinner, no "offline", no error, unless the entry asks for it.
- **Models:** the newest names the app offers on the day.
- **Rendered by the snapshot harness** where it can ([screen inventory](../design/screen-inventory.md#how-to-look-at-a-surface)). `MARVIN_SNAPSHOT_README=1` with `MARVIN_SNAPSHOT_VIEW=window-work-area` draws the main window from sample data.
- **Size** is the PNG's size in pixels. The README shows wide pictures at 820 points and narrow ones at 420.

## Pictures that are generated

- **The brain** (`brain/`): `scripts/render-brain/render.sh` draws it with the
  app's own shader, simulation, profiles and colours, compiled from
  `macos/MARVIN/`, in a fixed time step and without a window. Run it again when
  one of those files changes. It needs `swiftc` and `brew install webp`.
  `brain-*` runs through four states and loops, `state-*` shows one state each.
  There is one set for both themes: the brain of the dark theme on a rounded
  panel in the colour of GitHub's dark page (`#0d1117`). There it blends in; on
  the light page it is a dark card. Each has a `-still` for readers who ask for
  less motion.
- **The two drawings** (`gate-*.svg`, `tabs-*.svg`): `python3 scripts/draw-readme-diagrams.py`.
  They are drawings, not pictures of the app, and their alternative text says so.

## Existing pictures

`main-window`, `review-changes`, `practice-rules` and `practice-working` show
the present name and no version. None has to be retaken.

`main-window-brain` and `code-graph` were taken from the running app with an
invented project "Atlas" and a stand-in for `claude`. `main-window-brain` is one
picture for both themes, in the dark theme, like the brain itself.

## 1. `chat-plan-permission`

| | |
|---|---|
| **For** | README, "Chat, plans and permission cards" |
| **Screen** | A chat tab, full height, without the side panes |
| **State** | Agent mode, permissions "asks first", a turn that waits for an answer |
| **Must show** | The message "Add a CSV export to the usage ledger, with a test." The plan strip at "2 of 4 steps": read the ledger (done), add the exporter (done), add the test (in progress), update the README. One permission card with the full command `swift test --filter CsvExportTests`, and its Deny and Allow buttons. |
| **Size** | 1180 × 900 |

## 2. `sessions-parallel-tabs`

| | |
|---|---|
| **For** | README, "Parallel tabs"; [Tabs and sessions](../guides/tabs-and-sessions.md) |
| **Screen** | The Sessions pane on the left, the chat tab strip and one chat beside it |
| **State** | Four tabs, each on its own branch |
| **Must show** | One tab under *Needs you* ("Which date format?"), one under *Working* with its current action, one under *Waiting* on a background job, one under *Finished*. The *Ready to integrate* section with two branches: `add-csv-export`, clean; `rename-models`, conflicts in `UsageLedger.swift`. |
| **Size** | 1180 × 760 |

## 3. `supervisor-workspace`

| | |
|---|---|
| **For** | README, "The supervisor"; [Supervisor](../guides/supervisor.md) |
| **Screen** | The Supervisor workspace: the conversation in the middle, the Tabs list on the right |
| **State** | Shadow, idle, three delegated tabs, a budget with $1.20 of $10 spent |
| **Must show** | The user's question "How is the export coming along?", a short reply, and under it one card that shows the raw act first ("Merge add-csv-export into main") and the recommendation beside it. The tabs with three levels: observe, answer questions, answer confirms. |
| **Size** | 1180 × 760 |
| **Note** | Take it again: the workspace now has screens for mandates and the emergency stop. |

## 4. `skills-library`

| | |
|---|---|
| **For** | README, "Skills and plugins"; [Skills and plugins](../guides/plugins-and-skills.md) |
| **Screen** | The Skills pane at a width that shows list and detail side by side |
| **State** | The Installed tab, one skill selected |
| **Must show** | Two groups, on and off in this project, about eight rows with their switches. The detail of `test-driven-development`: what it is, where it comes from, its actions. "Updates 1" in the tabs. |
| **Size** | 1180 × 700 |

## 5. `costs-and-context`

| | |
|---|---|
| **For** | README, "Costs and context"; [Cost tracking](../operations/cost-tracking.md) |
| **Screen** | The status bar with the cost popover open. A second pair, `context-breakdown`, with the context popover open |
| **State** | A Claude plan login, so the figure reads as an API equivalent and not as a bill |
| **Must show** | Today, 7 days and total; a bar chart of twelve days; two models with their tokens. In the context popover: how full it is in percent, and its parts. |
| **Size** | 420 × 520 each |

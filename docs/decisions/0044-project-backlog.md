# ADR-0044 — The project backlog is a parking lot

**Status:** Accepted · **Date:** 2026-06-19

## Context

During work, MARVIN notices things that are not part of the task: a bug in passing, an improvement out of scope, a blocker. Without a place for them they are forgotten or, worse, done unasked. Memory is not that place, because it holds facts and not work ([ADR-0042](./0042-memory-as-durable-facts.md)).

A list of work that agents take from by themselves would be a different thing: MARVIN is one assistant in a loop with the user ([ADR-0001](./0001-single-assistant.md)). So the backlog is read by the user and by MARVIN, and nothing starts from it by itself.

## Decision

### What it is

1. **One backlog per project**, of actionable work that was put off. Facts go to memory, status to git, decisions to an ADR.
2. **Nothing in it runs by itself.** The session context tells the model that it may propose an item and must not act on one unprompted. Work on an item starts when the user says so: with Plan in the backlog window, or in words. The record of a supervisor that pulls items under the user's policy is [ADR-0139](./0139-supervisor-pull-from-ready-backlog.md); it is not built.

### The files

3. **One file per item**, `.marvin/backlog/<slug>.md`, with its fields in the header. The slug comes from the title, has at most 60 characters and never changes. A file never moves and is never deleted when its item is closed.
4. **`.marvin/backlog.md` is the index of the live items**: high severity first, then the oldest first, with `[?]` for provisional, `[ ]` for open and `[~]` for doing, the severity, the release, what it waits on and the tab that holds it. It also names the number of closed items.
5. **`.marvin/backlog-closed.idx` is the index of the closed items**, newest first. It is derived: it can be deleted and is built again. MARVIN adds it to the repository's `info/exclude`, so it does not show up in git. A closed file that changed is read again.
6. **The project's folder is the one store.** All tools and routes work on the backlog under the project root, never on the copy in a tab's worktree ([ADR-0113](./0113-the-backlog-is-the-shared-task-list.md)).

### The item

7. **Statuses:** `provisional` ([ADR-0047](./0047-backlog-capture-at-discovery.md)), `open`, `doing`, `done`, `dismissed`. The last two are closed. An unknown status reads as `open`.
8. **Severity** is `low`, `medium` (the default) or `high`. The tools refuse anything else. Files with other spellings are read leniently (`med`, `major`, `urgent` and so on), and an unknown value reads as `medium`. `priority` is another name for the field.
9. **Other fields:** `kind`, `blocked` and `blockedOn` ([ADR-0064](./0064-backlog-kind-and-blocked.md)); `release` (free text) and `origin` (where it came from); `relatesTo`, the slug of another existing item; the claim ([ADR-0113](./0113-the-backlog-is-the-shared-task-list.md)); `resolvedBy`, `evidence` and `reopenedAt`; `created` and `updated`.
10. **Limits.** What is over a limit is refused and nothing is written, except for `blockedOn`.

| What | Limit |
|---|---|
| title | 120 characters |
| description (every line that is not a `> ` note) | 2000 characters |
| notes (the `> ` lines) together | 4000 characters |
| `release` | 40 characters |
| `origin` | 80 characters |
| `blockedOn` | 200 characters; longer text is cut, only `backlog_update` refuses it |
| items that are `open` or `doing` | 1000 |

11. **The cap on open items** counts for new items that the user confirmed. A provisional capture passes it, so that a full backlog never loses a finding.
12. **When the notes are full**, the refusal says to file the next point as a new item with `relatesTo`.
13. **`updated` moves** only when the severity, the description or a note changes. A new kind or blocker leaves it alone.

### Getting in

14. **Refused content** in `backlog_add`, looked for in title and body: `not committed`, `not pushed`, `committed/pushed`; `vitest`, `tsc clean`, `eslint`, counts of passed tests, `all tests pass`; `we chose`, `we decided`, `we will use`, `decision:` and `as-built`.
15. **The same title is the same item.** Adding it again updates it. A provisional capture never lowers an `open` or `doing` item, and a field left out keeps its value. Adding a closed item opens it again. An item that another tab is doing is not changed; the answer names the tab.
16. **A near-duplicate is refused.** When a new item is at least 0.75 like a live one, and both titles have at least four significant words, the call is refused and names the item that exists. `force: true` lets it in when the work really is different. The gate also holds for items that the user adds.
17. **Related items are named, never touched.** At 0.5 and above, up to three live items are reported when an item is added and when one is resolved. The score is the share of the shorter title's words that the other one has, plus 0.4 for a shared file name and 0.25 for two or more shared identifiers.
18. **The user adds items** in the backlog window, and can park a finding of a session audit. These are open at once.

### Getting out

19. **`backlog_resolve`** takes `keep` (to `open`), `done` or `dismissed`, and a note. A closed item can be opened again.
20. **A commit can close an item.** The trailer `Fixes-Backlog: <slug>, <slug>` closes the named items once the commit is reachable from the integration branch. That branch is the base most of the project's worktrees were cut from, or else the branch of the checkout.
    - The whole value has to be a list of existing slugs. Otherwise it closes nothing, and it is reported once. `Backlog: <slug>` is a mention and closes nothing.
    - Only `open` and `doing` items are closed. A provisional one waits for the user. The commit must not be older than the item, or than its last reopening.
    - An item that an open tab is doing waits for that tab.
    - The item gets `resolvedBy: derived` and the commit as `evidence`, and the claim is cleared.
    - Nothing is derived during a merge, a rebase or a cherry-pick, on a detached HEAD without a known base, or without git. At most 20,000 commits are read, within 20 seconds, and an answer holds for 10 seconds.
    - `backlog_list` and the start of a session wait for this check; the app's list starts it and does not wait.
21. **Export.** The user can file an item as an issue with `gh issue create`. The item stays open and gets the address as a note.

### Who reads and writes

22. **Tools** (server `marvin-backlog`): `backlog_add`, `backlog_list`, `backlog_claim`, `backlog_update`, `backlog_resolve`, `backlog_groom`. `backlog_update` changes fields and the description and adds dated notes; it cannot change title or slug. `backlog_list` shows the live items, and closed ones only when asked, 50 at a time and at most 200.
23. **Subagents only read.** All tools that write are refused to them, and `backlog_list` is allowed.
24. **What a session gets at its start:** about 1000 tokens of the index, with the rule that it is a parking lot. `backlog_list` has the rest.
25. **Routes:** `GET`, `POST` and `PATCH /api/backlog`, `GET /api/backlog/groom`, `GET /api/backlog/counts` and `POST /api/backlog/promote-issue`. Those that change something need MARVIN's client header, and `POST` and `PATCH` refuse more than 16 KB with 413. The routes read severity leniently.
26. **One set of counts.** The engine watches the folder and sends `backlog.changed` with the counts on the project's announce stream after any change, whoever made it: 300 ms after the last one and at the latest after 1.5 seconds. In the app one store holds the numbers, and every view reads that store.
27. **Links.** MARVIN writes a block below `<!-- marvin:links -->` with links to the decision records and files that the item names and that exist. It is not part of the description and does not count.

### The window (addendum, 2026-12-31)

28. **A window of its own.** The backlog was a sheet over the main window: it blocked the chat, could not be moved, and its smallest size did not hold, so its content was cut off on both sides. It is now a window like any other: title bar, full screen, Window menu, one per app. Its title is the project's name; the counts stand in the tabs below, once. The Plans window is built the same way (`PanelWindow`).
29. **The window decides its size, never the content.** The smallest content is 480 x 400 points, and it holds for whoever sets the frame. The edge across from the one that is dragged stays where it is, at the minimum too. The content is laid out in the width it gets and asks for none.
30. **It adapts, it does not cut.** From 641 points on the list and the detail are side by side, both with a minimum, and a wider window gives its room to the detail. Below that the detail takes the place of the list, with Back; all of a row but its buttons opens the item, and the heading of a group cannot be selected. The toolbar gives up, in this order, the names of its actions, the less used actions (into a menu), and the row of scopes (into a pop-up menu). The search field only gets narrower.
31. **It remembers its size and place**, comes back onto a screen that exists, and follows the open project. Plan on an item sends it to the chat, brings the main window forward and leaves the backlog open.

## Consequences

- Work that was noticed survives the session, with the reason why it was noticed, and closes itself when the fix is merged.
- **The part of the index that a session gets is its end.** The index has high severity first, so a long backlog shows the session its least severe items, while the text says "newest items only".
- The session context still says "add with the user's go-ahead"; the prompt and the tool tell the model to capture at once ([ADR-0047](./0047-backlog-capture-at-discovery.md)). The second is right.
- A revert does not open an item again. A squash that drops the trailer loses the evidence.
- The content check and the duplicate check work on words. Both can be wrong, and `force` or another wording is the way out.
- `POST /api/backlog` does not check the content rules of point 14. They are for the model.
- The locks work inside one engine. Two engines on one project can still overwrite an index, which is then built again.

## Where it is enforced

- `rust/notes/src/backlog/mod.rs`: the item, the limits, adding, resolving, the index, `classify_backlog_text`; `index.rs`: the closed index; `similarity.rs`: duplicates; `derive.rs`: the trailer; `live.rs`: the counts; `links.rs`: the links (all in `rust/notes/src/backlog/`).
- `rust/notes/src/tools/backlog.rs` and `rust/notes/src/tools/backlog.json`: the tools. `rust/app/src/notes.rs`: the routes. `rust/policy/src/policy.rs`: `marvin_tool_refusal`.
- `rust/context/src/project.rs`: `backlog_block`; `rust/context/src/texts.rs`: `BACKLOG` and the prompt's part on the backlog.
- `macos/MARVIN/BacklogPanel.swift`, `macos/MARVIN/BacklogLiveStore.swift`, `macos/MARVINLogic/BacklogCountSourceScan.swift`.
- `macos/MARVIN/PanelWindow.swift`: the window; `macos/MARVINLogic/PanelLayout.swift`: its frame and what it shows at which width. `scripts/panel-window-check.sh` opens it out of sight and checks both.
- Tests: `rust/notes/tests/backlog.rs`, `backlog_index.rs`, `backlog_derive.rs`, `backlog_live.rs` and `backlog_mcp.rs` in the same folder.
- `docs/guides/backlog.md` is the user's guide.

## Alternatives not taken

- Issues in the code host as the store: not every project has one, and a capture must work offline and without an account. Export covers the rest.
- A board with states and owners that agents work through: that is the agent team that MARVIN is not.
- One file for the whole backlog: two tabs would overwrite each other.
- Merge duplicates automatically: a wrong merge loses work without a trace.

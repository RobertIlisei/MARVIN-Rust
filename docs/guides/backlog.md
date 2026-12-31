# Project backlog

The backlog is a per-project list of work that was noticed but not done: a
follow-up outside the current scope, a bug seen in passing, a blocker. It is a
parking lot. Nothing is pulled from it or run on its own.

Facts belong in [project memory](../concepts/memory-and-adrs.md). Status belongs
in git. Decisions belong in ADRs.

## Where it lives

| Path | Content |
|---|---|
| `<project>/.marvin/backlog/<slug>.md` | One item per file. Files never move. |
| `<project>/.marvin/backlog.md` | Index of open items |
| `<project>/.marvin/backlog-closed.idx` | Index of closed items (derived, kept out of git) |

## How items get in

MARVIN files an item with its `backlog_add` tool when it notices something.
Such a capture is **provisional** until you keep or dismiss it, normally at the
end of the turn. You can also add items in the backlog panel (⇧⌘K).

Each item has a kind (`bug`, `feature`, `investigate`, `test`, `docs`,
`chore`), a severity (`low`, `medium`, `high`) and a short body.

Limits are enforced when writing: the title, the description and the dated notes
each have a length cap, and the number of open items is capped. A write over a
limit is refused, not truncated.

## The window

**View ▸ Project Backlog** (⇧⌘K) opens the backlog in a window of its own. It
stays open beside the main window, remembers its size and place, and follows the
project that is open.

- In a wide window the list and the selected item are side by side. Drag the
  line between them; a double-click sets the usual width.
- In a narrow window there is one column. Click an item, or press → on it, to
  read it; **Back** or `⌘[` returns to the list.
- Sort, group and review are in the **More** menu when there is no room for them.
- `⌘F` searches. `Esc` or `⌘W` closes the window.

## Working on an item

- **Plan** on an item starts a plan for it in the open chat, brings the main
  window forward and claims the item for that tab. Other
  tabs see who holds it.
- MARVIN's tools are `backlog_list`, `backlog_add`, `backlog_claim`,
  `backlog_update`, `backlog_resolve` and `backlog_groom`.
- All tabs share the backlog under the project root. The copy inside a tab's
  worktree is stale and MARVIN refuses to read it.

## Closing an item from a commit

End a commit message with a trailer:

```
Fixes-Backlog: <slug>, <slug>
```

When that commit is reachable from the branch your tabs are cut from, the items
are marked done with the commit as evidence. A plain `Backlog:` line is only a
reference and closes nothing.

## Grooming

`/groom` asks for a review: duplicates, stale items, unreviewed captures and
dead file references. It changes nothing. You decide what to act on.

## Related

- [ADR-0044](../decisions/0044-project-backlog.md), [ADR-0047](../decisions/0047-backlog-capture-at-discovery.md), [ADR-0113](../decisions/0113-the-backlog-is-the-shared-task-list.md)

# Chat tabs and the Sessions pane

Each chat tab is one session: one conversation, one posture, one place where
its turns run. Several tabs can work at once. You steer each one.

## Opening a tab

| Command | Shortcut | Where its turns run |
|---|---|---|
| New Session | ⇧⌘N | Your default. Settings ▸ General ▸ "New tabs start on their own branch" (on by default). |
| New Isolated Tab (Own Branch) | ^⌘N | Its own git worktree and branch. |
| New Chat (Shared Checkout) | ⌥⌘N | Your checkout. |

The worktree is created when you send the tab's first message. If it cannot be
created, the tab is refused. It never falls back to the shared checkout. A
folder that is not a git repository gets shared tabs. See
[Worktrees](./worktrees.md).

**Next Session**, **Previous Session** and **Next Tab That Needs Me** move
between open tabs (Window menu and the command palette, ⇧⌘P).

## Posture is per tab

Each tab keeps its own settings. Changing one tab does not change the others.

- **Mode:** Agent, Plan or Ask. See [Workflows](./workflows.md#modes).
- **Permissions:** asks first, auto-approve or full auto. See
  [Confirm gate](../concepts/confirm-gate.md).
- **Executor and advisor model**, **effort**, and **voice**.

The app-wide values are only the defaults a new tab starts from.

## Sending while a turn runs

While a turn is running the Send button reads **Queue**. Your message goes into
the running turn. If that turn cannot take it, for example because MARVIN
started it itself, the message waits and gets the next turn. **Stop** ends the current turn.
**Stop All** (⇧⌘.) ends the turn and also cancels the session's
[background jobs and wakeups](./background-work.md).

## The Sessions pane

The pane (left rail) reads one feed for the whole project. It groups sessions:

| Group | What is in it |
|---|---|
| Needs you | Waiting on a question, a confirm or a decision; paused, interrupted or failed |
| Working | A turn is running |
| Waiting | Waiting on a background job or a wakeup |
| Finished | Done, not yet reviewed |
| Ready to integrate | Closed tabs whose branch holds commits |
| Idle | Open, nothing running |
| History | Older sessions |

A row shows the tab's state, what it is doing, its plan progress and cost.

**A paused tab.** After 8 automatic turns in a row (a job or wakeup that starts
the next turn, and so on) a tab stops and waits for you. Its row says so and how
many plan steps are open. **Continue**, there or over the message box, starts one
turn that goes on with the open work, and the count begins again. It approves
nothing. A message of yours does the same.

"Ready to integrate" rows offer a dry-run verdict, **Sync**, **Merge**,
**Merge All** and **Prepare MR…**. See
[Worktrees](./worktrees.md#integrating-what-the-tabs-produced).

## Closing a tab

Closing never silently drops work. See
[Closing a tab](./worktrees.md#closing-a-tab-and-what-survives).

## Project notices: tell every tab

**Tell every tab…** at the bottom of the Sessions pane posts a short note that
every tab in the project receives with its next turn. Use it for facts about
the environment, for example "the test database is being rebuilt".

- At most 8 live notices, 400 characters each.
- A notice expires after 24 hours by default, 7 days at most. **Retire** removes
  it early.
- They are stored in `<project>/.marvin/notices.json`.
- A notice is information. It is never your consent and never changes a tab's
  scope.

The [supervisor](./supervisor.md) can post notices too. Each one shows its
author.

## One working tree, several tabs

Two shared tabs have one `HEAD`. A command that moves `HEAD` or rewrites history
raises a confirm that names the other live session. You can also give a shared
tab a **lane** (paths it owns); writes outside it confirm. Isolated tabs do not
share a tree, but they still share the machine. See
[A worktree isolates the filesystem, not the machine](./worktrees.md#a-worktree-isolates-the-filesystem-not-the-machine).

## Related

- [Sessions on disk](../operations/sessions.md)
- [Supervisor](./supervisor.md)
- [ADR-0107](../decisions/0107-one-worktree-per-tab-and-a-multi-session-watch.md), [ADR-0108](../decisions/0108-per-session-posture.md)

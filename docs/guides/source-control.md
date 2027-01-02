# Source control and review

Two places show changed files. **Source Control** is git: everything that differs from the last commit. **Review Changes** holds only what the assistant changed in a tab since you last accepted.

## Source Control

Open it in the left rail or with `⌃⇧S`. It has two views.

| View | What it shows |
|---|---|
| The selected tab's checkout | Changed files, the commit box, stashes, and the history as a graph under **Branches and Merges**. The line **Viewing** names the tab, the branch and the folder |
| **Project** | Every worktree, and which branches are ready to merge. It always acts on the project checkout |

The first view follows the tab you select. You can pin it to the project checkout.

### Commit

1. Stage files one by one, or all of them with **Stage All Changes**.
2. Write a message, or let **Generate** draft one from the staged changes. Generate asks a model, which costs a little.
3. Choose **Commit**. The menu beside it has **Commit & Push**, **Commit & Sync**, **Stage All & Commit** and **Commit (Amend)**.

A commit takes what the panel showed you. If the repository changed in the meantime, for example from a terminal, nothing is committed and the panel shows the new state.

### More actions

The `…` menu has fetch, pull, push, publish, branches and stashes. Acts that cannot be taken back ask first and name the folder they act on: discarding changes, deleting untracked files, dropping a stash and **Push (Force with Lease)**. The force push here is yours: the assistant may not force-push in any setting.

Commits and pushes in this pane are your own acts. They do not go through the assistant's [gate](../concepts/confirm-gate.md).

### Bring finished work together

In the **Project** view, a finished branch has **View** and **Merge**. The menu **Integrate** merges all ready branches, oldest first, and stops at the first conflict. Merging is local and pushes nothing. See [Worktrees](./worktrees.md).

## Review Changes

When the assistant has changed files, a strip above the message field counts them. **Review** opens the window.

- Look at each file before and after, side by side or in one column.
- **Accept** keeps a change, and **Reject** puts the earlier text back. Both work for one hunk, one file or all files. Reject goes back to the state before the assistant's edit, not to the last commit, so your own uncommitted work stays.
- **Comment** on a line. Your comments collect until you send them to the tab as one message (`⇧⌘↩`).

To take back the conversation as well, use [Rewind](./rewind.md).

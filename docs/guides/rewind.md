# Rewind

Rewind takes a tab back to the moment before one of your messages: the conversation, the files, or both. Use it when a turn went the wrong way and you want to ask again.

## Use it

1. Point at one of your messages and click the arrow beside it, or right-click the message and choose **Rewind to here…**.
2. Choose **Conversation and files**, **Conversation only** or **Files only**. The sheet lists each file it would restore, and the files it leaves alone with the reason.
3. Click **Rewind**. With the conversation, your message goes back into the message field, so you can change it and send it again.

**Undo Rewind** brings everything back until you send the next message.

Only you can rewind. No tool, skill or supervisor can.

## What it does not touch

- A file that something other than this tab's turns changed: your own save in the editor, another session in the same checkout, or a background job.
- Ignored files, files that hold secrets by their name (such as `.env`), and files over 5 MB.
- Everything outside the checkout: databases, containers, pushed commits.
- The plan, the project memory, the backlog and the costs.

A change that another program makes *while a turn runs* looks like the turn's own, and is put back with it.

## When files cannot go back

- After a commit, checkout or reset since that message. Only the conversation can go back.
- While a turn or a background job of the tab is running.
- While another session works in the same shared checkout.
- For messages older than the last 50 turns of the tab, and after the tab was closed.

The full rules are in [ADR-0144](../decisions/0144-rewind-to-a-message.md).

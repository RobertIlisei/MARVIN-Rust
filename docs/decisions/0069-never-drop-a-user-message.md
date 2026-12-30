# ADR-0069 — A message that was sent is never lost

**Status:** Accepted · **Date:** 2026-08-17

## Context

A session runs one turn at a time. The user writes while a turn runs, while a wakeup or a finished job has started one, or shortly before the app closes. If the message is kept only in the window, or is refused because the session is busy, it is gone without a trace.

A turn that MARVIN started by itself is less urgent than what the user has to say. But a turn that is stopped in the middle of an edit leaves half a change behind.

## Decision

**Taking the message**

1. **`POST /api/chat` answers a message in one of three ways:** it starts a turn, it goes into the running turn ([ADR-0076](./0076-mid-turn-steering-streaming-input.md), `202` `injected-into-turn`), or it is stored to run next (`202` `queued-behind-turn`, with the reason).
2. **A stored message is on disk before the answer.** The file is `<session>.pending.json` in the session's folder under the data folder, written in one step and under one lock. If it cannot be stored, the answer is 500, not a success.
3. **The queue holds 20 messages;** the oldest falls out when a 21st comes. An empty text and an unsafe id are refused. An unreadable file is set aside, and the session goes on.

**Making room**

4. **A turn that MARVIN started gives way to the user,** as long as it has changed nothing. The message is stored first, then the turn is ended with the code `preempted`, then the message starts its turn. A turn that the user started is never ended for this.
5. **A turn that has changed something is left to finish.** The message runs next ("a background turn is mid-write; your message runs next"). What counts as a change: `Edit`, `Write`, `NotebookEdit`, `MultiEdit`, a shell command that the gate cannot prove to only read (`cat a > b` writes), a tool of a server that is not MARVIN's own, a tool that creates, merges or removes a worktree, and every tool that MARVIN does not know. The browser tools that only look do not count.
6. **Only one of the two can win.** Before a call that changes something runs, the turn claims the right to write. If the user's message has ended the turn before, the claim fails and the call is refused.
7. **A supervisor may not end a turn that has written.** It must escalate ([ADR-0127](./0127-a-supervisor-session-oversees-the-tabs.md)).

**Running what waits**

8. **When a turn ends, well or badly, the queue becomes the next turn,** with the settings of the last one, narrowed to what the tab allows. One message is passed on word for word. Several become one text, oldest first, with the note that a later one wins. A message that waited for more than 3 minutes carries its age and the note to check whether it is still needed.
9. **A message that a turn took but never gave to the model goes back to the queue.**
10. **After a restart of the engine** the messages for which a turn had already been ended start by themselves, when the tab is not closed and its checkout exists. All others wait for the next turn of the session.

**Wakeups and jobs**

11. **A wakeup never interrupts.** When the session is busy or being rewound, it is tried again after 20 seconds: at most 60 times for a check-in, and for six hours when it brings the result of a job ([ADR-0120](./0120-stalls-are-the-machine-asleep-and-a-turn-held-by-a-hung-search.md)) or was itself ended for the user. A wakeup that is given up is logged.
12. **What the user's message ended comes back.** The wakeup of a preempted turn is set again for 20 seconds later. A check-in is not, when the ended turn had already set its next one.
13. **Two turns that MARVIN starts are at least 60 seconds apart** in a session.

**In the app**

14. **Only a request that failed keeps the text in the app,** as a chip that the user can remove. A message that the engine took is the engine's.

## Consequences

- The user can write at any time. The worst case is that the message waits for the end of a turn.
- A turn that was started by a wakeup can end without a result; the wakeup comes again.
- A message that is stored may not match the state any more when it runs. That is why its age is said.
- After a restart most waiting messages stay in the queue until somebody writes in that tab again.

## Where it is enforced

- `rust/turns/src/pending.rs`; tests in `rust/turns/tests/pending.rs`.
- `rust/app/src/turn/chat.rs`: `join_running`. `rust/turns/src/registry.rs`: `preempt`, `claim_write`, `is_preemptible`. `rust/policy/src/gate.rs`: `is_mutating_tool_call`, `may_change_something`. `rust/runner/src/gate.rs`: the claim before a call.
- `rust/turns/src/orch.rs`: `drain_queued`, `start_messages_left_by_restart`.
- `rust/followups/src/wakeups.rs`: the limits and `rearm_preempted`. `rust/supervisor/src/policy.rs`: `mid-write`.
- `macos/MARVIN/ChatPreviewView.swift`: `deliver`.

## Alternatives not taken

- **Refuse with "busy":** the user would have to watch for the end and send again.
- **End every running turn for a new message:** half edits.
- **Keep the queue in the window:** it dies with the app.

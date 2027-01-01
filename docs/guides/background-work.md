# Background jobs and wakeups

A turn ends. Anything that must happen later needs a real mechanism, not a
promise. MARVIN has two. Both start a real new turn in the same session, and
that turn costs tokens like any other.

Shell backgrounding (`&`, `nohup`, `setsid`, `disown`) and the shell
tool's `run_in_background` are refused by the gate, because nothing would watch the
process.

## Background jobs

For builds, test suites, installs and other long commands. The job is a child of
the engine. When it exits, a new turn starts with the exit code and the end of
the output.

- At most 3 running jobs per session.
- Jobs stop when MARVIN quits.

## Scheduled wakeups

A timed follow-up, for example "check the pipeline in 10 minutes".

- Delay between 1 minute and 24 hours.
- At most 5 pending per session.
- After 8 automatic turns in a row the tab pauses until you press **Continue** or
  write to it. See [A paused tab](./tabs-and-sessions.md#the-sessions-pane).
- Wakeups are saved to disk. One that fell due while MARVIN was closed fires
  once at the next start. One more than 24 hours late is dropped.
- A wakeup that fires while the session is busy waits for the turn to end.

## Stopping

**Stop All** (⇧⌘.) stops the session's turn, its background jobs and its
pending wakeups. MARVIN can also list and cancel them with its own tools. The
status bar shows what is pending.

## Sleep

The engine holds a `caffeinate -i` assertion while any turn is running,
so the Mac does not idle-sleep in the middle of one. The display can still
sleep. `MARVIN_KEEP_AWAKE=0` turns it off.

## Related

- [ADR-0031](../decisions/0031-self-scheduled-wakeups.md), [ADR-0038](../decisions/0038-background-jobs-event-wakeups.md)

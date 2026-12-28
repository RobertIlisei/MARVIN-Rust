# The closing snapshot is lost when the engine quits right after a turn

Status: open, backlog (TypeScript engine). The Rust engine already waits for it.

**What is lost.** The closing ("post") snapshot of the last turn and its ref
`refs/marvin/rewind/<session>/<turn>-post`. Without it a file rewind to that
message cannot tell the turn's own changes from later ones.

**When.** The engine gets SIGTERM right after a turn ends, while the closing
snapshot is still being taken (ADR-0144: the turn's end does not wait for it).
Scenario comparison: missing 6 of 6 times; 3 of 3 with 3 seconds in between.

**Why it is not fixed.** The shutdown has no place of MARVIN's that holds the
exit. The SIGTERM handler (`stopOwnClisOnShutdown`, `orphan-cli.ts`) only ends
child programs; Next's standalone server calls `process.exit` itself once its
server has closed.

**Two ways seen, neither tried.**

1. `after()` from `next/server` in the chat request, given the promise of the
   snapshots still being taken. Next's close awaits it. It covers only turns
   started by a request (not wakeups), and cannot be shown by a test that calls
   the route directly.
2. Wrap `process.exit` during shutdown so it waits, 3 seconds at most, for the
   pending snapshots. It covers every turn but replaces a process function
   under Next.

Either needs the app's own 3 s limit before SIGKILL to stay the bound, and no
delay when nothing is pending.

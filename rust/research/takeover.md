# Taking over the data folder, and giving it back

What `rust/bench/takeover.py` and `rust/bench/bigfolder.py` show, on invented
folders with the stand-in for Claude. The original is MARVIN 1.4.5 as built.

## The files

`compared`: the original makes it, both engines read it, and the original reads
what Rust left. `code`: only read in the code.

| Under the data folder | State |
|---|---|
| `projects.json`, `active-project.json`, `auth-config.json` | compared |
| `cost-tracker.json` (41,143 entries, 44 MB, in `bigfolder.py`) | compared |
| `sessions/` (transcripts, `.meta`, `.pending`, `.plans`, `.summaries.json`, `slash-commands.json`) | compared |
| `wakeups/`, `background-jobs.json`, `checkpoints/`, `rewind/` | compared |
| `role-models.json`, `role-efforts.json` | compared |
| `practice/` (config, rules, a project's ledger) | compared |
| `supervisor/` (token, state, queue, ledger, messages with an image, inbox, `merge.json`, `follows.jsonl`) | compared |
| `tool-output/`, `plugin-sources.json`, `core-skills/`, `code-nav/` | compared |
| `engine.lock` | Rust only, the original leaves it |
| `memory-state.json` | Rust writes no heap, so its heap fields are 0 |
| `merge-scratch/`, `honeycomb.json`, `sandbox.json`, `graph-usage`, `recordings/`, `skills/`, `security/` | code |
| `heap/` | TypeScript only |
| `attachments/` | the Mac app writes it |

| Under a project's `.marvin/` | State |
|---|---|
| memory, backlog, `worktree.json`, `worktrees.json`, `notices.json`, `plugins.json`, `skills.json`, `auto-audit.jsonl`, `audits/`, `advisor-caveats.md` | compared |
| `plans/`, `session-notes.md` | code; the Mac app writes them, the engines only read |

## What starts on its own at the first start

The same with both engines, in every variant of `boot`.

| Left behind | What starts |
|---|---|
| A background job running at shutdown | one turn that reports it |
| An unanswered message to an active supervisor | a supervisor turn, then its retry (two within about 40 s) |
| An overdue wakeup | at once; a waiting one when due |
| A queued message marked to start now | it starts |
| A plain queued message, a cut-off turn, an open card | nothing |

Only read in the code: dropping of stale wakeups, the nightly practice pass.

## Fields neither engine keeps

Both rewrite these files from what they know, so a field some other version
added is gone after the first write: wakeups, background jobs (also inside a
job), rewind, role models and efforts, slash commands, supervisor state,
`worktrees.json`, the top level of the practice rules. A session's `posture`,
`lastTurn` and `waitStretch` are replaced whole.

## A record that is not one

One file at a time, one request, both engines: `{"zzJunk": 1}`, `null` and `7`
planted among the records of each map or list an engine reads and writes back.

Where the original refuses or keeps and Rust dropped, Rust now does as the
original does:

| File | What the original does, and Rust now |
|---|---|
| Practice ledger, `findings` / `watermarks` | the pass answers 500, the file is left |
| Wakeups | a `7` stays in the file; with a `null` nothing is run or written (the original does not start at all) |
| Background-job ledger | with a `null`, nothing is recovered or written |
| Message queue | with a `null`, nothing is drained or removed |
| `worktrees.json` | a row without a branch or folder stops the reconcile and a new tab; a `7` is kept; a `null` stops every write |

Both engines drop the record, left so: a tab's meta, slash commands, role models
and efforts, supervisor state; a `7` or an object in the background-job ledger
or the message queue.

Neither drops it, but they answer differently:

- `projects.json` with a `null`: the original answers 500, Rust skips the row.
- `practice/rules.json`: the original writes, then answers 500; Rust answers 200.
- `cost-tracker.json` with a `null`: the original records nothing; Rust records
  the turn and keeps the row.
- The supervisor ledger with a `null` line: the original answers 500, Rust 200.

## The cost ledger when the engine is killed

Both engines write the whole file after each recorded turn, to a temporary file
that is then renamed. A kill loses at most the turn being written and leaves the
old file. Rust does not gather several turns into one write: that would lose
more than the original does.

## The normal MARVIN's place (`MARVIN_RUST_REPLACES=1`)

`MARVIN_BENCH_REPLACES=1` starts the engine that way, on a test port, with the
folder found at `~/.marvin` of an invented home. This needs a debug build. Every
difference of that run has a named reason.

The same folder read by each engine, 15 answers:

| Differs | Reason |
|---|---|
| `computedAt`, `updatedAt`, `sidecarStartedAt`, `healthSince`, `detectedAt`, `asOf`, `lastWake.at`, `nextRetryAt`, `createdAt`, ledger `at` | each engine's own clock |
| wakeup `fireAt` | a recovered job is due 15 s after the start of the engine |
| `wakeId`, inbox and ledger ids | random ids of the wake each start makes |
| `config.path` | the data folder under its other name: replace mode reaches it through `~/.marvin`, a link |

The original reading what Rust left, 21 rows:

| Rows | Reason |
|---|---|
| `config.path`, attachment `path` | the same link |
| `openEscalations` (twice), `revision` (twice), `spend` and `budget.spent*` (six), inbox items, ledger entries, `todayCount`, `messageIds`, `nextRetryAt`, `lastWake.at` and `.wakeId` (twice each) | the original was read after its own start: the supervisor retries the unanswered message on a timer, which is one more wake with its cost and its card |

The second row was checked from one saved folder, started in turn by original,
Rust, original, Rust. All four read `openEscalations` 2, `todayCount` 20 at 3 s
and 3 and 28 at 48 s, and left revision 15, 28 ledger lines and four open cards.

## A large folder

`bigfolder.py 2.6 40`: 2.71 GB, 41,143 cost entries. The list, watch and cost
answers of both engines are equal. Memory is the process's own footprint: Rust
peaks at 218 MB and ends at 121 MB after 40 turns, the original peaks above
600 MB.

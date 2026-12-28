# marvin-bench

Runs a scenario on a turn engine, collects what it did and compares two runs.
The engine's program is the stand-in (`fake-claude` with
`FAKE_CLAUDE_SCRIPT`), so no model is called.

## Use

```bash
(cd sidecar && npx next build)          # once; delete sidecar/.next afterwards
cd rust && cargo build -p marvin-claude -p marvin-bench --bins
./target/debug/marvin-bench prepare     # copy of the build with the stand-in
./target/debug/marvin-bench run all     # or: 7 | 1-24 | gate | 3,9  [--part 2/3]
./target/debug/marvin-bench faults      # deliberate faults must be caught
./target/debug/marvin-bench list
./target/debug/marvin-bench clean       # remove the fixture
```

`--engine <spec.json>` replaces the first engine, `--against <spec.json>` sets
the second (default: the first again). A spec is
`{"name", "command": [..], "cwd", "env": {}}`. Nothing in it is replaced: the
port comes in `PORT`, so the front door needs
`["/bin/sh", "-c", "MARVIN_PORT=$PORT exec marvin-engine"]`. `--show <folder>` writes both observations.

The fixture is `/private/tmp/marvin-bench-fixture` (`MARVIN_BENCH_ROOT`). The
original runs from a copy of `sidecar/.next/standalone` in which the bundled
`claude` is replaced by the stand-in, under `sandbox-exec` with no network but
this machine's. `HOME` and `MARVIN_DATA_DIR` are inside the fixture, and ports
3000 to 3200 are never used.

`MARVIN_BENCH_ORIGINAL=<folder>` takes the original from another source tree
(a release, say), built there, or from a built `MARVIN.app`, which is only read.
The port is compared with 1.4.5 (9ea84843), so give `prepare` that app.

## Every scenario, original against Rust

```bash
python3 rust/bench/all.py prepare   # copies, one fixture per part
python3 rust/bench/all.py run       # two parts side by side, then the rest alone
```

The scenarios that stop, kill or time an engine run alone, after the parts.
`rust/bench/known.json` holds the reason for each difference that is expected;
a difference with none is `unexplained`, and the run fails.

## A scenario

One JSON file in `scenarios/`:

| key | meaning |
|---|---|
| `id`, `group`, `title` | number, group name, one line |
| `env` | extra environment of the engine |
| `setup` | shell lines run in the fixture's run folder, after the default project |
| `program` | the stand-in's script |
| `steps` | what the window does |
| `expect`, `absent` | `[section prefix, text]` that must, or must not, be there |
| `free` | texts of events whose place among the others is not fixed |
| `timeout_s` | time limit (default 60) |
| `needs` | why it cannot run yet (skipped) |
| `known_fail` | the original fails `expect`, and why (reported as KNOWN) |

Steps: `chat` (name, `message`, `tab`, `body`), `listen` (name, `path`),
`http` (`"METHOD /path"`, `body`, `as`, `token_header`, and what this answer must be: `status`,
`contains`, `lacks`), `record` (a name, with `sh`: its output is compared, and `expect` can name
`record <name>`), `wait` (stream,
`event`, `contains`, `count`), `wait_end`, `wait_mark`, `mark`, `wait_file`
(`contains`), `sleep_ms`, `sh`, `stop_engine` (`term` | `kill`),
`start_engine` (`same` | `other`). In a step, `$T1` to `$T3` are tab ids,
`$PROJ` and `$ROOT` folders, `${stream:event:field}` and `${answer:.field}`
values seen earlier.

## The stand-in's script

`{"scripts": [{"name", "match", "nth"?, "session"?, "steps": [..]}]}`: `match`
is a part of the first message the program receives. Steps: `tool`
(`id`, `input`, `covered`, `output`, `fail`, `agent`, `parent`, `inner`),
`say`, `result` (`on_block`), `emit`, `mark`, `await`, `sleep_ms`,
`wait_user`, `hang`, `ignore_term`, `exit` (`stderr`), `background` (`id`, `type`, `prompt`,
`description`, `steps`: a helper announced and ended as the program does). A `Bash` command that runs
more than 3 s is announced as a task; Stop ends it. `$ROOT`, `$CWD` and
`$SESSION` are replaced. SIGTERM ends the stand-in with code 143, as the real
program; `"die_by_signal": true` leaves the signal to kill it. `fail_at_start: {code, stderr}` instead of scripts
makes the program refuse to start.

A call takes effect only after the engine allowed it, the way
`rust/research/claude-protocol.md` section 4a records the real program doing.
A combination of answers that was never recorded ends the stand-in with an
error rather than a guess.

## What is compared

Window streams, HTTP answers, every line each program received and sent, git
refs, worktrees and status, and the files under the data folder, the project
and the home folder. Ids, request ids, times, durations, process ids, ports and
fixture paths are replaced by placeholders. Texts are never changed. The
engine's memory sample, its per-start token and the files it writes from its
own sources are compared by name only.

## Renewing what was recorded from the real program

`rust/claude-cli/tools/record-safety.sh` (hook and permission behaviour, real
model calls) and `rust/claude-cli/tools/probe-offline.sh` (no model). The
engine's own answers need no recording: build the new original, `prepare`,
`run all`.

## Load

`MARVIN_BENCH_ORIGINAL=<built source> python3 rust/bench/load.py [seconds] [tabs]`
(default 120 s a side, 7 tabs) builds the release `marvin-engine`, prepares the
original if needed, takes start time and idle memory of both, then sends turn
after turn from every tab, the sides taking 30 s in turns so that both meet the
same background load: memory peak, time from a message to the first event
(over 1 s the Rust engine logs `chat.slow_start`, what it waited for), event
order, whether every message and result is in the transcript, and how many
programs (the stand-in, and every `git`, from its own trace files) a turn
starts. What it made stays under `MARVIN_BENCH_ROOT/load`. It keeps the machine
busy; run it when nothing else needs it.

## Takeover

`python3 rust/bench/takeover.py` has the original make an invented data folder
(tabs, worktree tabs, a plan, wakeups, a running job, an open card, a cut turn,
a queued message, a practice rule, a supervisor), then compares what both
engines answer about it, names what each starts by itself, hands it to Rust and
back, and plants unknown fields to see which survive a rewrite.
`rust/bench/bigfolder.py [gigabytes] [turns]` times both engines over a folder
of 2,800 transcripts, 4,000 metas and a 41 MB cost file, and deletes it. Both
need the release `marvin-engine` and a prepared original (`marvin-bench prepare`).

`known.json` also has the entry `agents`: with it `all.py` sets `MARVIN_BENCH_SEARCH_AGENTS`, which sets
aside the prompt and the tools of the scout and the advisor, and nothing else. Leave it out when the
first engine has the same definitions.

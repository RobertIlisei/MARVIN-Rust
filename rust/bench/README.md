# marvin-bench

Runs a scenario on the engine twice, collects what it did and compares the two
runs: an answer, an order or a file that is not the same each time shows. The
engine's program is the stand-in (`fake-claude` with `FAKE_CLAUDE_SCRIPT`), so
no model is called.

## Use

```bash
cd rust && cargo build -p marvin-engine -p marvin-claude -p marvin-bench --bins
./target/debug/marvin-bench run all     # or: 7 | 1-24 | gate | 3,9  [--part 2/3]
./target/debug/marvin-bench faults      # deliberate faults must be caught
./target/debug/marvin-bench list
./target/debug/marvin-bench clean       # remove the fixture
```

`--against <spec.json>` compares with another engine, a release for example;
`--engine <spec.json>` replaces the first one too. A spec is
`{"name", "command": [..], "cwd", "env": {}}`. Nothing in it is replaced, so its
`env` names the stand-in as the program; the port comes in `MARVIN_PORT`, and the
window's key on standard input for an engine started with `--user-key-stdin`.
`--show <folder>` writes both observations.

The fixture is `/private/tmp/marvin-bench-fixture` (`MARVIN_BENCH_ROOT`; runs
side by side need one each). The engine runs under `sandbox-exec` with no
network but this machine's. `HOME` and `MARVIN_DATA_DIR` are inside the fixture,
and ports 3000 to 3200 are never used.

## The graph tools on a large project

```bash
cd rust && cargo build --release -p marvin-graph --example ask
python3 bench/impact.py world            # once, about 6 GB under MARVIN_BENCH_ROOT/impact
python3 bench/impact.py run              # times, steps and peak memory
python3 bench/impact.py compare <ask>    # the answers of another build
```

An invented project of 57,000 tracked files with eight tabs of 10 to 544 changed
files. `run` asks each question to a new engine and then again, and at last four
tabs at once while graphs are replaced. A line of steps is what the engine logs
as `[graph-slow]` for a call over 10 seconds; steps run beside each other, so
they add up to more than the total.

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
`rust/claude-cli/PROTOCOL.md` section 4a records the real program doing.
A combination of answers that was never recorded ends the stand-in with an
error rather than a guess.

## What is compared

Window streams, HTTP answers, every line each program received and sent, git
refs, worktrees and status, and the files under the data folder, the project
and the home folder. Ids, request ids, times, durations, process ids, ports, the
free disk space and fixture paths are replaced by placeholders. Other text is
compared as it is. The engine's memory sample, its per-start token and the files
it writes from its own sources are compared by name only.

Scenario 28 can differ by chance: two things write `accounts` and
`claudeRateLimits` into `cost-tracker.json`, and either can be first.

## Renewing what was recorded from the real program

`rust/claude-cli/tools/record-safety.sh` (hook and permission behaviour, real
model calls) and `rust/claude-cli/tools/probe-offline.sh` (no model). The
engine's own answers need no recording.

## Load

`python3 rust/bench/load.py [seconds] [tabs]` (default 120 s, 7 tabs) builds the
release `marvin-engine`, takes start time and idle memory, then sends turn after
turn from every tab: memory peak, time from a message to the first event (over
1 s the engine logs `chat.slow_start`, what it waited for), event order, whether
every message and result is in the transcript, and how many programs (the
stand-in, and every `git`, from its own trace files) a turn starts. What it made
stays under `MARVIN_BENCH_ROOT/load`. It keeps the machine busy; run it when
nothing else needs it.

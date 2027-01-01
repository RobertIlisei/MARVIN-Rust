# Decisions of the engine

Rules of the Rust code that comments cite by number. The decisions about MARVIN as
a whole are in [docs/decisions](../docs/decisions/README.md). A number that is
missing here is not used again.

## RUST-002: The development app keeps out of MARVIN's way

An engine that is not MARVIN's own ([RUST-015](#rust-015-the-engine-of-marvin-itself))
uses port 3130 and the data folder `~/.marvin-rust` (`MARVIN_RUST_DATA_DIR`). It
refuses to start on port 3030 or with a data folder that leads to `~/.marvin`, and it
refuses a project that `~/.marvin/projects.json` lists, because both engines would
write the same `<project>/.marvin/`. That list is only read.

Limits: a git worktree of a listed project that lies outside its folder is not
recognised without the mark of [RUST-013](#rust-013-marvin-rust-is-the-development-app).
The guard judges requests, not what a turn's own tools do.

## RUST-004: Libraries

axum and tokio for the server; serde and `serde_json` with `preserve_order`;
`indexmap` where order reaches output; `fancy-regex` only where a pattern looks
around, otherwise `regex`. A library needs a permissive licence (no GPL) and a
reason. The workspace forbids `unsafe`.

## RUST-005: The `claude` program

Anthropic publishes no Rust SDK. `marvin-claude` starts the program of Anthropic's
Agent SDK and speaks its protocol, JSON lines on standard input and output. The program
is the Claude Code that the user installed, found by `marvin_claude::installed`
([ADR-0073](../docs/decisions/0073-claude-program-contract.md)). The protocol is not a
public contract: `SDK_VERSION` names the SDK it was written after, `OLDEST` the oldest
program that is accepted, and recorded sessions are replayed in tests
([PROTOCOL.md](claude-cli/PROTOCOL.md#10-after-an-sdk-bump)).

## RUST-006: One front door

`rust/app` owns the port and answers every route. An unknown route gets a plain
refusal.

## RUST-009: No turns unless they are allowed

Without `MARVIN_RUST_ALLOW_TURNS=1` the engine refuses every request that starts,
resumes or answers into a turn, or runs a model. Nothing starts by itself either: no
wakeup, no background job, no supervisor. The app sets the variable; an engine started
by hand does not have it.

The gate keeps a turn's tools away from MARVIN's own ports, control routes and data
folders (`policy/src/supervisor_boundary.rs`).

## RUST-010: The gate sees every call

A call that an allow rule in the user's own Claude settings covers never asks for
permission. So the PreToolUse hook sees every call and answers `ask`, or `deny` where a
rule refuses. The gate decides when the program asks (`can_use_tool`), because a card
can wait for hours and the program limits a hook's time.

A call that reached its tool without passing the gate is a fault: the PostToolUse hook
finds it, logs it and stops the turn. An in-process tool that changes something runs
only for a call the gate allowed, with the same input, once. A tool that only reads is
not bound to that.

## RUST-011: One engine per data folder

The engine holds a lock on its data folder (`engine.lock`) until it ends. Turns,
cards, wakeups, jobs, worktrees and the session feed share memory and files, so they
belong to one process. `MARVIN_RUST_TURNS=rust` is required at the start; the app
sets it.

## RUST-012: Programs are started by `posix_spawn` only

A fork in a process with many threads can die before its program runs, and the caller
then sees a program killed by a signal. Every start goes through `marvin_base::spawn`;
`clippy.toml` bans the other ways in every library. A child that was stopped is never
an answer.

## RUST-013: "MARVIN Rust" is the development app

`scripts/build-rust-app.sh` without an option builds it from the same Swift sources
with the build setting `MARVIN_RUST`. It has its own port, data folder, bundle id, logs
and icon, and no update check. Its engine runs with `MARVIN_RUST_APP=1`. How to use it:
[Local setup](../docs/development/local-setup.md#the-development-app).

- A `.marvin/` folder without the file `marvin-rust-owner` belongs to MARVIN. The
  project is refused, links, subfolders and linked worktrees included, and the app
  offers a copy. A folder without `.marvin/` is claimed.
- `~/.claude` is shared with MARVIN, so installing, updating and removing skills or
  plugins is refused here.
- The app stops only an engine that it recorded (process id, start time, path), never
  one it found by name or port. A port that somebody else holds ends the launch.
- It runs the installed Claude Code, as MARVIN does. `MARVIN_RUST_CLAUDE` names a
  stand-in for tests.

## RUST-014: Nobody waits for the model list

One list, in `marvin-settings`, for turns, health and the roles. A read answers at once
with the last live list of this sign-in, else with the built-in one, while at most one
refresh runs beside it. No lock is held across the request or the keychain call. More in
[ADR-0029](../docs/decisions/0029-keychain-token-read-for-model-discovery.md).

## RUST-015: The engine of MARVIN itself

`MARVIN_RUST_REPLACES=1`, only together with `MARVIN_RUST_APP=1` and
`MARVIN_RUST_TURNS=rust`, makes it MARVIN's own engine: port 3030, `MARVIN_DATA_DIR` or
`~/.marvin`, no mark on projects, skills and plugins managed. RUST-002 and RUST-013 do
not apply then. A variable that names another port or folder refuses the start. So does
something that answers on the port, before anything is written. Details:
[REPLACE.md](REPLACE.md).

## RUST-016: Limits of the supervisor

Comments cite this number at the supervisor's own verbs and stored files.

- Lengths, in characters: charter 32,000; the user's message, the supervisor's message,
  brief, review and reply 16,000. Longer text is refused with both numbers, not cut.
- The supervisor's acts of the last ten minutes are stored (`acts.json`). When that file
  cannot be read, or an act cannot be written down, nothing is done.
- A plan, a scope or an attention item that woke it does not wake it again after a
  restart (`wakes.json`).
- A start is written down before its worktree is made (`starts.json`). One that a restart
  cut off goes on by itself.
- Limits on working tabs are in `places.json`. Turns that start by themselves wait for a
  place; the user's own message never waits.
- Without a mandate, and so without the user's key, nothing that needs a mandate happens
  ([ADR-0151](../docs/decisions/0151-a-mandate-lets-the-supervisor-act-for-the-user.md)).

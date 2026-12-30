# ADR-0032 — A shell command never runs in the background

**Status:** Accepted · **Date:** 2026-06-01

## Context

The `Bash` tool has a `run_in_background` option. It expects the model to read the output later in the same turn. When the turn ends first, nothing starts a new one: the model has told the user "I will report when it is done", and no report ever comes. Text in the prompt does not stop this, because in `auto` nobody is there to notice.

## Decision

1. **`Bash` with `run_in_background: true` is refused**, in every strategy, for the main loop and for subagents. The refusal names the tool to use instead, `run_background_job`.
2. **Backgrounding inside the shell is refused in the same way:** a line that ends with a single `&`, and `nohup`, `setsid` or `disown` anywhere in the command.
3. **`Monitor` and `PowerShell` follow the same rules**, because the gate judges them as `Bash`.
4. **The sanctioned ways to wait** are a foreground command with a longer time limit, `run_background_job` for a job that outlives the turn ([ADR-0038](./0038-background-jobs-event-wakeups.md)), and `schedule_wakeup` for a check at a certain time ([ADR-0031](./0031-self-scheduled-wakeups.md)).
5. **A background job is not a way around the gate.** Its command is judged by the `Bash` rules. Only `nohup`, `setsid`, `disown` and a `&` at the end of a line are left out of that judgement, because a job is already detached.
6. **Not covered here:** `run_in_background` of a subagent dispatch. Background subagents are in [ADR-0080](./0080-background-subagents-and-builtin-readonly-agents.md); an advisor must run in the foreground.

## Consequences

- A build or a commit cannot silently disappear at the end of a turn.
- Starting a server in the background and testing it in the same command is not possible. Start it as a background job.
- The match is on text: a command that only mentions `nohup`, for example in a commit message, is refused too.
- A foreground command that runs into its time limit is not tracked either. The prompt tells the model so; nothing enforces it.

## Where it is enforced

- `rust/policy/src/policy.rs`: `bash_policy`, `shell_background`.
- `rust/policy/src/gate.rs`: `as_shell_call`, `without_detaching`.
- Tests: `rust/policy/tests/originals.rs`; for jobs `what_only_a_foreground_shell_needs_is_left_out_for_a_job` in `rust/runner/tests/gate.rs`.
- The rule as the model reads it: `CORE_BEHAVIOR` in `rust/context/src/texts.rs`.

## Alternatives not taken

- Allow it and trust the model to read the output in time: when the call is made, the gate cannot know whether it will.

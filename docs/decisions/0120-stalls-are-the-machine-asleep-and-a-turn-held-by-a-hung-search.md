# ADR-0120 — A turn must not stand still because the machine sleeps or a search waits for input

**Status:** Accepted · **Date:** 2026-09-27

## Context

A tab that works for hours can stand still without any error. Three causes look the same from outside. The Mac goes to sleep while a turn runs, and the request to the model breaks. A shell search has a pattern and no path, so it reads standard input, which never ends here. And a job is finished, but the session is busy, so its result is given up after a while.

## Decision

1. **The Mac does not go to sleep by itself while a turn runs.** The engine holds one `caffeinate -i` from the start of the first turn to the end of the last one, bound to its own process, so that it cannot stay behind. Only on macOS. The display may still turn off. `MARVIN_KEEP_AWAKE` with `0`, `false` or `off` switches it off.
2. **A search that would read standard input is refused before it runs.** This is `rg`, `grep`, `egrep` or `fgrep` with a pattern and without a path, when nothing is piped or redirected into it, also inside `$( … )` and after `&&`.
   - It is not refused when it reads no input at all (`--files`, `--type-list`, `--help`, `--version` and the like).
   - The message says how to do it: give a path, or feed it explicitly.
   - After two refusals in a turn it is let through, and that is logged (`search.stdin.bypass`). When the design rules are set to only measure, it is logged and not refused; when they are off, nothing happens.
   - A command of a background job is not checked by this rule.
3. **The result of a job waits six hours for a free session,** tried when a turn ends and otherwise every 20 seconds. An ordinary check-in is given up after 60 tries, about 20 minutes. Neither ends a running turn ([ADR-0069](./0069-never-drop-a-user-message.md)).
4. **A turn that stays silent is ended** by the limits in [ADR-0073](./0073-claude-program-contract.md), rule 20, and is said to be cut off.

## Consequences

- A Mac on battery stays awake as long as a turn runs. Closing the lid still sends it to sleep.
- A long background job without a turn does not keep the Mac awake.
- The search rule reads the command as text. A search inside a script file is not seen.
- If `caffeinate` ends by itself, it is started again only when the next turn begins after a time without any.

## Where it is enforced

- `rust/sessions/src/keep_awake.rs`, called from `rust/turns/src/registry.rs`.
- `rust/hooks/src/search_stdin.rs`: `searches_without_path`; `rust/hooks/src/design.rs`: the two refusals. Tests: `rust/hooks/tests/gates.rs`, `rust/hooks/tests/rows.rs`.
- `rust/followups/src/wakeups.rs`: `MAX_FIRE_DEFERRALS`, `MAX_JOB_DONE_DEFERRALS`, `FIRE_DEFER_BACKOFF_MS`.

## Alternatives not taken

- **Close standard input for all commands:** the shell belongs to the `claude` program, and a search would then report "nothing found", which is wrong.
- **Let the result of a job end the running turn:** the turn may be what the user is waiting for.
- **Change the energy settings of the Mac:** they belong to the user, and they would hold without MARVIN too.

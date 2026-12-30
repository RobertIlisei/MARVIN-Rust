# ADR-0007 — The advisor is a subagent that gives a second opinion

**Status:** Accepted · **Date:** 2026-04-19

## Context

Some decisions are expensive to reverse: a schema, a public interface, an auth flow. The model that runs the tab can be a fast one, and it reviews its own reasoning badly. A second, usually stronger, model should look at such a decision before the work starts, and the user should be able to see that it did.

Claude Code's built-in advisor cannot do this job. The executor model decides by itself when to use it, and MARVIN cannot require it or read its answer ([ADR-0125](./0125-server-side-advisor-alongside-the-advisor-subagent.md)).

## Decision

1. **A consult is a subagent dispatch.** The main session calls the `Agent` tool with `subagent_type: "advisor"`, `description: "advisor: <topic>"` and the material to judge in the prompt. The advisor starts with a fresh context and cannot see the conversation, so the prompt must carry the whole situation.
2. **The model and the effort come from the registered agent** ([ADR-0033](./0033-advisor-registered-agent-per-role-effort.md)). The dispatch passes no `model`.
3. **The advisor is read-only.** It returns risks, alternatives, pushback and a verdict. It never edits.
4. **It runs in the foreground**, because the next step waits for its answer ([ADR-0094](./0094-advisor-dispatch-uses-the-registered-agent.md)).
5. **When to consult:** a new decision record; security-sensitive work; five or more places that need a semantic review or break; a change that is not backward compatible; several workable designs with no clear winner; concurrency or distributed state; a cryptographic choice. Always when the user asks for a second opinion.
6. **When not to:** typos, renames, single-file changes.
7. **What the main session does with it:** it says what the advisor recommended and what it did about it.
8. **One rule is a gate.** An `Edit` or `Write` on an auth, login, session, credential, migration, schema, CI workflow, container, policy, permission or `*.sql` path is refused until a consult has run in this turn. Test files are exempt. The exact behaviour is in [ADR-0094](./0094-advisor-dispatch-uses-the-registered-agent.md).
9. **What comes back is read and kept:** the verdict and its caveats in [ADR-0095](./0095-advisor-verdict-is-read-and-caveats-persist.md) and [ADR-0100](./0100-advisor-caveats-are-conditions-not-backlog.md).

## Consequences

- The consult shows in the chat and in the transcript like any other tool call.
- It costs more than one question to a model: the advisor runs its own loop, with a limit of 20 turns.
- The advisor judges what it was told plus what it reads itself. A one-sided brief gives a one-sided answer.
- Rules 5, 6 and 7 are instructions to the model. Only the paths in rule 8 are checked.

## Where it is enforced

- `rust/context/src/texts.rs`: `GROUND_TRUTH` (rule 2) and `CORE_BEHAVIOR` ("Subagents"), rules 1, 2 and 4 to 7.
- `rust/runner/src/agents.json`: the `advisor` entry with its prompt and tools.
- `rust/hooks/src/design.rs`: `is_advisor`, `check_advisor_on_adr`. `rust/hooks/src/adr.rs`: `match_adr_trigger`, `is_exempt_from_adr_triggers`.
- `rust/practice/src/lib.rs`: the row `builtin:advisor-on-adr`, which the user can change in the Practice pane.

## Alternatives not taken

- **A direct model call from the engine:** the consult would not appear in the conversation, and it would need a second path for credentials.
- **Only the built-in advisor:** it cannot be required, and its answer cannot be read.

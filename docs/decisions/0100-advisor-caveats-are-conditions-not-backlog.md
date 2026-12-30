# ADR-0100 — An advisor's caveat is a condition on the open work

**Status:** Accepted · **Date:** 2026-08-31

## Context

`go-with-caveats` means: go, if these points are dealt with. When each caveat becomes a backlog item, the points that belong to the work at hand are put off, and the backlog fills with items that were settled within the hour. A caveat has to be answered in the work that it is about.

## Decision

1. **The caveats of a verdict are conditions on the current work.** They attach to the turn. Two consults add up.
2. **Each condition is answered at the handoff.** The final message says for each: `met`, `not met`, or `waived, because …`.
3. **A condition becomes backlog work only if the work closes without it.** A condition that was not met, and one that was waived, is then saved with `backlog_add`; one that was met is not. The call keeps its own limits ([ADR-0044](./0044-project-backlog.md)). The advisor hook never writes to the backlog by itself.
4. **Open conditions are asked for.** When a turn that needs a check of its own state still has conditions, the message that MARVIN sends to itself lists them, asks for the three answers, and says not to claim `met` only to clear the list ([ADR-0057](./0057-workflow-completion-guard.md)).
5. **The record stays.** Every caveat is also in `.marvin/advisor-caveats.md` ([ADR-0095](./0095-advisor-verdict-is-read-and-caveats-persist.md)), whatever the answer was.

## Consequences

- The backlog holds work that was really put off.
- The answer is the model's own statement. MARVIN asks for it, and does not check that a condition marked `met` is met.
- The conditions belong to the turn. After it ends, only the file and the chat hold them.
- The prompt ("Its caveats are parked automatically"), the advisor's own prompt and the message after a `reject` still describe the backlog. The line that comes with the verdict is correct. The three texts have to be changed.

## Where it is enforced

- `rust/hooks/src/advisor.rs`: `read_verdict`, which fills the conditions. `rust/hooks/src/texts.rs`: `AV_CONDITIONS`.
- `rust/runner/src/design.rs`: passes the open conditions on when the turn closes. `rust/hooks/src/guard.rs`: `has_workflow_gap`, `build_reconcile_prompt`. Tests: `rust/hooks/tests/advisor.rs`, `the_reconcile_prompt` in `rust/hooks/tests/close.rs`.

## Alternatives not taken

- **One backlog item per caveat:** it hides open conditions among work for later.
- **Refuse to close the work while a condition is open:** a waiver with a reason is a valid answer, and only the user can judge it.

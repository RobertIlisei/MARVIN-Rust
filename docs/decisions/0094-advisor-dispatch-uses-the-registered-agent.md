# ADR-0094 — A consult uses the registered advisor, in the foreground, and one path rule requires it

**Status:** Accepted · **Date:** 2026-08-30

## Context

A gate that refuses an edit until a consult has run also teaches the model how to consult, because its message is the text the model reads at that moment. If the message is vague, the model starts a general agent with a description that looks right, and the user's choice of advisor model and effort is not used.

A consult in the background is worse than none. The dispatch returns at once, a gate that counts the dispatch opens, and the edit happens before the advisor has answered.

## Decision

1. **The message of the gate names the registered agent:** `subagent_type: "advisor"`, `description: "advisor: <topic>"`, a prompt that carries the whole situation because the advisor starts with a fresh context, and no `model`. It says not to use `general-purpose`.
2. **The path rule (`builtin:advisor-on-adr`).** `Edit` and `Write` are refused until a consult has run in this turn when the path is about: auth, login, session, credentials, a migration, a schema, `.github/workflows`, a Dockerfile, docker-compose, a policy, a permission, or a `*.sql` file. Test files and test folders are exempt.
3. **It refuses every time until a consult has run** ([ADR-0158](./0158-the-working-rules-are-the-users.md), rule 5). The user can let it give way: after two refusals in a turn the edit is then allowed and logged as `advisor.adr.bypass`. The user can also change the rule's tier, switch it off or edit its message in the Practice pane ([ADR-0105](./0105-practice-loop.md)). `MARVIN_DESIGN_HOOKS=measure` only logs, `off` switches the design rules off.
4. **What counts as a consult:** a dispatch under either tool name with `subagent_type: "advisor"`, or any dispatch whose description starts with `advisor:`. A dispatch with `run_in_background: true` never counts.
5. **An advisor dispatch must be in the foreground.** The permission gate refuses `subagent_type: "advisor"` unless `run_in_background` is exactly `false`. Leaving it out counts as background. This holds in every permission mode, and also for an unknown tool that looks like a dispatch ([ADR-0088](./0088-rename-canary-for-the-dispatch-tool.md)). Other types may run in the background.

## Consequences

- The model that answers a required consult is the one the user chose.
- The main session waits for the advisor. That is the purpose.
- The path rule judges the path, not the content: a one-word edit in an auth file needs a consult too.
- The rule covers `Edit` and `Write`. A shell command that writes such a file is not covered here.
- A consult through `general-purpose` with an `advisor:` description still opens the gate, on another model and without the foreground check of rule 5. Only an explicit `run_in_background: true` keeps it from counting.
- The message does not mention `run_in_background: false`. A model that leaves it out is refused once and told.

## Where it is enforced

- `rust/hooks/src/design.rs`: `check_advisor_on_adr`, `is_advisor`. `rust/hooks/src/adr.rs`: `match_adr_trigger`, `is_exempt_from_adr_triggers`. `rust/hooks/src/texts.rs`: the message. Tests: `rust/hooks/tests/design.rs`, `rust/hooks/tests/gates.rs`.
- `rust/policy/src/policy.rs`: `decide_tool`, rule 5.
- `rust/practice/src/lib.rs` and `rust/practice/src/texts.rs`: the row in the Practice pane.

## Alternatives not taken

- **Refuse `general-purpose` as an advisor:** a second opinion on another model is worth more than none.
- **No brake:** a rule that reads paths can be wrong, and the turn would be stuck.

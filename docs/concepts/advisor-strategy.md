# Advisor strategy — executor plus a second opinion

The **executor** is the model that runs a turn. The **advisor** is a second,
usually stronger or different model that the executor consults on hard steps.
The advisor reads and argues. It changes nothing.

## Picking models

The model picker sets the executor and the advisor for the tab, and models for
helper roles such as the scout. The lists come from your provider's live model
list.

With nothing picked, both run on the newest Opus available. A common cheaper
setup is a Sonnet executor with an Opus advisor. Plan mode runs on the advisor
model if one is picked.

Effort (`low` to `max`, default `high`) can be set for the advisor
independently of the executor. The menu offers the levels that the model has.

## Resolution order

For a turn sent to `/api/chat`:

1. The explicit `model` and `advisorModel` in the request. The app sends the
   tab's picks.
2. Otherwise, when the request leaves the field and `runtimeMode` out, what the
   tab has. A field sent empty is not left out.
3. Otherwise `runtimeMode`: `advisor` runs the newest Sonnet with the newest
   Opus as advisor. `opus`, which is the default, runs the default model.

The default model is `MARVIN_MODEL`, or else the newest Opus. The status shows
the same one.

Without an `advisorModel`, the advisor subagent still uses the newest Opus, and
a Plan turn runs on the executor model.

A posture held for the tab (for example one a supervisor changed) wins over the
request.

## The advisor subagent

A consult is a registered subagent
([ADR-0007](../decisions/0007-advisor-as-subagent-pattern.md),
[ADR-0033](../decisions/0033-advisor-registered-agent-per-role-effort.md),
[ADR-0094](../decisions/0094-advisor-dispatch-uses-the-registered-agent.md)):

```
tool_use Agent:
  subagent_type: "advisor"
  description:   "advisor: <topic>"
  prompt:        the material to critique
```

The call carries no model or effort: the agent definition has them. It must run
in the foreground, because a consult that runs in the background cannot gate the
work it exists to gate. The gate refuses a background one.

The reply ends in a verdict. Caveats in a `go-with-caveats` verdict are
conditions on the current work, addressed or explicitly deferred in that turn.
One consult gets one answer; after a reject, the next write to a
sensitive path, such as sign-in, a migration or CI, is refused once so that MARVIN
states why it is overriding.

### When MARVIN consults

- You ask for a second opinion.
- A new ADR.
- Security-sensitive work.
- A blast radius of five or more sites that need review or break.
- A change that is not backward compatible.
- Several viable designs with no clear winner.
- Concurrency or distributed state.
- Cryptographic choices.

Not for typos, renames or single-file changes. An edit to an auth, credential,
migration, schema, CI, container or policy path is also refused by a gate until
a consult has run in the turn.

## The server-side advisor

Claude also has a server-side advisor that reads the whole conversation. MARVIN
can run it alongside the subagent. It is **off** unless you set the
`serverAdvisor` role, and MARVIN never inherits it from your Claude Code
settings. Its advice is not readable by MARVIN, so it never satisfies a
consult trigger. See
[ADR-0125](../decisions/0125-server-side-advisor-alongside-the-advisor-subagent.md).

## Cost

A consult is a full sub-conversation, so it costs more than one completion. It
pays off when it is rare compared with the executor's routine work. The cost
ledger records per-model figures for each turn.

## Related

- [Single assistant](./single-assistant.md)
- [Cost tracking](../operations/cost-tracking.md)
- [`agents.json`](../../rust/runner/src/agents.json) (the agent definitions), [`advisor.rs`](../../rust/hooks/src/advisor.rs) (the checks)

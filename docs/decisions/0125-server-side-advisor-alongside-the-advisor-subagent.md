# ADR-0125 — Claude Code's own advisor is a second, optional advisor

**Status:** Accepted; showing its calls and their cost in the app is not built · **Date:** 2026-10-12

## Context

Claude Code has an advisor of its own. The provider runs it on a stronger model inside the same request, and it sees the whole conversation. The executor model decides when to ask it. MARVIN cannot require it, and cannot read what it said. MARVIN's advisor subagent ([ADR-0007](./0007-advisor-as-subagent-pattern.md)) is the opposite: it starts fresh, can be required, and its verdict is read.

## Decision

1. **Both can be used. They do different jobs.** The built-in one helps with the course of the work. The subagent judges a decision with fresh eyes.
2. **The built-in advisor never satisfies MARVIN's advisor rule.** Only a subagent consult opens that gate ([ADR-0094](./0094-advisor-dispatch-uses-the-registered-agent.md)).
3. **It is off until the user picks a model for it**, in the Models dialog, as one role for the whole app ([ADR-0126](./0126-a-model-for-every-helper-role.md)). When on, the turn runs with the `advisorModel` setting. When off, the turn runs with `CLAUDE_CODE_DISABLE_ADVISOR_TOOL=1`, so an advisor from the user's own Claude Code settings does not reach a MARVIN turn.
4. **Only on Anthropic's own service.** With another provider it is not sent.

## Consequences

- It costs tokens of the stronger model at moments that the user does not choose.
- Its advice is not in MARVIN's record of verdicts and caveats.
- The app does not show how often it was asked or what it cost.

## Where it is enforced

- `rust/settings/src/roles.rs`: the role `serverAdvisor` in `ROLES`, `turn_overrides`. Tests: `rust/settings/tests/models.rs`.
- `rust/hooks/src/design.rs`: `is_advisor`, which looks only at subagent dispatches.
- `macos/MARVIN/TopBarPopovers.swift`: the picker.

## Alternatives not taken

- **Replace the subagent with it:** nothing could be required or read any more.

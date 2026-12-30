# ADR-0082 — The use of the Claude plan is shown from what the turns report

**Status:** Accepted · **Date:** 2026-08-29

## Context

With a Claude plan the limit is not money but windows of time: the current session, the week, the week for one model. A user who does not see them is surprised by a refused turn. The `claude` program reports the state of these windows during a turn. It does not report all of them every time, and not always with a percentage.

## Decision

1. **The source is the `rate_limit_event` of a turn.** MARVIN asks nobody for these numbers and starts no turn to get them.
2. **The newest report per window is kept** in `cost-tracker.json`, for the machine and not per project, because the plan belongs to the account. The status is one of `allowed`, `allowed_warning`, `rejected`; another one is ignored.
3. **What is not known is not made up.** A report without a percentage keeps the last known one for that window, or shows "no % yet". A status without a named window never overwrites a named one.
4. **Old numbers are not shown as current.** A window whose refill time has passed, and that was not reported since, is hidden. A window that the newest full report does not contain stays, marked "not in the latest report".
5. **`GET /api/cost` returns them as `claudeRateLimits`** in a fixed order: current session, week for all models, week per model, the rest. The list is empty when there is nothing.
6. **The usage window shows a bar per window,** the percentage, when it refills, and "using overage" when that is so. Red from 90 % or when rejected, warning colour from 70 % or when the program warns.
7. **The row at the end of a turn shows its tokens:** in, out, and those from the cache.
8. **OpenRouter has its own block.** Its limits are not mixed with these.

## Consequences

- The numbers are as old as the last turn on this machine. Use from another device appears with the next report.
- Without such an event the block is empty.

## Where it is enforced

- `rust/runner/src/run.rs`: `event`. `rust/sessions/src/cost/record.rs`: `record_claude_rate_limit`. `rust/sessions/src/cost/summary.rs`: `visible_windows`. Tests: `rust/sessions/tests/cost.rs`.
- `macos/MARVIN/CostHistoryPopover.swift`: `claudePlanUsage`. `macos/MARVIN/ChatMessageModels.swift`: `reduceResult`.

## Alternatives not taken

- **Estimate the use from the tokens counted here:** the plan counts other devices too, and its rules are not public.
- **Ask an account service with the login token:** the token is read for the model list only ([ADR-0029](./0029-keychain-token-read-for-model-discovery.md)).

# ADR-0136 — Practice is opt-in, and a fix keeps the rate it was measured against

**Status:** Accepted · **Date:** 2026-11-24

## Context

The practice loop ([ADR-0105](./0105-practice-loop.md)) reads every transcript of a project. A user who has not asked for that should not get it, and in a project with five sessions it finds only noise.

It also has to answer whether a fix helped. That is a comparison of two rates. The window of 45 days drops the sessions before the fix, so after some weeks there is no earlier rate left, and any two later occurrences would look like a failure.

## Decision

1. **The loop is off by default.** Off means that nothing is read at night. Without a stored choice it is on only when some project of this machine already has a ledger. The first ledger of a machine is written together with the choice "off", so a run by hand stays one run. The user's stored choice always wins.
2. **The pane says that it is off**, what it does, and has the button Turn On. Run Now still works while the loop is off, because the user clicked it.
3. **MARVIN's own gates are not part of the switch.** They work with the loop on or off; the pane only lists them.
4. **A fix keeps its baseline.** When the user approves a rule or marks a finding as fixed, the finding stores the date, its sessions, all sessions in the window, and the rate. When a rule is adopted or raised, or the baseline is missing, the next run computes one from the sessions before the acceptance, if any are left.
5. **Regressed means clearly not better.** After the acceptance the failure must have come back in at least 2 sessions, at a rate of at least half the baseline, and in at least 2 % of the sessions in which the act was possible ([ADR-0156](./0156-a-practice-is-applied-by-the-user.md)).
6. **Without a baseline** the fix has regressed when the finding would be proposed today, by the three thresholds of ADR-0105, and the share of 2 % is reached as well.
7. **Otherwise it is confirmed after 5 sessions.** Until then it stays `active` or `fixed`.
8. **The pane shows both rates**, before and after. Without a baseline it shows the present rate and says that the earlier one was not kept.
9. **A rule that is retired lets its finding go.** The finding is `observed` again and is judged anew in the same run.

## Consequences

- A new user sees an empty pane with one button, and the gates.
- One switch holds for all projects of the machine.
- A failure that became rare, but not zero, counts as solved.

## Where it is enforced

- `rust/practice/loop/src/lib.rs`: `config`; `rust/practice/loop/src/actions.rs`: `baseline`, `approve`, `mark_fixed`; `rust/practice/loop/src/run.rs`: the states.
- `macos/MARVIN/PracticePane.swift`: the notice and the two rates.
- Tests in `rust/practice/loop/tests/decisions.rs`: `opt_in_follows_the_ledgers_and_the_users_choice`, `a_fix_keeps_its_baseline_after_the_sessions_age_out`, `fixed_is_verified_like_a_rule_without_one`.

## Alternatives not taken

- Keep the old sessions of a fixed finding for ever: the window is there so that old behaviour does not weigh on today; one stored number is enough.
- Call a fix failed after a fixed number of occurrences: in a busy project every fix would fail.
- One switch per project: a project with few sessions has no proposals anyway.

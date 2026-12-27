# ADR-0141 — Idle-hour cache rewrites: measured, a keep-alive turn not built

- **Status:** Accepted (2026-12-26)
- **Date:** 2026-12-26
- **Extends:** [ADR-0105](./0105-practice-loop.md) (the `cache.recreated` kind), [ADR-0031](./0031-self-scheduled-wakeups.md) (wakeups), [ADR-0073](./0073-agent-sdk-0-3-upgrade.md) addendum 2026-12-26 (the 400K window)

## Context

The owner asked for the smallest mechanism that stops paying for idle hours: a tab that waits more than an hour for its own test job loses its 1-hour prompt cache, and the next call writes the whole conversation again (350K to 920K tokens). Two candidates were named: (i) while a session waits for its OWN pending background job and its context is large, a tiny low-effort turn shortly before the hour is out keeps the cache alive; (ii) compact before the cache goes cold when the wait is known to be long.

Measured on the transcripts of one project (114 main sessions, 23.-26.12.2026, `~/.marvin/sessions`; the SDK's own copies under `~/.claude/projects` give the same totals):

- 128.8 M cache tokens written; 65 calls rewrote the context after more than an hour idle (36.9 M, 29 %). Nothing else rewrote a context for no reason.
- **Who woke those 65 tabs:** 47 a supervisor message (26.4 M), 14 the tab's OWN background job (8.3 M), 3 a scheduled check-in, 1 other. Of the 47, 32 went to tabs that had closed their scope (`scope-met`) with nothing left to commit: the supervisor's post-merge notice "the gate itself changed on s00" woke every open tab, 100 turns in three days, 26.6 M tokens written, **$758 of $4,495** of the period's turn cost, to be answered with "nothing to commit". That notice is the supervisor's own script, not MARVIN's code; it was changed on 26.12 to reach only tabs with an uncommitted tree or a running turn.
- Over 9 days (464 sessions): 128 rewrites, 51.0 M of them after a supervisor message, **9.5 M after the tab's own job (18 events, 3.4 % of 282 M tokens written)**.
- The 14 job waits lasted 63 to 137 minutes; nine of them 63 to 67.

## Decision

1. **Neither candidate is built.** Simulated on the 14 job waits of the last three days, in input-token equivalents (a 1-hour write costs 2x an input token, a read 0.1x):

   | | tokens | share of the period's spend (1,352 M) |
   |---|---|---|
   | rewrites paid today | 16.6 M | 1.2 % |
   | (i) keep-alive, 17 pings at 55-minute steps | saves 14.6 M | **1.1 %** |
   | (ii) compact before cold | saves 13.5 M | 1.0 % |
   | (i) with the 400K window (context capped at 400K) | saves 9.6 M | **0.7 %** |
   | (ii) with the 400K window | saves 8.2 M | 0.6 % |

   One percent of spend does not pay for a mechanism that starts model turns on its own: it must not count as activity for the scope and plan guards (ADR-0055, 0057, 0121), must not read as "working" in `/api/sessions/watch` against the supervisor's limits, must not move `lastTurn`, must stop with the job and must not delay the job's own wakeup (`deferIfSessionBusy`). Each of those is a place where a keep-alive can break a guard that exists for a measured reason, to save about the price of one extra cache read per tab per day. (ii) saves about the same and changes what the model remembers; the 400K window already compacts at the same cost when the context needs it.

2. **The number is measured, so it can be revisited.** `cache.recreated` (extractor v10) now says in its detail how long the tab sat and who woke it: `idle 83 min, woken by its own background job` / `a supervisor message after it had closed its scope` / `a supervisor message` / `a scheduled wakeup` / `a typed message`. The ledger and the Practice pane carry the split without a script. **Build (i) when the own-job share of cache tokens written exceeds 5 % over a week** (today 3.4 % over nine days, falling with the 400K window). The design to build then: a conditional wakeup of kind `keepalive` armed with the job, fired at last call + 55 minutes only while the job is still running and the tab is idle, `effort: low`, every tool denied at the gate, at most 3 per job, `MARVIN_KEEPALIVE=0` off, one telemetry line `cache.keepalive`, excluded from `state: working` in the watch feed and from `lastTurn`.

3. **What does pay, and is done:** the supervisor's gate notice (above, supervisor script); `graphify-first` no longer refuses the first read of a wakeup turn whose session already asked the graph (ADR-0124 addendum, 681 refused calls in 9 days).

## Consequences

- No new autonomous turn exists. The idle cost that remains after the supervisor's change is the 14 job waits and the replies to a supervisor that a working tab waits for (14 in three days, 8.0 M).
- The simulation counts the wake call as a cold write at 2x; if the plan's usage accounting weights writes differently the percentages move, the order of magnitude does not.
- The extractor v10 bump makes the next practice run re-read every transcript once.

## Scope of Done

- The idle rewrites of one project's last three days are split by who woke the tab, with the supervisor's share named.
- Both candidates are simulated with and without the 400K window, and the decision states the saving.
- `cache.recreated` carries the split in its detail, tested on the three shapes (own job, supervisor after scope-met, inside the hour).
- The condition under which (i) is built, and its guards, are written down.

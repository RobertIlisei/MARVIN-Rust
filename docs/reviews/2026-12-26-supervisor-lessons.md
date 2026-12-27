# What three months of supervising by hand teach the built-in supervisor (2026-12-26)

Source: the lessons an external supervisor session wrote on 2026-12-26 after three months of supervising a real project's MARVIN tabs by hand. G is true for any project, P only for that one; the P lessons are not here, because nothing about one project goes into MARVIN's source (Golden Rule 6). Decision record: the 2026-12-26 addendum to [ADR-0127](../decisions/0127-a-supervisor-session-oversees-the-tabs.md).

The owner does not enable the supervisor on that project and will not; the built-in one is only kept current. Nothing here costs a tab anything while it is off (see "Cost with the supervisor off").

## Each G lesson, checked in the code

"Done" names the file. "Prompt" is a line in `SUPERVISOR_RULES` (`supervisor-prompt.ts`). "Code" is a change this addendum landed.

| G | Lesson | Where it stands |
|---|---|---|
| 1 | Plain words, result first | Prompt. Code: a message wake carries one plain line per delegated tab (`statusLines`, `supervisor-facts.ts`). |
| 2 | "What is new on dev?" | Prompt + the same status lines. "Merged since the last build of the dev site" needs a marker the project declares and a way to read it: planned, not built (plan, entry A). |
| 3 | Decide what is yours; one question last; no repeated question | Prompt. Code: the message packet lists the open inbox items, oldest first, each with its id (`waitingForUserLines`). The inbox itself already existed (`supervisor-inbox.ts`). |
| 4 | Correct earlier statements first | Prompt only. |
| 5 | A yes covers what it names; a later stop beats it | Prompt. Already in code: a user message grounds an act only as `message:<id>#<quote>` in the wake it started (`supervisor-policy.ts`, ADR-0128). |
| 6 | Estimates from measured times | Prompt only. |
| 7 | Nothing depends on a click at night | Done: escalations wait in the inbox as raw acts; nothing human-only is performed (`supervisor-acts.ts`, `supervisor-inbox.ts`). |
| 8 | "Done" is a claim | Code: the scope-met packet lists the facts the runtime read (state, tree, plan, skills, a hand-off file the brief names); `review_scope` refuses `ready` when skills never ran, the tree has uncommitted changes, or the branch has no commit; the card shows the facts. Prompt. |
| 9 | Green is a test on THIS tree | Prompt + the tree and commit facts. "Which test ran on which tree" is planned (entry B). |
| 10 | Read the log's own result line | Prompt only. |
| 11 | Read the file a helper names; recount | Prompt only. |
| 12 | A warning is something to check | Prompt. Already: tab text is wrapped as untrusted data (`wrapUntrusted`). |
| 13 | Three waiting states | Code: the first fact line of a packet says which (`classifyWait`), from the watch row (the background-jobs registry and wakeups) and the tab's last words. Prompt. The `send` refusal for a tab waiting on its own job already existed (`tabSendRefusal`). |
| 14 | Never send twice | Code: `send` refuses text still queued for the tab (`queuedSupervisorDuplicate`, `duplicate-queued`); the in-memory 10-minute duplicate check (`ActionLimiter`) stays. Prompt. |
| 15 | Do not wake an idle tab without need | Code: `send` says so in its reply when the tab has been idle over an hour and its transcript is over 500 KB (`coldTabNote`; transcript size is the proxy, the row has no token count). The send still goes. Prompt. |
| 16 | Avoid conflicts | Done in part: a queue entry's `after` waits for the branch others build on; the merge pass predicts conflicts before a gate run and never resolves one (`supervisor-queue.ts`, `supervisor-merge-pass.ts`); `scopeRef` checks the plan. Not built: refusing two live tabs on the same screen or class (plan, entry C). |
| 17 | The limit is the machine | Done in part: the ADR-0122 disk floor holds before a tab opens (`supervisor-queue-opener.ts`); `lower_cap` / `restore_cap` in a resource alarm; the machine-wide graph-refresh gate (ADR-0041). Not built: a processor / memory check before a queue entry opens (plan, entry D). |
| 18 | Small tabs | Refused. Sizing a tab is the brief's job and the user's; the supervisor reshaping or splitting work would be the task decomposition ADR-0001 measured as harmful, and it may never open a tab on its own. |
| 19 | What a brief holds, one `Skills:` line | Done in part: the sidecar seeds the spine from the brief's list and records the `Skills:` line (ADR-0124, ADR-0138). A check on briefs the supervisor proposes is planned (entry E). |
| 20 | Close a merged tab | Done: the merge pass closes the tab it merged (`closeTab`, keep); `close_session` is a card. |
| 21 | One failure in a batch | Done: the pass takes one branch at a time; a failure sends the failing output's tail to that branch's tab and the rest go on (`supervisor-merge-pass.ts`). |
| 22 | Wrong twice: another approach | Done: a third nudge at one plan step, or two failed turns, escalate (`NUDGES_PER_PLAN_STEP`, `FAILED_TURNS_BEFORE_ESCALATION`). Prompt line added. |
| 23 | What the user alone does | Done: the ADR-0127 section 4 list, `supervisor-acts.ts`; no text is consent. |
| 24 | Each act needs its own check; move aside | Done by construction: no verb deletes; the sweep reclaims only what is provably spent (ADR-0103). |
| 25 | Stop only your own processes | Done by construction: no process verb; `pkill` / `killall` are refused in every mode for tabs (ADR-0123). |
| 26 | Do not tell end users what nobody could settle | Refused as a supervisor rule: it writes nothing for end users. It belongs in a project's own charter. |

Counts: 7 done, 6 prompt only, 8 code with prompt, 3 done in part with a remainder planned, 2 refused (26).

## What the prompt gained

A "How you work" section (about 1,000 characters). `SUPERVISOR_RULES` grew from 4,624 to 5,553 characters (+20 %; the budget was a third) after the verb list and the shadow paragraph were shortened, because the tool descriptions and the verb layer already say those things. The rules are byte-identical across personas and the prompt is the same for every wake. Wording follows Anthropic's guidance for current models: state each behaviour once, in plain positive terms with its reason, no emphatic capitals.

## Cost with the supervisor off

Nothing was added to a tab's prompt, a tab's context, the session watch feed or any per-turn path.

- The wake-packet facts and the status lines are built in `defaultBuildItems`, which only the supervisor loop calls, after it has decided to wake; the loop returns at once when the supervisor is off or paused (`supervisor-loop.ts`, the `st.mode === "off" || st.paused` guard, and `listEnabledSupervisors()` for the subscription).
- `queuedDuplicate`, `coldTab` and the `review_scope` check are read inside a supervisor verb call; no tab turn reaches them. `sendAsSupervisor` is called only from the supervisor's `send`, the queue opener and the merge pass.
- The prompt text goes only to the supervisor's own session.
- `supervisor-loop.test.ts` ("with the supervisor off, no event reads a row ...") pins it: with the supervisor disabled, a pending question and turn events build no packet, touch no verb dependency and arm no timer.

## Not built, with reason and size

See `docs/plans/supervisor.md`, "Lessons not built (2026-12-26)".

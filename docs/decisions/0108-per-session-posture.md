# ADR-0108 — The posture belongs to the tab

**Status:** Accepted · **Date:** 2026-09-09

## Context

A user reviews with care in one tab and lets another one run by itself. If the permission strategy, the mode and the model are settings of the app, changing them for one tab silently changes them for all, including a tab that is in the middle of a turn.

Some turns are started by the engine: a wakeup, a finished job, a queued message, the supervisor. They must not run with more freedom than the user gave the tab.

## Decision

1. **Seven values belong to a tab:** personality, main model, advisor model, permission strategy, mode, thinking level, and the advisor's thinking level. Whether the Playwright server is on is a setting of the app.
2. **The app-wide values are only the start for a new tab.** Changing a value changes the tab in front and what the next new tab starts from. No other open tab changes.
3. **Switching tabs applies the posture of that tab.** The app keeps the postures of the 200 tabs used last. Without a local record it takes the one the engine stored; without any, the defaults.
4. **The engine stores the posture with the session** and runs the turns it starts itself with it. A stored value that is missing or damaged falls back to `ultron`, `auto`, `agent` and `high`.
5. **A turn that the engine starts never runs wider than the tab.** For each value it takes the narrower of what was set when the turn was armed and what the tab has now. Another model is taken only when it is of the same vendor and known not to cost more.
6. **What is narrower:** `gated` < `auto` < `full`; `ask` < `plan` < `agent`; `low` < `medium` < `high` < `xhigh` < `max`; for models the price, and without a known price Haiku < Sonnet < Opus < Fable. An unknown model counts as wider, and so does a model of another vendor at any price, because another company then reads the project's text. The vendor is the first part of an id (`vendor/model`); Claude's own names without one are Anthropic's. For the advisor's model the same holds, and choosing one where none was chosen, or none where one was, counts as wider too: without a choice it is the newest Opus. An advisor's thinking level that is not set is the main one's. The Playwright server on is wider than off. The personality is a style and is neither.
7. **Four values can be changed from outside the chat** with `PUT /api/sessions/posture`: model, thinking level, permission strategy and mode. Any other field is refused with 400, an unknown session with 404, too large a body with 413.
8. **Who may widen.** The user may widen and narrow. The supervisor may only narrow: a request that widens any value is refused as a whole with 409 and goes to the user as an escalation. The one exception is a mandate that the user gave for exactly those values ([ADR-0151](./0151-a-mandate-lets-the-supervisor-act-for-the-user.md)). The supervisor is known by a secret token that is new at each start of the engine; without it the claim is refused with 403. A tab cannot change its own posture or another tab's: its tools cannot reach this route ([ADR-0127](./0127-a-supervisor-session-oversees-the-tabs.md)).
9. **When a change counts.** A narrower permission strategy or mode applies to the running turn at once. A wider one waits for the next turn. Model and thinking level always wait for the next turn.
10. **A change from outside is not lost to an old window.** Each one raises a revision number, is announced as `session.posture`, and holds until the app has sent that revision back with a message. The tab shows a badge until the user changes the value.
11. **A message sets the posture of the turn it starts,** and rule 8 holds for it too. With the user's key set, a message from another program that would start a turn wider than the tab in any value of rule 6 is refused with 403 and the code `posture-widening`: no turn starts, no background turn makes way, and the message is not kept. The first message of a new tab sets its posture freely, but a tab that another program opened is no measure of what the user allows: the supervisor opens no tab as wide as it on that ground. In Plan mode the model that counts is the one the turn would run with, the advisor's when there is one. A message that a running turn takes, or that waits behind it, changes no posture.
12. **A value that a message leaves out stays as the tab has it.** Only a new tab takes the default. The model, the advisor model and the advisor's thinking level can be sent empty, which unsets them.
13. **A tab in Plan mode keeps its own model.** The stored `model` is the one the turn ran with, in Plan the advisor's; `executorModel` beside it is the tab's own. Setting the model sets the tab's own, and it is that one a wider model is measured against, also while the tab is in Plan. When Plan ends, by a message, by the posture route or by an approved plan, the tab is back on its own model, and that is never wider. A turn that the engine starts next runs with it. In a record of a tab in Plan that has no `executorModel` and names the advisor's model, the tab's own is unknown and the default model takes its place.

## Consequences

- A user can leave one tab in `full` and another in `gated`, and each stays as it is after a restart.
- Two windows on one tab see the change of the other through the feed.
- The next new tab starts with the last choice, also when that choice was `full`.
- Another program on this computer may narrow a posture and may not widen it: once the app has given the engine the user's key, a request without that key gets 403 for a wider value. While the engine has no such key, nobody can tell the two apart, and every local program counts as the user.
- **Without a key** a message from another program sets the posture it carries, also a wider one, because the engine cannot tell it from the user's.
- A prompt already sent to the model cannot be taken back by narrowing. What is narrowed at once is which tool calls of the turn still run.

## Where it is enforced

- `rust/sessions/src/posture.rs`: the orders, `own_model` and `patched` (the tab's own model and the way out of Plan), `scheduled_turn_posture`, `api_posture_hold`, `ack_revision`; tests in `rust/sessions/tests/posture.rs`.
- `rust/followups/src/routes.rs`: `posture_put`.
- `rust/sessions/src/meta.rs`: where it is stored.
- `rust/app/src/turn/chat.rs`: `posture_of`, what the chat route takes from a message; `refuse_widening`. Tests in `rust/app/tests/routes/user_key.rs`.
- `macos/MARVINLogic/SessionPosture.swift`, `macos/MARVIN/NativePrefs.swift`, `macos/MARVINLogic/SessionFeed.swift`, `macos/MARVIN/ChatPreviewView.swift`: the app's side.

## Alternatives not taken

- One posture for the app with a warning: the warning is read once.
- Let the supervisor widen when the reason is good: the reason is written by a model.

# ADR-0128 — The user talks to the supervisor, and consent is a click

**Status:** Accepted · **Date:** 2026-10-31

## Context

The supervisor of [ADR-0127](./0127-a-supervisor-session-oversees-the-tabs.md) watches tabs. The user also wants to say "tell me when this is done" or "merge that one" in plain words. That opens a door: if a sentence could approve something, the model that reads the sentence would decide what was approved, and a planted line in a tab's transcript could do the same.

## Decision

Each project has one conversation with its supervisor. It adds a way to ask, not a new authority: the same read-only wakes, verbs, policy, delegation, switches, budget and ledger apply. No text is ever consent. What the supervisor may not do by itself appears in the conversation as a card, and the user's click on the raw act is the consent.

### 1. The Supervisor workspace

- The conversation is the centre of the Supervisor workspace, opened from the activity rail or by the command *Supervisor: Show Workspace*. Closing the workspace hides it and keeps the draft; Pause and Kill stop the supervisor. While the supervisor is off the workspace shows the set-up form, which is the one place to start it.
- The composer posts to `POST /api/supervisor/message`, never to `/api/chat`. The conversation has no branch, no posture and no tab tools.
- It shows the user's messages, the replies with their cards, and one line for every other wake. The supervisor's tool calls are in the log, not here.
- Return sends the message and never reaches a card. A card that arrives does not take the focus.

### 2. What the user's words are

1. **Their own words.** A message is stored as typed, up to 16,000 characters; a longer one is refused, never cut.
2. **A request, and a ground.** The supervisor may cite `message:<id>#<quote>` when the quote stands in that message word for word. The ground is strong only in the wake that message started. In a later wake it is weak, so an old harmless sentence cannot carry a new act. A reply is never a ground, and words sent by another program are weak. As the request behind a follow a message counts for 24 hours.
3. **Never consent.** No sentence resolves a card, a question or an act of ADR-0127 §4, whatever it says.

### 3. The card is the inbox item

- There is one item, shown in the conversation and in *Needs you* in the Sessions pane. A click in either place settles both, and two clicks cannot both act.
- A click performs the stored act, shown raw. It takes the user's own hand (ADR-0127 §5).
- Acts that leave the machine or destroy work, and approvals of a plan, a guard command, a merge authorisation or a mandate, have to be opened in full before their button appears. Reversible ones, such as opening a tab, sending a message or closing a tab with its branch kept, take one click. No button on a card answers Return.
- The engine records which message a card came from. A reply can show only the cards of its own wake or of a tab it follows for the user.
- A reply is drawn as text with every link removed. Only the engine's own references to tabs, cards and log lines become links, so a quoted command or address stays inert.

### 4. A request beyond its rights becomes a card

| The act is | Outcome in a wake the user's message started |
|---|---|
| human-only (ADR-0127 §4) | a card, always |
| allowed by the tab's level, its category on, a strong ground | done, and logged with the message |
| allowed by the level, its category in shadow | a card |
| above the level, the tab at `observe` or higher | a card (`delegation-observe`) |
| on a tab at `off` | nothing; the supervisor sees only its title and level |

- Only a message wake turns a refusal into a card. In a wake started by a tab it stays a refusal, so the supervisor cannot press by raising cards nobody asked for.
- A mandate ([ADR-0151](./0151-a-mandate-lets-the-supervisor-act-for-the-user.md)) can cover some acts that would be cards here. All its categories are off at first, and it is itself given only by a click on a card.
- **A message card can be edited, its text only**, never the tab or the kind. The checks run again at the click. The message still reaches the tab as the supervisor's, marked when the user edited it.
- What the conversation asked for is left out of the shadow agreement numbers.

### 5. Reply, follow and new tab

- **`reply`** exists only in a wake the user's message started, as a report in a wake of a followed tab, or in a wake about something that ended or failed: a named command, a merge, a chain of turns that reached its limit. There the supervisor tells the user how it ended; before, it promised to and could not. Any other wake has nobody to talk to.
- **`follow`** records "tell me how this tab goes", until the scope is met or until the merge is ready. It needs the user's message as its ground and a tab at `observe` or higher. At most 5 are open per project, and a sixth is refused, never swapped in. A follow adds no authority and no wakes. It ends with its goal, with the tab, or when the user or the supervisor stops it.
- **A merge card is offered only when the user asked for the merge.** Otherwise the report points to the finished work.
- **A tab the conversation opened** is followed by itself. Its card shows the delegation it will get (`answer-questions`); the user may lower it, narrow the posture and change the first message or title there, and cannot widen anything.

### 6. When a message is read

- A message wakes the supervisor at once, without the usual delay, and its wake carries nothing else. That is how the engine knows which acts belong to it.
- A message that arrives while a wake runs waits for the next one. From then on the running wake performs nothing more: its acts become cards.
- No message is lost. After a kill, a restart or an emergency stop, unanswered messages are taken up again. A message the supervisor does not answer is tried again after 10 seconds, 1 minute and 5 minutes, then marked as failed; the user can restart it.
- Continuity comes from the records: the packet carries the recent messages, open cards and follows.

### 7. Limits

- Conversation wakes and what they start count against the same daily budget as any other. What the user asked for in them is held only by the limits of that wake (ADR-0127 §6). At the cap the budget card appears in the conversation.
- Text shaped like a secret is refused in a message, a reply and an edited card.
- A tab cannot post here: the control routes are closed to it, and the route needs the supervisor's token.
- Images are [ADR-0129](./0129-images-in-the-supervisor-conversation.md).

## Consequences

- A chatty user spends the budget faster.
- A casual "sure, go on" can be the ground for an act in the wake it started. That act is never a human-only one.
- A message and a waiting tab need two wakes, because message wakes run alone.

## Where it is enforced

- `rust/supervisor/src/messages.rs`, `routes.rs`: storing, limits and the token.
- `rust/supervisor/src/runtime.rs` (`note_user_message`, `retry_unanswered`, `requeue_unanswered`): §6.
- `rust/supervisor/src/policy.rs` (`Judge::observe_card`, the `message` ground): §2 and §4.
- `rust/supervisor/src/inbox.rs`, `actions.rs`, `perform.rs`: cards, edits and clicks; `rust/supervisor/tests/cards.rs`, `port_cards.rs`, `decisions.rs` (`the_users_words_resolve_no_confirm`).
- `rust/supervisor/src/follows.rs`, `rust/supervisor/src/verbs/talk.rs`: `follow`, `reply`; `rust/supervisor/tests/port_follow.rs`.
- `macos/MARVIN/SupervisorWorkspaceView.swift`, `SupervisorChatView.swift`, `SupervisorInboxViews.swift`, and `MarkdownView.swift` (`inert`).

## Alternatives not taken

- **Consent read from the user's text.** The model would decide what was agreed.
- **A second inbox in the conversation.** Two places for one decision ([ADR-0112](./0112-one-place-for-each-thing.md)).
- **Passing the user's words into a tab as the user's.** The supervisor chooses what to pass on and where. Who wants to speak as themselves types in the tab.
- **An ordinary chat tab.** It would give the supervisor a tab's tools.
- **Splitting a request into several tabs.** See ADR-0127 §1.

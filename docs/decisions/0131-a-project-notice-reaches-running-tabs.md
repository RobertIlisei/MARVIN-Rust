# ADR-0131 — A project notice reaches running tabs

**Status:** Accepted · **Date:** 2026-11-11

## Context

Tabs share a machine and a project that changes under them. "The test server is down" concerns every tab, also one opened in ten minutes. A message to each tab costs a turn each and misses the later ones. The instruction files are read once per session, and a fact that is true for two hours does not belong in them.

## Decision

A project has a short list of dated notices, and every turn of every tab carries the current ones in its reminder.

1. **Limits.** At most 8 live notices of at most 400 characters, plain text. Each one expires: after 24 hours by default, after 7 days at most.
2. **Store.** `<project>/.marvin/notices.json`. The file is inside the project, so it is untrusted input: a file that is too large or not regular is ignored, and an entry that is malformed, too long or expired is dropped.
3. **Delivery.** The block goes into the reminder of a turn, never into the system prompt ([ADR-0118](./0118-one-prompt-per-session-and-settings-isolation.md)). A tab reads a notice on its next turn. No turn is started to deliver one, and a waiting tab is not woken.
4. **Who may write.** The user, from the Sessions pane, and the supervisor with `post_notice`. A tab may not: the gate denies a write to the file by an edit tool or a shell command, the notice routes are closed to tabs, and they need the supervisor's capability token ([ADR-0127](./0127-a-supervisor-session-oversees-the-tabs.md) §5).
5. **The supervisor's notices** need at least one open tab at `answer-questions` or above and follow the `nudges` category, so in shadow they are only proposed. A notice that names a human-only act by the word list of ADR-0127 §4 becomes a card, and the user's click posts it. The list is not made shorter for notices, because a notice reaches more tabs than a message. The user's own notices are not checked against it.
6. **Never consent, never scope.** The block says that it is information about the environment, that it approves nothing and changes no task, and that its author is not verified.
7. **Secrets.** A notice with text shaped like a secret is refused.

## Consequences

- One write instead of a message and a turn per tab.
- A tab in the middle of a long job learns the fact only when the job is over.
- Up to 3,200 characters are added to every turn while notices are live.

## Where it is enforced

- `rust/files/src/notices.rs`: `read_notices`, `add_notice`, `render_notices_block`; `rust/files/tests/units.rs` (`over_long_expired_and_malformed_entries_are_dropped`, `the_reminder_says_it_is_neither_consent_nor_scope_and_vouches_for_no_author`).
- `rust/policy/src/gate.rs`: the write to the file; `rust/policy/src/supervisor_boundary.rs`: the route.
- `rust/followups/src/routes.rs`: `/api/notices` and its token.
- `rust/supervisor/src/policy.rs`: `evaluate_notice`; `rust/supervisor/tests/decisions.rs` (`a_notice_is_posted_by_its_category_or_the_click`).
- `macos/MARVIN/ProjectNoticesSection.swift`, `macos/MARVINLogic/ProjectNotices.swift`.

## Alternatives not taken

- **A message to every tab.** One turn each, and nothing for tabs opened later.
- **The project's instruction file.** It reaches new sessions only.
- **Project memory.** Memory holds lasting facts ([ADR-0042](./0042-memory-as-durable-facts.md)).

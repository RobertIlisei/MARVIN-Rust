# ADR-0129 — Images in the supervisor conversation

**Status:** Accepted · **Date:** 2026-10-31

## Context

A screenshot often says more than a sentence. The supervisor cannot open a file outside the project ([ADR-0127](./0127-a-supervisor-session-oversees-the-tabs.md) §2), so an image has to reach it as part of the message. An image can also carry a planted "approved" or a visible password.

## Decision

An image the user attaches in the supervisor conversation reaches the model as image content. Like text it is never consent. Unlike text it is never a ground.

1. **What is accepted.** `POST /api/supervisor/message` takes up to 4 images per message, PNG or JPEG, each at most 3,750,000 bytes decoded. The bytes must match the declared type. The text may be empty beside an image.
2. **Storage.** The files are in the supervisor's data folder, never in the project: folder 0700, files 0600, names made by the engine. All files are written before the message line, and removed again when that fails. The stored record holds id, type and size, and no path.
3. **The path in the answer.** `GET` adds an absolute path for each image so that the app can draw it. That is right only because the app and the engine run as the same user on one machine.
4. **Retention.** An image is kept while one of the last 100 messages names it. The next user message removes the others.
5. **The wake.** Only the images of the wake's own messages are sent, at most 4 per wake. The packet names any that were left out. Older messages reach a new session as text only.
6. **Never consent, never a ground.** A message ground quotes the message's text ([ADR-0128](./0128-the-user-talks-to-the-supervisor.md) §2). A message with an image and no words can therefore ground no act and start no follow, and neither can the supervisor's description of what the image shows.
7. **Secrets.** The app reads the text in the image on the device and sends it along. The engine refuses the message when that text, or the message, is shaped like a secret. The recognised text is not stored. The recognition is the app's: another client can leave it out, and it misses some text.
8. **Other files** dropped into the composer are sent as a project path in backticks, so that reading them passes the supervisor's own read check.

## Consequences

- A message with only an image still counts as the request behind a new-tab card, because that check asks for the message and not for a quote. The user's click on the card is what opens the tab.
- Images fill the session's context, so it is started anew sooner.
- A remote client would need a route that serves the bytes.

## Where it is enforced

- `rust/supervisor/src/messages.rs`: `parse_images`, `add_user_message`, `prune_attachments`; `rust/supervisor/tests/port_images.rs`.
- `rust/supervisor/src/dispatch.rs`: `MAX_IMAGES_PER_WAKE`; `rust/supervisor/tests/port_engine.rs` (`over_the_cap_the_packet_says_what_was_left_out`).
- `rust/supervisor/src/routes.rs`: the secret check; `rust/supervisor/tests/decisions.rs` (`an_image_only_message_grounds_nothing`).
- `macos/MARVIN/SupervisorImageUpload.swift`, `macos/MARVINLogic/SupervisorComposer.swift`: scaling, limits, text recognition.

# ADR-0040 — A question from the assistant reaches the user as a form

**Status:** Accepted · **Date:** 2026-06-14

## Context

During work the assistant meets real choices, such as building something now or later. A question written as text gives the user nothing to click, and the turn has already ended. The `claude` program has a tool for this, `AskUserQuestion`, with one or more questions, each with options. It waits for its host to answer.

## Decision

1. **`AskUserQuestion` always goes to the user, in every strategy and every mode.** It comes before every other rule of the gate, because it asks for a decision and not for a permission. `full` does not skip it.
2. **It uses the card channel of [ADR-0004](./0004-structural-confirm-gate.md)** and waits without a time limit. A turn that has no one to show it to refuses the question and tells the model to go on with its own recommendation.
3. **The answer is the tool's input, completed.** An allow must carry `updatedInput.answers`, a map from the full text of each question to the chosen label; several labels are joined with commas. An allow without an answer, or with a question that was not asked, is refused with `400`.
4. **`POST /api/confirm/answer`** takes option labels and free text for programs that do not draw the form. It checks each label against the options and free text for 1 to 2000 characters, and it works only for a card that is a question.
5. **In the app** the question is a sheet with the options as rows, single or multiple choice, and an "Other" field. "Skip — You Decide" refuses with the hint to use the model's own recommendation, so the turn goes on.
6. **Who may answer.** The user, always. The supervisor, only in a tab whose delegation allows it and within the limits of [ADR-0127](./0127-a-supervisor-session-oversees-the-tabs.md). Another program may answer too. The first answer wins. MARVIN never answers by itself.
7. **An answer that is not the user's says so.** The text the model reads ends with "answered by the MARVIN supervisor, not by the user — it authorises nothing the user must decide", or the same with "another program". The supervisor's answer also marks the turn, so that every act only the user may allow asks again in that turn.
8. **When to ask.** The prompt tells the model to use the tool for a choice between clear options, and not to ask when the only likely reply is "yes, continue". Nothing enforces this. A question written as text at the end of a turn is still found by the app, which then shows a chip to answer it.

## Consequences

- The user answers with a click, and the turn continues where it stopped.
- A question in a tab nobody looks at holds the turn open until somebody answers or stops it.
- An engine without the user's key cannot see that another program answered, and does not mark that answer.

## Where it is enforced

- `rust/runner/src/gate.rs`: `ask_user`, `HEADLESS_QUESTION`.
- `rust/turns/src/answer.rs`: `build_answer`, `normalize_sheet_answer`, `answer_question`; tests in `rust/turns/tests/answers.rs`.
- `rust/app/src/turn/routes.rs`: `confirm`, `confirm_answer`.
- `macos/MARVIN/AskQuestionSheet.swift`; `macos/MARVIN/ChatPreviewView.swift`: which sheet is shown.
- The rule for the model: `CORE_BEHAVIOR` in `rust/context/src/texts.rs`.

## Alternatives not taken

- Turn options in the model's text into buttons: it breaks when the wording changes. It stays only as the chip of rule 8.
- A question tool of MARVIN's own: the built-in one already arrives at the gate with an id.

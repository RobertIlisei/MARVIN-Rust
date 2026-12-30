# ADR-0051 — MARVIN reads the state of its plan in every message

**Status:** Accepted · **Date:** 2026-06-25

## Context

The user sees the plan and its ticks in the app. MARVIN sees only the conversation, where the plan is far back and old task lists contradict each other. After a compaction it may be gone. MARVIN then asks where it was, or does finished work again.

## Decision

1. **The app sends the active plan with each message of the user**, in the field `planContext` of `POST /api/chat`. With no active plan nothing is sent.
2. **The block names the plan and its state.** It has the title, the id, the path of the file and one line per step and sub-task with its status: `[ ]` pending, `[~]` in progress, `[x]` completed, `[-]` superseded.
3. **It is the plan of record.** It says that it replaces older statuses in the conversation, and that MARVIN should read the named file before it draws a conclusion from a difference.
4. **Long finished parts are counted, not listed.** The rule is in [ADR-0068](./0068-plan-dedupe-provenance-and-negative-claims.md).
5. **It goes at the end of the user's message** as a `<system-reminder>`. It is never part of the system prompt, which stays the same for the whole session ([ADR-0118](./0118-one-prompt-per-session-and-settings-isolation.md)), and it is not saved with the user's message.
6. **Only the app sends it.** A turn that the engine starts by itself (a wakeup, the end of a job) has no such block. It has the conversation and, in a tab whose brief had a checklist, the engine's own reminder of that plan ([ADR-0124](./0124-shell-reads-worktree-graphs-and-a-seeded-plan-spine.md)).

## Consequences

- MARVIN knows the next step without asking or searching.
- The block costs input tokens in each message, more for a longer plan.
- In a turn that the engine starts, after a compaction, a plan that was not seeded has to be read from its file. The prompt asks for that.

## Where it is enforced

- `macos/MARVINLogic/PlanContextBlock.swift`: `render`. `macos/MARVIN/ChatPreviewView.swift`: `activePlanContextBlock`. Tests: `macos/MARVINTests/main.swift`.
- `rust/app/src/turn/chat.rs`: reads `planContext`. `rust/runner/src/prompt.rs`: `turn_prompt`, which places the reminders.
- `rust/context/src/texts.rs`: "Plans and task lists", the prompt text about a compaction.

## Alternatives not taken

- **Put the plan in the system prompt:** it would change with each step and make the cached prompt useless.
- **Let MARVIN read the plan file in each turn:** a tool call per turn, and it is forgotten.

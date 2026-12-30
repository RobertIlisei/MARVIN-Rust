# ADR-0126 — The user picks the model of every helper

**Status:** Accepted · **Date:** 2026-10-12

## Context

Besides the executor and the advisor, MARVIN and Claude Code use models for small jobs: research, graph extraction, commit messages, audits. The user pays for them and should see and choose them in one place.

## Decision

1. **Nine roles, for the whole app.** With no choice, a role uses its default.

   | Role | What it is for | Default |
   |---|---|---|
   | `scout` | research subagent | the session's model |
   | `graphExtractor` | semantic graph pass | newest Haiku |
   | `backgroundModel` | Claude Code's own small jobs | Claude Code's choice |
   | `serverAdvisor` | Claude Code's built-in advisor ([ADR-0125](./0125-server-side-advisor-alongside-the-advisor-subagent.md)) | off |
   | `commitMessage` | text of a commit | newest Haiku |
   | `practiceDraft` | wording of a practice rule | newest Sonnet |
   | `sessionAuditor` | session audit | newest Sonnet |
   | `skillDiscoverer` | skill discovery | newest Sonnet |
   | `supervisor` | the project's supervisor | newest Sonnet |

   The executor and the advisor are not here. They belong to each tab ([ADR-0108](./0108-per-session-posture.md)). An implementer uses the session's model.
2. **Stored in the data folder,** in `role-models.json`. `role-efforts.json` holds an effort, for the supervisor only. A level that the model does not have is not used ([ADR-0033](./0033-advisor-registered-agent-per-role-effort.md), rule 3).
3. **The routes check what they are given.** `GET`, `PUT` and `PATCH /api/models/roles`; `PATCH` changes one role, its model or its effort. An unknown role, a value that is not text, an id with other characters than a model id has, and `off` for any role but `serverAdvisor` are refused. In a file changed by hand, the entries that are valid are used.
4. **A choice that is gone falls back to the default.** If the provider's live list does not have the model, the default is used and `model.role.stale` is logged. When the live list cannot be read, the choice is kept.
5. **The background model** is passed as `ANTHROPIC_DEFAULT_HAIKU_MODEL` and `ANTHROPIC_SMALL_FAST_MODEL`. With no choice neither is set.
6. **Commit messages:** `MARVIN_COMMIT_MESSAGE_MODEL` in the engine's environment wins over the role.
7. **Only the user changes them.** A change needs the app's header and, in an engine that has the app's key, the key itself. A tab may not call it, and the gate refuses a tab's write to the two files ([ADR-0127](./0127-a-supervisor-session-oversees-the-tabs.md)).

## Consequences

- One dialog, "Models", shows every model that can cost money.
- A weak model for a helper gives weak results. MARVIN does not warn for these roles.
- The choice is for all projects. A project cannot have its own.

## Where it is enforced

- `rust/settings/src/roles.rs`: `ROLES`, `resolve`, `turn_overrides`. `rust/settings/src/routes.rs`: the handlers. `rust/app/src/csrf.rs`: the header. Tests: `rust/settings/tests/models.rs`.
- `rust/policy/src/supervisor_boundary.rs`: rule 7.
- `rust/runner/src/options.rs`: scout and graph extractor. `rust/practice/loop/src/`: `commit.rs`, `draft.rs`, `audit.rs`, `discover.rs`.
- `macos/MARVIN/TopBarPopovers.swift` ("Helpers") and `macos/MARVINLogic/SupervisorModelPicker.swift`.

## Alternatives not taken

- **A choice per tab:** nine more settings on every tab for jobs that are the same everywhere.

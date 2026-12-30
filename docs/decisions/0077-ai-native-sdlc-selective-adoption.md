# ADR-0077 — MARVIN does not publish and does not weaken tests

**Status:** Accepted · **Date:** 2026-08-29

## Context

Guides for development with AI recommend a long list of stages, documents and approval gates. MARVIN takes from them what a check can enforce and what it does not already have. Two acts had to become refusals, because a question is not enough.

The first is publishing. A release, a package or a pushed tag cannot be taken back once mirrors and caches have it. The `auto` permission mode runs what would only ask, so asking does not stop it. The second is making a test suite pass by switching off the test.

## Decision

1. **The prompt's rules are tested.** Every personality carries the same rules; only the style differs. A test checks that each section and each key sentence is in the prompt, that the prompt stays under about 8,000 tokens, that every decision record the prompt and the built-in skills name exists, and that every built-in skill is pointed at. When such a test fails, restore the text, or change the test together with the decision that removes the rule. Nothing enforces that last sentence.
2. **A test may not be weakened.** `Edit`, `Write` and `NotebookEdit` on a test file are refused, in every permission mode, when the change:
   - brings in a marker that switches tests off or narrows the run: `.skip`, `.only`, `.todo`, `.failing`, `.skipIf` and `.concurrent.skip` on `it`, `test`, `describe`, `context`, `suite` or `bench`; `xit`, `xtest`, `xdescribe`; `@Ignore`, `@Disabled`; `t.Skip(`; `pytest.mark.skip` or `xfail`; `unittest.skip`;
   - comments out an assertion;
   - or, for an `Edit`, removes every assertion from the part it touches.

   A marker or a commented assertion that was already in the replaced text is not refused. Removing some of the assertions is allowed, because joining three into one is normal work. A test file is one in a `test`, `tests`, `__tests__`, `spec` or `specs` folder, or named `*.test.*`, `*.spec.*` (JavaScript family), `test_*.py`, `*_test.py`, `*_test.go`, `*_test.rb` or `*Test.swift` / `*Tests.swift`. MARVIN fixes the code, or says why the test is wrong and lets the user decide.
3. **MARVIN does not publish.** These commands are refused in every permission mode, also as a background job, also with global options before the verb, and there is no card that allows them:
   - `gh release create`, `edit`, `upload` and `delete`;
   - `npm`, `pnpm`, `yarn` and `bun publish`; `cargo publish`; `twine upload` and `python -m twine upload`; `docker push`;
   - a push of tags: `git push` with `--tags`, `--follow-tags`, `refs/tags/…`, `tag <name>`, or a version number as the ref;
   - `gh workflow run` of a release workflow.

   Not refused by this rule: a local `git tag`, a push of a branch, `gh release list`, `gh run list`. Other rules may still ask or refuse. MARVIN gives the user the exact command to run.
4. **Several sessions beside each other are not a swarm.** A user who steers several tabs, each on its own tree, runs several single assistants. What stays forbidden is a model starting models on shared state ([ADR-0001](./0001-single-assistant.md)).
5. **Not taken, on purpose:** a separate intent file, spec file and plan file; approval gates between stages; a loop that starts work from monitoring; managed settings for administrators; statistical control rules. The plan spine ([ADR-0046](./0046-plan-as-durable-spine.md)), the Definition of Done, decision records and the scope rule ([ADR-0067](./0067-gate-on-scope-not-turn-boundaries.md)) already do that work.

## Consequences

- MARVIN cannot make a release, for itself or for a project. The user does it by hand.
- The two refusals read text. A test disabled in a way that is not on the list, or a publish hidden in a script, is not seen.
- An `Edit` by an implementer inside its own worktree is allowed before rule 2 is applied, so rule 2 does not hold there. The user sees such a change in the review of the branch.
- A `Write` that replaces a whole test file with fewer assertions is not refused, because the old text is not in the call.

## Where it is enforced

- `rust/policy/src/policy.rs`: `test_weakening_denial`, `is_test_file`, `publish_hard_deny`, `bash_policy`. Tests: `rust/policy/tests/originals.rs` with its fixtures.
- `rust/runner/tests/gate.rs`: `a_tabs_publish_is_refused_and_a_subagent_is_judged_as_one`, `every_way_to_start_a_shell_meets_the_same_rules`.
- `rust/context/tests/personality.rs`: rule 1.

## Alternatives not taken

- **Ask before a publish:** `auto` runs what asks.
- **Refuse every edit of a test file:** test-first work writes tests all the time, and a check that blocks good work is switched off.
- **Tests that measure whether a model obeys the prompt:** useful, but each run costs tokens and needs a set of cases. Not built.

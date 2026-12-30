# ADR-0104 — A commit that matters needs a review first

**Status:** Accepted · **Date:** 2026-09-02

## Context

A rule in a prompt that says "review before you commit" does not fire when it matters: changes to CI, credentials and access rules go out without anybody having looked for what is wrong with them. The commit is the last moment at which MARVIN still sees the whole change and can stop it.

A brake is needed too. A gate that can never be passed turns a small mistake of the gate into a dead session. On a security boundary the brake itself is the hole: a model that tries three times is through.

## Decision

1. **At `git commit`, MARVIN reads the diff that the commit will seal** and refuses the call when a required review has not run. The diff is the index plus what the same command stages (`git add` with paths, `-A`, `--all`, `.`, `-u`, `:/`, and `git commit -a`), compared with HEAD, or with the empty tree on a branch without commits.
2. **What is required:**

| The diff | Required skills |
|---|---|
| touches a boundary path | `security-audit` and `pr-review` |
| more than 3 files, or more than 50 changed lines | `pr-review` |
| smaller or empty | none |
| only documents, or only lockfiles, also on a boundary path | none |

3. **Boundary paths.** Matched on the path of each file, also on the old name of a file that is moved:
   - a folder or file name `auth`, `login`, `session`, `credential`, `credentials`, `schema` or `policy`, names that start with `permission`, `*.sql`, and everything in `migration/` or `migrations/`;
   - `.github/workflows/`, `.gitlab-ci.yml`, `.gitlab/`, `.circleci/`, `.buildkite/`, `Jenkinsfile`, `azure-pipelines`, `bitbucket-pipelines`;
   - `Dockerfile`, `docker-compose`, `compose*.yml` and `compose*.yaml`;
   - `sudoers*`, `.env`, `.env.*`, `secret`, `secrets`, `*.sh`, `*.bash`, `*.zsh`;
   - any path with `token`, `password`, `passwd`, `keychain`, `sandbox` or `tool-policy` in it.
4. **Exempt.** Test files are not boundary paths: `.test.` and `.spec.` with `ts`, `tsx`, `js` or `jsx`, `_test.go`, `_test.py`, and, below the top folder of the project, `test_*` and everything in a folder named `test`, `tests`, `__tests__` or `spec`. A top-level `tests/` folder is not exempt. Documents are `.md`, `.mdx`, `.markdown`, `.txt`, `.rst` and `.adoc`. Lockfiles are `package-lock.json`, `pnpm-lock.yaml`, `yarn.lock`, `Cargo.lock`, `Package.resolved`, `poetry.lock`, `Gemfile.lock`, `composer.lock` and `go.sum`.
5. **What satisfies it.** The skill ran in this turn, which then covers every commit of the turn, or in an earlier turn since the last commit of this working tree. It counts when its call succeeded, not when it was asked for. It is MARVIN's or the user's own skill, or the project's copy that takes its place; a plugin's skill of the same last name does not count. A rule of the user's that names a plugin's skill in full is met by that one alone.
6. **It refuses every time.** The refusal stays however often the commit is tried. It tells the model to stop and to tell the user when the review is not possible. The user can run the review, commit without MARVIN, or lower the gate.
7. **The user can let it give way** ([ADR-0158](./0158-the-working-rules-are-the-users.md), rule 5). Each skill is then demanded twice in a turn, on a boundary path too. The third try passes, `ship.review.bypass` is recorded, and the bypass is counted on the rule. The commit stays on record as not reviewed. For a review skill that is not installed the commit passes in the same way.
8. **The user can change the gate.** It is the row `builtin:ship-review` in the Practice pane ([ADR-0105](./0105-practice-loop.md)), with the tiers `deny` (the default), `nudge` (advice only) and `prompt` (silent), an off switch, and a text of the user's own. `MARVIN_DESIGN_HOOKS=measure` in the engine's environment records what would be refused, and `off` switches all such hooks off. Each of these also lifts rule 6.
9. **The blast radius is asked for as well.** When the project has a graph, a commit that needs a review also needs one `graph_change_impact` call in the turn. It has its own row, `builtin:ship-impact`, and refuses every time as well. The reason is in [ADR-0121](./0121-own-change-consequences-are-not-parked.md).
10. **It is open when git fails and closed when it breaks.** When git answers with an error, when the check takes longer than 20 seconds, or when the command is too much to read, the commit passes and `commit.check.skipped` is recorded with the reason. A fault inside the check itself refuses the commit.
11. **Large new files are not read.** An untracked file above 5 MB, or untracked files above 50 MB together, count as a large change.
12. **The skills come with MARVIN.** `pr-review` and `security-audit` are served from the app's own `skills` folder, or from `.claude/skills/` in a checkout of MARVIN, together with `systematic-debugging`, `test-driven-development` and `verification-before-completion`. A copy in the user's Claude skills folder, or in the project's `.marvin/skills/`, is used instead.

## Consequences

- A small commit is not held up; a commit with a boundary path needs both reviews.
- **The gate checks that a review ran, not that its findings were acted on.**
- It finds a commit behind `env`, variables, `( … )`, pipes, `bash -c`, `eval`, a trap, a substitution and a heredoc for a shell. It does not find one in an alias, in a script file, in a variable that holds the command, behind `ssh`, `docker exec`, `watch`, `flock` or `exec -a`, or in another language's own process call.
- `git merge`, `git rebase --continue`, `git cherry-pick` and `git revert` are not stopped, and neither are a push or a merge request.
- **What got past the gate is found afterwards** ([ADR-0158](./0158-the-working-rules-are-the-users.md), "The record of the reviews"): after each shell call by what was committed, and before a merge without the user by the branch as a whole.
- A commit the user makes in the Source Control pane or in a terminal is not checked.
- Boundary paths are recognised by name. A security change in a file with an ordinary name gets only the size rule.

## Where it is enforced

- `rust/hooks/src/design.rs`: `check_ship_review`, `check_ship_impact`, `apply_gate`.
- `rust/hooks/src/commit.rs`: `classify_ship_diff`, `SHIP_REVIEW_PR_FILES`, `SHIP_REVIEW_PR_LINES`, `DEADLINE`; `rust/hooks/src/adr.rs`: the shared boundary list; `rust/hooks/src/commit_command.rs`: `parse_commit_command`.
- `rust/hooks/src/reviewed.rs`: when a review counts, and what was committed without one.
- `rust/hooks/src/lib.rs`: `guard_pre`, the refusal when the check breaks.
- Tests: `rust/hooks/tests/ship.rs`, `rust/hooks/tests/reviewed.rs`, `rust/hooks/tests/commit.rs`, `rust/hooks/tests/faults.rs`.
- `rust/context/src/core_skills.rs`: `ADOPTED`; `scripts/build-rust-app.sh` puts the skills into the app.

## Alternatives not taken

- A stronger sentence in the prompt: that is what does not fire.
- The gate at `git push`: too late to change the commit, and the push may happen elsewhere.
- Let MARVIN run the review itself: a review takes a turn's worth of work, and a hook must answer quickly.
- The brake everywhere: a boundary change would pass by repetition.

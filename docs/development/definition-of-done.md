# Definition of done

"Done" means something different for an audit, a changelog entry and a task.
Without written criteria, work stays "mostly done" for weeks. State the criteria
for the piece of work at hand before you write code, and check against them, not
against a growing sense of what would be nice.

## Any piece of work

Three to five bullets, each one something an observer could mark "yes, that
happened" or "no, not yet". Improvements you notice on the way are listed as out
of scope and offered to the user, not added silently.

## A task

A task is done when:

1. **The code does what was asked.** A departure is written down in the commit
   or the record, not left for the reviewer to find.
2. **Only the files the task needs are touched.**
3. **The checks pass for what changed:** in `rust/`, format, Clippy and tests; in
   `macos/`, the build and `MARVINTests`. See [testing](./testing.md). A clean
   compile is a precondition, not proof.
4. **A test holds the new behaviour.** For a change to the permission rules, the
   turn gate, file containment or a route, the test is part of the task. It
   covers the new branch, not every line in the file.
5. **A change to a screen was looked at** at a narrow and a wide window size, in
   light and in dark.
6. **The documents that describe it are correct again:** the guide or reference
   page, the [roadmap](../roadmap.md), and the
   [changelog](../../CHANGELOG.md) if a user would notice the change.
7. **A decision record exists** if the change meets one of the triggers in the
   `marvin:adr` skill (`rust/context/src/core_skills.rs`).

## A changelog entry

1. It says what changed for the user, in plain words.
2. The commit body says what the author ran to know that it works. "Should work"
   is not a verification.
3. It links the decision record, if there is one.

## An audit

1. **Every important finding ends in one of three states:** fixed, with a test;
   deferred, as a roadmap entry that says why and what would unblock it; or given
   a lower severity, with the reason written beside it.
2. **Severity never drifts silently.** If the first judgement was wrong, say what
   changed.
3. **Findings that lead to later work have an entry of their own** in the roadmap
   or the tracker.
4. **An important fix is seen working in the app,** not only in a test.

Audits are working papers. What stays in the repository is the rule, the test or
the decision record that came out of them.

## What these rules are against

- Work that is "mostly done": land it, or write down what blocks it.
- A picture of a screen that no longer looks like that.
- An entry that does not say what was checked.
- A task called done because it compiled.

## Related

- [Testing](./testing.md)
- [Contributing](../../CONTRIBUTING.md)
- [`AGENTS.md`](../../AGENTS.md)

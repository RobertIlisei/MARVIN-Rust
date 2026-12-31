# Testing

## What to run

```bash
cd rust
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

cd ../macos
swift build && swift run MARVINTests
```

While you work, test one crate: `cargo test -p marvin-policy`. The crate names
are in each folder's `Cargo.toml`.

## Where tests live

| Area | Location |
|---|---|
| The engine | `rust/<crate>/tests/`, and small unit tests beside the code |
| The app's logic | `macos/MARVINTests/` tests `macos/MARVINLogic/` |

## What the tests may touch

- **No real Claude.** Turns run against a stand-in program. The few tests that need the real one are named `live_…` and are ignored unless you ask for them.
- **No outside service.** `cargo test` runs every test program with `rust/guard/run.sh`, which puts stand-ins first on the path and gives git no network.
- **No data of yours.** Tests use temporary folders and invented data. Do not let a test depend on disk space, on port 3030 or on your `~/.marvin/`.
- **No recording is edited to make a test pass.** Recorded sessions of the `claude` program are the contract the engine is tested against.

## Upgrading the `claude` program

Its protocol is not a public contract. After a change of `SDK_VERSION` in
`rust/claude-cli/src/lib.rs`, run the tests of `rust/claude-cli/` and the live
tests, and read the difference in the messages before you accept it.

## Screens

SwiftUI views have no automatic interface tests. Two scans in `MARVINTests` hold
the design rules (text size, colours, pane structure), and every view must be
listed in the [screen inventory](../design/screen-inventory.md). To look at a
screen without the app, render it to a picture:

```bash
scripts/app-for-checks.sh && cd macos
HOME=/tmp/demo/home CFFIXED_USER_HOME=/tmp/demo/home MARVIN_PORT=39467 \
  MARVIN_SNAPSHOT_VIEW=<id|all|list> MARVIN_SNAPSHOT_OUT=/tmp/surfaces .build/debug/MARVIN
```

`MARVIN_SNAPSHOT_MD=/tmp/chat.png .build/debug/MARVIN` does the same for the
chat's Markdown. Hover, focus and VoiceOver need the running app.

The script is there because `swift build` alone marks the app for the oldest
macOS it runs on, and macOS then gives it the look and the layout of that time.
`MARVIN_SNAPSHOT_VIEW` and the live check refuse such a build.

The windows of the checks and of the pictures are never on a display. They are
`CheckWindow`s, and every start of this kind calls `CheckWindows.keepOffDisplays`,
which ends the run with exit code 3 rather than show a window.

The Project Backlog and Plans windows have a check of their own. It opens the
real windows outside of every screen, with invented data and a home of its own,
sets their frames, and reads that the smallest size holds and that no control is
cut off or covered at ten widths:

```bash
scripts/panel-window-check.sh /tmp/pictures
```

## The app against a real engine

```bash
scripts/live-check.sh
```

It builds the engine, the stand-in for Claude and the app, and lets the app's
own services call that engine: what each pane reads, turns with permission
cards, cards that change before the click, mandates, rule sets, and calls
without the right key. Then it starts the engine again on files that are
damaged, empty or not allowed to be read, on a project whose folder is gone and
on a session without a record, and every screen's own reads run in each of these
states: one value of another kind must never cost a whole screen. Nothing on
the screen, no login, no network; a new temporary folder and a free port. Run
it after a change to a route or to something the app reads. The check is
`macos/MARVIN/LiveCheck.swift`, its damaged files are in `LiveCheckDamage.swift`.

`LiveCheckPace.swift` measures how long after the stand-in's step a tool or a
permission card is heard of, is in the chat and is a row (at most 0.5 s each),
and that the chat's size does not change while nothing happens. For this it lays
out the main window at three sizes, far outside of every screen, with scroll
bars that take room, whatever the setting of this Mac.

## On GitHub

[`.github/workflows/check.yml`](../../.github/workflows/check.yml) runs the same
checks. It is started by hand only, because a macOS runner costs money for every
minute. A push or a pull request starts nothing.

## Writing tests

Add a test with every change of behaviour, and a failing test first for a bug.
Test decisions, not views: a rule that needs no window belongs in `MARVINLogic`.

The repository ships the
[`test-driven-development`](../../.claude/skills/test-driven-development/SKILL.md)
and [`systematic-debugging`](../../.claude/skills/systematic-debugging/SKILL.md)
skills.

## Related

- [Workspace layout](./workspace.md)
- [Definition of done](./definition-of-done.md)
- [Contributing](../../CONTRIBUTING.md)

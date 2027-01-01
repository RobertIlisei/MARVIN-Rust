# Building the app

For people who change MARVIN. To use it, follow the
[quickstart](../docs/getting-started/quickstart.md).

## What you need

- A Mac with Apple Silicon and macOS 14 or later.
- Xcode and [XcodeGen](https://github.com/yonaskolb/XcodeGen) (`brew install xcodegen`), to build the app.
- A stable Rust toolchain from [rustup](https://rustup.rs), for the engine.
- For the Swift tests alone, Xcode's command line tools are enough.

## Build

All commands run in the repository's top folder.

```bash
scripts/build-rust-app.sh --release
```

`build-rust-app.sh` compiles the engine and the app, puts the engine and what it
needs into the bundle, and signs it ad hoc. It installs nothing.

| Command | Result |
|---|---|
| `scripts/build-rust-app.sh --release` | `macos/build-release/MARVIN.app`: MARVIN, with port 3030 and the data folder `~/.marvin/` |
| `scripts/build-rust-app.sh` | `macos/build-rust/MARVIN Rust.app`: the [development app](../docs/development/local-setup.md#the-development-app), with a port, a data folder and an icon of its own. It runs beside MARVIN |

- No build contains Claude Code. The engine runs the one that the user installed ([ADR-0023](../docs/decisions/0023-engine-bundled-in-the-app.md)).
- `--release` downloads a pinned Node (`scripts/fetch-node.sh`) and puts it into the bundle. The engine does not need it; language servers, plugins and commands of a turn can.
- To use the result, quit MARVIN and move the app to `~/Applications`. On macOS 26 an app that is signed ad hoc does not start from `/Applications` ([ADR-0027](../docs/decisions/0027-macos-26-gatekeeper-user-applications.md)).
- `MARVIN_BUILD_LOCK=<file>` makes builds in several checkouts take turns.
- `--replace` builds the same MARVIN in `macos/build-replace/`, for this Mac only: a licence that stops `--release` is a warning there.

There is no release. `scripts/package-release.sh` makes a zip from the
`--release` build and prints its SHA-256, and `packaging/homebrew/` holds the
cask, which installs nothing yet. How they get to users is in
[Releasing](../docs/development/releasing.md), and what is open in the
[roadmap](../docs/roadmap.md#in-flight).

## Licences of other projects

Most licences ask that their text goes with the program. For `--release` and
`--replace`, `scripts/third-party-notices.py` writes
`Contents/Resources/licenses/third-party.txt`: name, version, source, licence and
licence text of each crate, Swift package, grammar, icon set and skill from others
that is in the app. About MARVIN links to it. Node's texts are beside it in `node.txt`.

The script reads the sources that the build used and needs no network. It names
what is wrong and stops `--release` when

- a licence text is missing;
- a licence is not in its list `ALLOWED`, or is copyleft such as the GPL;
- the engine contains a crate that is not in the list.

What ships without a licence text has one in `packaging/licenses/`, with the
address it came from. `scripts/package-release.sh` makes no zip without the file,
or when it is marked as a draft, which `--replace` does instead of stopping.

Apple's Swift runtime is not in the list: its licence asks for no notice in
compiled programs.

## In Xcode

```bash
cd macos
xcodegen generate
open MARVIN.xcodeproj
```

The project file is made from `project.yml` and is not in git. Run `xcodegen
generate` again after files were added or removed.

An app started from Xcode or with `swift run MARVIN` has no engine in its bundle
and starts none. It uses the one that answers on `MARVIN_PORT`, by default 3030.
[Local setup](../docs/development/local-setup.md#the-engine-alone) says how to
run an engine by hand.

## Tests

```bash
cd macos
swift build && swift run MARVINTests
```

`MARVINTests` is an ordinary program, so the tests need no Xcode; `swift test`
finds nothing. Two suites are compiled only for one kind of build:

```bash
swift run -Xswiftc -DMARVIN_RUST MARVINTests            # the development app
swift run -Xswiftc -DMARVIN_RUST_REPLACES MARVINTests   # MARVIN with its engine
```

## Checks of the screens

These build the app and run it with a home folder of its own and invented data.
No window appears on a display, and no login is needed.

| Script | What it checks |
|---|---|
| `scripts/live-check.sh` | The app's services against a real engine, with a stand-in for Claude |
| `scripts/source-control-check.sh [folder]` | The Source Control pane while plain git changes the repository |
| `scripts/panel-window-check.sh [folder]` | The sizes and edges of the Project Backlog and Plans windows |
| `scripts/editor-check.sh [folder]` | The editor: typing, undo, paste, find, switching files, wrap, line numbers and marks. With `MARVIN_EDITOR_PART=speed`, how long it takes |
| `scripts/app-for-checks.sh` | Builds the app that the checks and the [pictures of screens](../docs/development/testing.md#screens) use |

The folder receives pictures. More in [Testing](../docs/development/testing.md).

## When something fails

| Message | What to do |
|---|---|
| `xcodegen: command not found` | `brew install xcodegen` |
| `swift build` does not find a package module | `swift package resolve` in `macos/` |
| MARVIN says that its port is in use | Another MARVIN or another program has port 3030. Quit it, then open MARVIN again. |
| macOS refuses to open the app | See [Troubleshooting](../docs/guides/troubleshooting.md#macos-refuses-to-open-the-app) |

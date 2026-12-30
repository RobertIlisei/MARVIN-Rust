# Local development setup

For work on MARVIN itself. To use MARVIN, see the
[Quickstart](../getting-started/quickstart.md).

## What you need

- An Apple Silicon Mac with macOS 14 or later.
- A stable Rust toolchain from [rustup](https://rustup.rs), with `rustfmt` and `clippy`. The code uses the 2024 edition.
- Xcode. For the tests alone, its command line tools are enough (`xcode-select --install`).
- [XcodeGen](https://github.com/yonaskolb/XcodeGen), to build the app (`brew install xcodegen`).
- `git`.
- Access to Claude, for real turns. See [Credentials](../security/credentials.md).

## Clone

```bash
git clone https://github.com/RobertIlisei/MARVIN.git
cd MARVIN
git config core.hooksPath .githooks   # refuses commit messages with session links
```

## Compile and test

```bash
cd rust && cargo build && cargo test --workspace
cd ../macos && swift build && swift run MARVINTests
```

More in [Testing](./testing.md).

## Build the app

The engine runs a pinned version of the `claude` program and ships it inside the
app. The version is `SDK_VERSION` in `rust/claude-cli/src/lib.rs`. Download it
once per version:

```bash
scripts/fetch-claude.sh
```

It comes from Anthropic's npm package, is checked against a checksum in the
script and goes to `vendor/claude/`. `MARVIN_CLAUDE_PACKAGE=<folder>` makes the
build use another copy of that package.

Then build one of the two apps. Neither command installs anything.

| Command | Result |
|---|---|
| `scripts/build-rust-app.sh --replace` | MARVIN, in `macos/build-replace/` |
| `scripts/build-rust-app.sh` | The development app, in `macos/build-rust/` |

`MARVIN_BUILD_LOCK=<file>` makes builds in several checkouts take turns, which
helps when memory is short.

## The development app

"MARVIN Dev" runs beside an installed MARVIN and shares nothing with it but your
`~/.claude/` folder.

| | MARVIN | MARVIN Dev |
|---|---|---|
| Port | 3030 | 3130 |
| Data | `~/.marvin/` | `~/.marvin-dev/` |
| App settings, logs, icon | its own | its own |
| Update check | yes | no |

- It does not open a project that MARVIN uses, because both would write the same `.marvin/` folder. It offers to work on a copy.
- It does not install, update or remove skills and plugins, because `~/.claude/` is shared.

## The engine alone

```bash
cd rust
cargo run -p marvin-engine
curl -s 127.0.0.1:3130/api/health     # in another terminal
```

Started this way, the engine uses the development port and data folder, and
refuses port 3030 and `~/.marvin/`. It also refuses to run turns until you allow
them. These variables are for development only:

| Variable | Default | Meaning |
|---|---|---|
| `MARVIN_PORT` | `3130` | Port of the engine |
| `MARVIN_DEV_DATA_DIR` | `~/.marvin-dev` | Data folder |
| `MARVIN_DEV_ALLOW_TURNS` | off | `1` allows turns. They use your Claude access and cost what they normally cost. |
| `MARVIN_DEV_CLAUDE` | none | Path of the `claude` program that turns run with |

## A throwaway project

```bash
mkdir -p ~/scratch/marvin-test && cd ~/scratch/marvin-test
git init && echo "# Test" > README.md && git add . && git commit -m initial
```

Open it in MARVIN to try edits and commands safely.

## Working on skills

Turns read skills from `~/.claude/skills/`, not from the repository's
`.claude/skills/`. `scripts/install-skills.sh` copies missing ones only; it does
not overwrite. To try an edit, copy the skill folder over by hand. MARVIN's own
`marvin:` skills are part of the engine
([`core_skills.rs`](../../rust/context/src/core_skills.rs)) and are written to
the data folder when a turn starts.

## Related

- [Workspace layout](./workspace.md)
- [Testing](./testing.md)
- [Contributing](../../CONTRIBUTING.md)
- [Environment variables](../reference/env-vars.md)

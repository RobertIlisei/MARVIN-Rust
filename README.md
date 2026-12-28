# MARVIN Rust

The engine behind [MARVIN](https://github.com/RobertIlisei/MARVIN), a macOS app for pair-programming with Claude, rewritten from TypeScript to Rust.

![Status: in development](https://img.shields.io/badge/status-in%20development-orange)
![Rust edition 2024](https://img.shields.io/badge/rust-edition%202024-b7410e)
![Platform: macOS on Apple Silicon](https://img.shields.io/badge/macOS-Apple%20Silicon-lightgrey)
[![Licence: MIT](https://img.shields.io/badge/licence-MIT-blue)](./LICENSE)

> [!IMPORTANT]
> There is no release yet. All parts are written and tested with invented data; a trial with a large set of real data has not been done. For daily work, use the original MARVIN.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/main-window-dark.png">
    <img src="./docs/assets/main-window-light.png" alt="MARVIN's main window: the project's files on the left, a Swift file in the editor, and a chat tab where the assistant has finished a small change and run its tests" width="900">
  </picture>
</p>

<p align="center"><sub>The window of the original MARVIN, drawn from sample data. MARVIN Rust keeps it and replaces the engine behind it.</sub></p>

## Contents

- [Why a rewrite](#why-a-rewrite)
- [Status](#status)
- [How it works](#how-it-works)
- [Getting started](#getting-started)
- [Configuration](#configuration)
- [Repository layout](#repository-layout)
- [Testing](#testing)
- [Documentation](#documentation)
- [Contributing](#contributing)
- [Security](#security)
- [Licence](#licence)

## Why a rewrite

The original engine is a Node.js server bundled with the app. The Rust engine is one program with no runtime to ship, and it is meant to behave the same.

Release builds of both engines on the same Mac, measured in turns. The original is MARVIN 1.4.6:

| | Original | Rust |
|---|---|---|
| Time to start | 0.45 s | 0.11 s |
| Memory after the start | 144 MB | 19 MB |
| Highest memory with seven busy tabs | 317 MB | 50 MB |
| First event after a message, seven tabs | 116 ms | 3 ms |
| Highest memory with a 2.7 GB data folder | 774 to 808 MB | 218 MB |

Times are medians, and the data is invented. The runs use a stand-in for Claude, so they show the engine's own work only. Claude itself does not get faster: most of a turn is spent waiting for the model. The last row was measured against 1.4.5.

## Status

| Part | State |
|---|---|
| Engine: files, Git, sessions, settings, code graph, safety rules, turns, worktrees, practice, supervisor | Written and connected |
| Comparison with MARVIN 1.4.6 | 59 scenarios of whole turns: 52 equal, 7 differ for a [known reason](./rust/bench/known.json) |
| Large comparison of the safety rules | 3.35 million inputs, no unexplained difference |
| Turns with the real Claude | Checked in 9 turns: answers, tools, rewind, permission cards, stop, quit, worktrees, two tabs, and read-only helpers that search files. The engine on its own refuses turns unless they are allowed |
| "MARVIN Rust" as a separate Mac app | Builds and runs; not released |
| MARVIN itself with this engine (version 1.5.0) | Builds; reads and writes the same data as 1.4.6, so going back is possible. See [`rust/REPLACE.md`](./rust/REPLACE.md) |
| Releases | None |

[`rust/MAP.md`](./rust/MAP.md) has the details: what each crate covers, how it was compared and what differs.

## How it works

```mermaid
flowchart LR
  subgraph mac["Your Mac"]
    app["Mac app<br/>SwiftUI"]
    engine["marvin-engine<br/>Rust, axum and tokio"]
    gate{"Tool gate"}
    claude["claude program"]
    repo[("Your project<br/>files, git, .marvin/")]
    data[("~/.marvin-rust/<br/>sessions, settings, costs")]
  end
  api["Anthropic or<br/>OpenRouter API"]

  app <-->|"HTTP on localhost:3130"| engine
  engine <-->|"JSON lines"| claude
  engine --> gate
  gate --> repo
  engine --> data
  claude <-->|HTTPS| api
```

- **The app talks to the engine over HTTP,** with the same routes and answers as the original.
- **The engine starts the `claude` program** and speaks its protocol directly, because Anthropic publishes no Agent SDK for Rust.
- **Tool calls pass the gate,** which allows them, refuses them or asks you.
- **"MARVIN Rust" stays apart from the original.** It has its own port and data folder. It refuses to start on port 3030 or with `~/.marvin` as its data folder, and it refuses projects that the original has registered. Only the build that replaces MARVIN uses that port and folder, and it refuses to start while another engine answers there.

The reasons behind these choices are in [`rust/DECISIONS.md`](./rust/DECISIONS.md).

## Getting started

### Requirements

- A Mac with Apple Silicon.
- A current stable Rust toolchain from [rustup](https://rustup.rs). The code uses the 2024 edition.
- `git`.

### Build

```bash
git clone https://github.com/RobertIlisei/MARVIN-Rust.git
cd MARVIN-Rust/rust
cargo build --release -p marvin-engine
```

### Run

```bash
MARVIN_RUST_TURNS=rust ./target/release/marvin-engine
```

In another terminal, check that it answers:

```bash
curl http://localhost:3130/api/health
```

Stop it with `Ctrl+C`. Its data is in `~/.marvin-rust`.

> [!WARNING]
> Do not use `bin/marvin` or the other scripts in `scripts/` from this repository. They come from the original and build or replace the normal MARVIN app. Only `scripts/build-rust-app.sh` belongs to MARVIN Rust.

### Build the Mac app

`scripts/build-rust-app.sh` builds `macos/build-rust/MARVIN Rust.app` and installs nothing. With `--replace` it builds MARVIN itself with this engine, in `macos/build-replace/`. It needs Xcode, `xcodegen` and the `claude` program of the Agent SDK version the engine speaks to; `MARVIN_CLAUDE_PACKAGE` names the folder of that package. The app runs beside the normal MARVIN, with its own port, data folder, settings and icon. It allows turns with Claude, and it does not open projects that belong to the normal MARVIN. See [`macos/BUILD.md`](./macos/BUILD.md).

## Configuration

The engine reads its settings from environment variables:

| Variable | Default | Meaning |
|---|---|---|
| `MARVIN_RUST_TURNS` | `original` | Set it to `rust` here. `original` needs the TypeScript engine, which is not in this repository |
| `MARVIN_RUST_ALLOW_TURNS` | off | `1` allows turns with Claude. They use your Claude login or API key and cost what they normally cost |
| `MARVIN_RUST_CLAUDE` | none | Path of the `claude` program that turns run with |
| `MARVIN_PORT` | `3130` | Port of the engine; 3030 is refused |
| `MARVIN_RUST_DATA_DIR` | `~/.marvin-rust` | Data folder; `~/.marvin` is refused |

## Repository layout

| Path | Content |
|---|---|
| [`rust/`](./rust) | The Cargo workspace with the engine |
| [`macos/`](./macos) | The Mac app, in Swift. Both apps are built from it |
| [`docs/`](./docs) | Guides, reference and decision records, written for the original |
| `bin/`, `scripts/` | Tools of the original, and `build-rust-app.sh` |

<details>
<summary><strong>The crates in <code>rust/</code></strong></summary>

| Folder | What it does |
|---|---|
| `app` | The `marvin-engine` program: routes, start-up checks and wiring |
| `base` | Small shared units: JSON, dates, file errors, the data folder |
| `claude-cli` | The protocol of the `claude` program |
| `context` | What a session starts with: prompt, project context, skills |
| `files` | Projects, the file tree, reading and writing files, Git |
| `followups` | Wakeups, background jobs, control tools, session routes |
| `graph` | The code graph tools |
| `hooks` | Design rules and the check at the end of a turn |
| `notes` | Backlog, memory and plans |
| `policy` | The safety rules: permission gate, write rules, containment |
| `practice` | Rules learned from past sessions, and the session auditor |
| `runner` | One turn of `claude` behind the gate |
| `sessions` | Session files, posture and cost |
| `settings` | Models, sign-in, skills, plugins, slash commands |
| `supervisor` | The optional supervisor over several tabs |
| `trees` | A tab's Git worktree, its integration, and rewind |
| `turns` | Running turns, questions and queued messages |
| `bench` | Compares whole turns with the original |

</details>

## Testing

```bash
cd rust
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

The tests use stand-ins for Claude, so they need no login and cost nothing. The comparison programs in the `difftest` folders and in `rust/bench` need the original engine next to this code, so they do not run from this repository alone.

## Documentation

| Document | Content |
|---|---|
| [`rust/MAP.md`](./rust/MAP.md) | State of every part, and the known differences |
| [`rust/DECISIONS.md`](./rust/DECISIONS.md) | Design decisions of the Rust version |
| [`rust/GLOSSARY.md`](./rust/GLOSSARY.md) | Terms used in the code |
| [`rust/REPLACE.md`](./rust/REPLACE.md) | MARVIN with this engine: how to switch and how to go back |
| [Claude protocol](./rust/research/claude-protocol.md) | How the engine talks to the `claude` program |
| [Turn engine plan](./rust/research/turn-engine-plan.md) | How the turn engine was split and built |
| [MARVIN's documentation](./docs/README.md) | What MARVIN does, for users. It describes the original engine |

## Contributing

This is a personal project with one maintainer. Read [CONTRIBUTING.md](./CONTRIBUTING.md) and the [code of conduct](./CODE_OF_CONDUCT.md) first. Two rules matter most here:

- The Rust engine does what the original does. A difference is a bug or a recorded decision.
- Where both could differ harmlessly, the Rust side is never the more permissive one.

## Security

MARVIN runs shell commands and edits files as your user. Do not report a vulnerability in a public issue; [SECURITY.md](./SECURITY.md) explains how to report one.

## Licence

[MIT](./LICENSE) © 2026 Robert Ilisei

# ADR-0023 — The app contains its engine

**Status:** Accepted · **Date:** 2026-05-19

## Context

Somebody who installs MARVIN should have to install one thing. The engine speaks the protocol of one version of the `claude` program, so whichever version happens to be on the machine is not good enough.

## Decision

1. **`MARVIN.app` carries in `Contents/Resources/` what a turn needs:** `marvin-engine`, the `claude` program, the script for the knowledge graph and five skills. It also carries a `node` for language servers, plugins and commands of a turn that need one; a `MARVIN_NODE` that the user set wins.
2. **The app starts the engine when it opens and ends it when it quits.** On quit it sends SIGTERM, waits up to 20 seconds for running turns to write their end, then kills it.
3. **Turns run the `claude` program from the bundle and no other.** The build records its size, and the app compares it before it starts the engine. If the program is missing or has another size, the app says so and no turn runs. An installed `claude` is not used instead.
4. **The build checks what it packs:** the version that the engine names must be the version of the package, and the program itself must report it.
5. **The engine's environment starts from the app's.** `/opt/homebrew/bin`, `/usr/local/bin` and `~/.local/bin` come first on `PATH`, because an app opened from the Finder has a short one. The data folder is `~/.marvin` unless `MARVIN_DATA_DIR` names another.
6. **The app is signed ad hoc and not notarized.** Where it can be installed is [ADR-0027](./0027-macos-26-gatekeeper-user-applications.md); how a download is checked is [ADR-0026](./0026-release-artefact-signing-minisign.md).
7. **A copy without a bundled engine starts none.** It connects to whatever engine runs on the port, which is how the app is developed.

## Consequences

- An update of the `claude` program is a release of MARVIN.
- The bundle is large, mostly because of `claude` and `node`.
- graphify and git are not in it.

## Where it is enforced

- `macos/MARVIN/SidecarManager.swift`, `macos/MARVINLogic/RustEngine.swift` (`claudeProgram`, `environment`, `searchPath`).
- `scripts/build-rust-app.sh` (what is packed and checked), `rust/claude-cli/src/lib.rs` (the version).

## Alternatives not taken

- **Use the `claude` on the machine.** It updates itself, and an unknown version can speak another protocol.
- **A Developer ID and notarization.** It costs money each year, which this project does not spend.

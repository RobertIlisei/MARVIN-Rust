# ADR-0023 — The app contains its engine

**Status:** Accepted · **Date:** 2026-05-19

## Context

Somebody who installs MARVIN should have to install one thing. The engine speaks the protocol of one version of the `claude` program, so whichever version happens to be on the machine is not good enough.

That program is Anthropic's, with all rights reserved. Who builds MARVIN for themselves takes it from Anthropic and puts it into their own app. A download that is offered to others may not pass it on.

## Decision

1. **`MARVIN.app` carries in `Contents/Resources/` what a turn needs:** `marvin-engine`, the `claude` program, the script for the knowledge graph and five skills. It also carries a `node` for language servers, plugins and commands of a turn that need one; a `MARVIN_NODE` that the user set wins. The build for download carries no `claude` program (rule 8).
2. **The app starts the engine when it opens and ends it when it quits.** On quit it sends SIGTERM, waits up to 20 seconds for running turns to write their end, then kills it.
3. **Turns run the `claude` program from the bundle and no other.** The build records its size, and the app compares it before it starts the engine. If the program is missing or has another size, the app says so and no turn runs. An installed `claude` is not used instead. In the build for download the program is the one of rule 9, in place of the one in the bundle.
4. **The build checks what it packs:** the version that the engine names must be the version of the package, and the program itself must report it.
5. **The engine's environment starts from the app's.** `/opt/homebrew/bin`, `/usr/local/bin` and `~/.local/bin` come first on `PATH`, because an app opened from the Finder has a short one. The data folder is `~/.marvin` unless `MARVIN_DATA_DIR` names another.
6. **The app is signed ad hoc and not notarized.** Where it can be installed is [ADR-0027](./0027-macos-26-gatekeeper-user-applications.md); how a download is checked is [ADR-0026](./0026-release-artefact-signing-minisign.md).
7. **A copy without a bundled engine starts none.** It connects to whatever engine runs on the port, which is how the app is developed.

**The build for download** (`scripts/build-rust-app.sh --release`)

8. **It does not contain the `claude` program.** Its `Info.plist` names Anthropic's npm package, the version, the SHA-512 of the package, the sizes, and the signature that the program must have. The build takes all of that from `scripts/fetch-claude.sh` and from the package that was checked there. Nothing is copied by hand.
9. **The app gets the program from that package, and only when the user says so.** It first shows what is fetched, from whom, the version and the size. The request goes to `registry.npmjs.org` and to no other address; a redirect is refused. Nothing is unpacked before the checksum is right. A package with a path outside its folder is refused as a whole, and only the program, its licence and its description are unpacked. The program must have the recorded size, Anthropic's signature, the recorded code hash and the right version. It is kept as Anthropic published it, in `~/Library/Application Support/MARVIN/claude/<version>/`, which only the user can read and write, and it gets there in one move: an install that was interrupted leaves no program.
10. **Size and signature are checked each time the engine starts.** If the program is missing or is another one, no turn runs; files, source control and the editor work. The app asks in the onboarding, on a later launch in a sheet, and on demand in the app menu. When the program is there, the app starts the engine again, because the engine reads the path at its start.
11. **Older versions are removed once the engine runs with the new one,** except a version that a running MARVIN uses.

## Consequences

- An update of the `claude` program is a release of MARVIN. In the build for download the user is asked again after such an update, for about 160 MB.
- The bundle is large, mostly because of `claude` and `node`.
- The build for download needs the network once before the first turn. If the package disappears from the registry, that version of MARVIN cannot be set up any more.
- The check at each start reads the whole program, about 340 MB: 0.13 seconds when the file is in memory.
- graphify and git are not in it.

## Where it is enforced

- `macos/MARVIN/SidecarManager.swift`, `macos/MARVINLogic/RustEngine.swift` (`claudeProgram`, `environment`, `searchPath`).
- `scripts/build-rust-app.sh` (what is packed and checked), `rust/claude-cli/src/lib.rs` (the version).
- `macos/MARVINLogic/ClaudeProgram.swift` (rules 8 to 11), `macos/MARVIN/ClaudeProgramService.swift`, `macos/MARVIN/ClaudeProgramViews.swift`; tests in `macos/MARVINTests/main.swift`: "the claude program a download does not carry".
- `scripts/package-release.sh`: no zip with a `claude` program in it, without a valid signature, with a folder of the build machine in a file, or without the licence of a program it carries.

## Alternatives not taken

- **Use the `claude` on the machine.** It updates itself, and an unknown version can speak another protocol.
- **A Developer ID and notarization.** It costs money each year, which this project does not spend.

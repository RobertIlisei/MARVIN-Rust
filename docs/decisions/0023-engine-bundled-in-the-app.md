# ADR-0023 — The app contains its engine, and the user installs Claude Code

**Status:** Accepted · **Date:** 2026-05-19 · **Rules 3 and 4:** 2027-01-01

## Context

Somebody who installs MARVIN should get an engine that fits the app. The program that talks to Claude is another matter: Claude Code is Anthropic's, with all rights reserved, it has an installer of its own, and it keeps itself up to date. MARVIN has no business passing it on, fetching it or updating it.

## Decision

1. **`MARVIN.app` carries in `Contents/Resources/` what is MARVIN's:** `marvin-engine`, the script for the knowledge graph and five skills. It also carries a `node` for language servers, plugins and commands of a turn that need one; a `MARVIN_NODE` that the user set wins.
2. **The app starts the engine when it opens and ends it when it quits.** On quit it sends SIGTERM, waits up to 20 seconds for running turns to write their end, then kills it.
3. **No build contains Claude Code, and MARVIN neither downloads, installs nor updates it.** The user installs it as [Anthropic describes](https://code.claude.com/docs/en/setup). Which one runs and how old it may be is [ADR-0073](./0073-claude-program-contract.md) rules 1 to 5.
4. **Without it everything but the turns works:** files, source control, editor, terminal, backlog. The onboarding, Settings ▸ Authentication and the chat, where a message could not be sent, say that Claude Code is needed, link to Anthropic's page, and look again when asked. Nothing has to be restarted after the installation.
5. **The engine's environment starts from the app's.** `/opt/homebrew/bin`, `/usr/local/bin` and `~/.local/bin` come first on `PATH`, because an app opened from the Finder has a short one. The data folder is `~/.marvin` unless `MARVIN_DATA_DIR` names another.
6. **The app is signed ad hoc and not notarized.** Where it can be installed is [ADR-0027](./0027-macos-26-gatekeeper-user-applications.md); how a download is checked is [ADR-0026](./0026-release-artefact-signing-minisign.md).
7. **A copy without a bundled engine starts none.** It connects to whatever engine runs on the port, which is how the app is developed.

## Consequences

- There are two things to install, and the second one is Anthropic's own installer.
- An update of Claude Code reaches MARVIN without a release of MARVIN. What guards against a version that behaves differently is in [ADR-0073](./0073-claude-program-contract.md).
- The largest part of the bundle is `node`.
- graphify and git are not in it either.

## Where it is enforced

- `macos/MARVIN/SidecarManager.swift`, `macos/MARVINLogic/RustEngine.swift` (`environment`, `searchPath`).
- `scripts/build-rust-app.sh` (what is packed). `scripts/package-release.sh`: no zip with a `claude` program in it, without a valid signature, with a folder of the build machine in a file, or without the licences of what it carries. `scripts/third-party-notices.py`: the licences of the libraries.
- `macos/MARVINLogic/ClaudeCode.swift` (the words and the link), `macos/MARVIN/OnboardingView.swift`, `macos/MARVIN/AuthSettingsSection.swift`; tests in `macos/MARVINTests/main.swift`: "Claude Code, which the user installs" and "the download for others".

## Alternatives not taken

- **Claude Code inside the app.** It may not be given to others, and every update of it would need a build of MARVIN.
- **The app downloads it from Anthropic's package.** MARVIN would be a second installer, with checksums, folders and old versions to look after, beside the one the user already has.
- **A Developer ID and notarization.** It costs money each year, which this project does not spend.

# ADR-0086 — The app says when a newer version exists, and installs nothing

**Status:** Accepted · **Date:** 2026-08-30

## Context

An app that is installed outside a store does not learn about new versions. A check on the network at every start is a request that the user did not make, and an automatic install would replace a program that runs shell commands for the user.

A second thing belongs here because it is about messages that nobody needs: many requests of the app are cancelled on purpose, for example when the user changes the tab. Shown as an error, a cancelled request looks like a fault.

## Decision

1. **The app asks once a day,** first 8 seconds after the start. It is one request without a sign-in to the newest release of MARVIN's repository on GitHub, with a limit of 10 seconds. Nothing about the user, the machine or a project is in it.
2. **A failed check is silent.**
3. **Versions are compared number by number.** Additions such as `+sha` and `-rc` are left out. A newer build is never told to update, and a version that cannot be read leads to no message.
4. **The message offers, it does not act.** It shows both versions as numbers, the command `brew update && brew upgrade --cask robertilisei/marvin/marvin-ai` with a button that copies it, and the release page with the notes and the download, for a copy that Homebrew did not install. The app does not run the command.
5. **"Skip" silences that one version,** "Later" only this message.
6. **"Check for Updates…" in the menu asks at once** and also names a version that was skipped. It answers when there is nothing new.
7. **A development build with its own data folder does not check.**
8. **A cancelled request is not an error.** The usual forms of a cancellation, also inside another error, are shown as nothing.

## Consequences

- Without a published release there is nothing to find. MARVIN's own check stays silent, and one that the user starts says so. The command in rule 4 works only once the release and the cask are [published](../development/releasing.md).
- The request shows GitHub that an app at this address asked.
- A check that the user starts always answers, also when the server could not be reached or its answer not be read. The answer stands in the list of notifications.
- Nothing in the engine or the app installs or checks the command line tools that MARVIN uses, such as graphify; each feature says itself what is missing.

## Where it is enforced

- `macos/MARVIN/UpdateService.swift`, `macos/MARVIN/UpdatePromptView.swift`, `macos/MARVIN/ContentView.swift`, `macos/MARVIN/MARVINApp.swift` (the menu).
- `macos/MARVINLogic/UpdateCheck.swift`, `macos/MARVINLogic/MarvinRepository.swift` (the page and the command), `macos/MARVINLogic/BenignCancellation.swift`. Tests: `macos/MARVINTests/main.swift`.

## Alternatives not taken

- **Update by itself:** a program with these rights is replaced only when the user does it.
- **Check at every start:** more requests than anybody needs.

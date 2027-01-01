# ADR-0027 — MARVIN is installed in `~/Applications`

**Status:** Accepted · **Date:** 2026-05-20

## Context

macOS 26 ends an app that is signed ad hoc as soon as it starts from `/Applications`: no window, no message. The same bundle runs from `~/Applications`. Removing the quarantine mark, signing again and switching Gatekeeper off do not change it. MARVIN is signed ad hoc ([ADR-0023](./0023-engine-bundled-in-the-app.md)).

## Decision

1. **MARVIN is installed in `~/Applications/MARVIN.app`.** The build script installs nothing; the user moves the app there. The Homebrew cask names the same folder.
2. **Only one MARVIN is installed.** A copy in `/Applications` is removed by the user. With two copies it would be a matter of chance which one opens.
3. **`/Applications` would need a notarized build,** and MARVIN has none ([ADR-0023](./0023-engine-bundled-in-the-app.md)).

## Consequences

- Each user of a Mac has their own copy.
- A user who moves the app to `/Applications` on macOS 26 gets an app that does not open and does not say why.

## Where it is enforced

- Nothing checks it while building. `docs/getting-started/quickstart.md` and `macos/BUILD.md` say it, and `packaging/homebrew/marvin-ai.rb` has it as `target`.

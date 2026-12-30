# ADR-0027 — MARVIN is installed in `~/Applications`

**Status:** Accepted · **Date:** 2026-05-20

## Context

macOS 26 ends an app that is signed ad hoc as soon as it starts from `/Applications`: no window, no message. The same bundle runs from `~/Applications`. Removing the quarantine mark, signing again and switching Gatekeeper off do not change it. MARVIN is signed ad hoc ([ADR-0023](./0023-engine-bundled-in-the-app.md)).

## Decision

1. **MARVIN is installed in `~/Applications/MARVIN.app`,** by `bin/marvin install-macos-app` and by `scripts/install.sh`. The release notes say the same for an install by hand.
2. **The install command removes a MARVIN in `/Applications`,** after it has quit it. With two copies it would be a matter of chance which one opens.
3. **`/Applications` becomes possible again only with a notarized build.**

## Consequences

- Each user of a Mac has their own copy.
- A user who moves the app to `/Applications` on macOS 26 gets an app that does not open and does not say why.

## Where it is enforced

- `bin/marvin` (`MACOS_APP_BUNDLE_DIR`, `MACOS_LEGACY_APP_BUNDLE_DIR`), `scripts/install.sh`, `scripts/uninstall.sh`, `.github/workflows/release.yml` (the notes).

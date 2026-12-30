---
description: Build MARVIN.app from this working tree.
---

Build the app from the working tree, for example to see a change in `macos/` or
`rust/` in the running app.

1. Run `scripts/build-rust-app.sh --replace` and show its log. It needs Xcode,
   `xcodegen`, a Rust toolchain and the `claude` program at the version the
   engine names. If it says that program is missing, set `MARVIN_CLAUDE_PACKAGE`
   as described in [local setup](../../docs/development/local-setup.md).
2. The result is `macos/build-replace/MARVIN.app`. The script installs nothing.
3. Tell the user where the app is. Putting it into `~/Applications` replaces the
   app they use, and it can only be done while MARVIN is closed. Ask before you
   do it, and never quit MARVIN for them.
4. After they have started it, check `curl -s localhost:3030/api/health` and name
   the version it reports.

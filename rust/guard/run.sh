#!/bin/sh
# Cargo's runner (.cargo/config.toml). A test binary gets stand-ins for the
# programs that write to outside services ahead of the installed ones, and a
# git that reaches no remote. `cargo run` is left as it is. An engine a test
# starts builds its own PATH: app/tests/guard holds it in a sandbox.
case "$1" in
*/deps/* | */out/*)
    bin=$(cd "$(dirname "$0")/bin" && pwd)
    export PATH="$bin:$PATH" GIT_ALLOW_PROTOCOL=file MARVIN_CLAUDE_BIN="$bin/claude"
    ;;
esac
exec "$@"

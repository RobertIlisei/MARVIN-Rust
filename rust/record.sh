#!/bin/sh
# Records the original engine against a throw-away fixture, then replays the
# recording against the original and against marvin-engine.
#   rust/record.sh            build what is missing, record, replay both
#   rust/record.sh replay     replay only
# Needs rust-anything 6.4.1, node and rg. No credential, no network.
# MARVIN_ORIGINAL_SERVER uses a build of the original that already exists.
# A free port and the two after it are used; MARVIN_ORIGINAL_PORT overrides.
set -eu
cd "$(dirname "$0")/.."
# The fixture only lives while this runs.
trap '[ ! -e /private/tmp/marvin-rust-fixture/.made-by-record ] || rm -rf /private/tmp/marvin-rust-fixture' EXIT
export PATH="$HOME/.cargo/bin:$PATH"

[ -f "${MARVIN_ORIGINAL_SERVER:-sidecar/.next/standalone/sidecar/server.js}" ] ||
  (cd sidecar && NEXT_TELEMETRY_DISABLED=1 nice -n 15 ./node_modules/.bin/next build)
(cd rust && nice -n 15 cargo build -j 4)

if [ "${1:-record}" = record ]; then
  python3 rust/record/cases.py >rust/record/cases.jsonl
  rm -rf rust/app-cases
  nice -n 15 rust-anything app record . --http --no-traps --timeout 90 --ready-timeout 120 \
    --normalize json --normalize timestamps \
    --normalize 'heap-used="heapUsedMb":\d+' --normalize 'rss="rssMb":\d+' \
    --normalize 'heap-share="share":[0-9.]+' --normalize 'uptime="uptimeMin":\d+' \
    --normalize 'mtime="mtime":[0-9.]+' \
    --normalize 'run-duration="durationMs":\d+,"sessionsRead"' \
    --normalize 'relative-date="relativeDate":"[^"]*"' \
    --normalize 'confirm-token="token":"[^"]*"' \
    --normalize 'next-build-id=\\"b\\":\\"[A-Za-z0-9_-]+' \
    --normalize 'generated-id="id":"(n-[0-9a-z-]+|[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})"' \
    --normalize 'supervisor-session="supervisorSessionId":"[0-9a-f-]+"' \
    --inputs rust/record/cases.jsonl -- sh rust/record/serve.sh original
  # The repository's own documented curl lines are not cases of this recording.
  rm -f rust/app-cases/http/example-*
  python3 - <<'PY'
import json
p = "rust/app-cases/rust-anything.json"
d = json.load(open(p))
d["recorded"] = [n for n in d["recorded"] if not n.startswith("example-")]
open(p, "w").write(json.dumps(d, indent=2) + "\n")
PY
fi
echo "== original"
nice -n 15 rust-anything app replay .
echo "== marvin-engine"
nice -n 15 rust-anything app replay . --build "sh rust/record/serve.sh engine"

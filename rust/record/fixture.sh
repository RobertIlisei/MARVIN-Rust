#!/bin/sh
# Builds the throw-away home and project the recordings run against. Everything
# in it is invented. The place is fixed because the recorded requests name it.
set -eu

ROOT=/private/tmp/marvin-rust-fixture
# Only ever remove a folder this script made.
if [ -e "$ROOT" ] && [ ! -e "$ROOT/.made-by-record" ]; then
  echo "refusing to remove $ROOT: not made by this script" >&2
  exit 1
fi
rm -rf "$ROOT"
mkdir -p "$ROOT"
: >"$ROOT/.made-by-record"

HOME_DIR="$ROOT/home"
DATA="$HOME_DIR/data"
DEMO="$ROOT/demo"
ID=private-tmp-marvin-rust-fixture-demo
S1=11111111-1111-4111-8111-111111111111
S2=22222222-2222-4222-8222-222222222222
AT=2026-01-05T10:00:00.000Z

export HOME="$HOME_DIR" TZ=UTC
export GIT_AUTHOR_NAME=Fixture GIT_AUTHOR_EMAIL=fixture@example.invalid
export GIT_COMMITTER_NAME=Fixture GIT_COMMITTER_EMAIL=fixture@example.invalid
export GIT_AUTHOR_DATE=2026-01-05T09:00:00Z GIT_COMMITTER_DATE=2026-01-05T09:00:00Z
export GIT_CONFIG_NOSYSTEM=1

mkdir -p "$HOME_DIR/.marvin" "$HOME_DIR/.claude/skills/demo-skill" "$DATA/sessions/$ID" "$ROOT/bin"
printf '[user]\n\tname = Fixture\n\temail = fixture@example.invalid\n[init]\n\tdefaultBranch = main\n[commit]\n\tgpgsign = false\n' >"$HOME_DIR/.gitconfig"
printf -- '---\nname: demo-skill\ndescription: An invented skill for the recordings.\n---\n\n# Demo skill\n\nSay hello.\n' >"$HOME_DIR/.claude/skills/demo-skill/SKILL.md"
printf '#!/bin/sh\necho "9.9.9 (Claude Code)"\n' >"$ROOT/bin/claude"
chmod +x "$ROOT/bin/claude"
# Reveal in Finder is never triggered for real.
printf '#!/bin/sh\nexit 0\n' >"$ROOT/bin/open"
chmod +x "$ROOT/bin/open"
# The file search shells out to ripgrep.
if rg=$(command -v rg); then ln -s "$rg" "$ROOT/bin/rg"; fi

# What the original MARVIN has: one project that is not the demo.
mkdir -p "$ROOT/listed"
printf '{"projects":[{"id":"private-tmp-marvin-rust-fixture-listed","name":"listed","workDir":"%s/listed","createdAt":"%s","lastUsedAt":null}]}' "$ROOT" "$AT" >"$HOME_DIR/.marvin/projects.json"

# The demo project.
mkdir -p "$DEMO/src" "$DEMO/docs/decisions" "$DEMO/.marvin/memory" "$DEMO/.marvin/backlog" "$DEMO/.marvin/plans"
cd "$DEMO"
printf '# Demo\n\nAn invented project.\n' >README.md
printf '# Instructions\n\nKeep it small.\n' >AGENTS.md
printf 'alpha\nbeta\ngamma\n' >src/main.txt
printf 'héllo wörld 👋\n' >src/unicode.txt
printf '# 0001 - An invented decision\n\nStatus: accepted\n\nUse plain files.\n' >docs/decisions/0001-plain-files.md
printf '.marvin/\ngraphify-out/\n' >.gitignore
# A one-pixel picture, and a graph of two nodes as graphify writes one.
mkdir -p assets graphify-out
echo iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg== | base64 -d >assets/pixel.png
printf '{"directed":false,"multigraph":false,"graph":{},"nodes":[{"id":"demo","label":"demo","file_type":"code","source_file":"src/main.txt","source_location":"L1","community":0},{"id":"alpha","label":"alpha","file_type":"code","source_file":"src/main.txt","source_location":"L2","community":0}],"links":[{"source":"demo","target":"alpha","relation":"calls","confidence":"EXTRACTED","source_file":"src/main.txt"}]}' >graphify-out/graph.json
printf '<!DOCTYPE html>\n<title>Invented graph</title>\n' >graphify-out/graph.html
git init -q
git add -A
git commit -q -m "first"
printf 'delta\n' >>src/main.txt
git add -A
git commit -q -m "second: add delta"
git branch feature/side
git init -q --bare "$ROOT/remote.git"
git remote add origin "$ROOT/remote.git"
git push -q -u origin main
printf 'stashed line\n' >>README.md
git stash push -q -m "invented stash"
printf 'staged line\n' >>AGENTS.md
git add AGENTS.md
printf 'epsilon\n' >>src/main.txt
printf 'new file\n' >src/untracked.txt

printf -- '- [Build order](memory/build-order.md) — build the engine before the window\n' >.marvin/memory.md
printf -- '---\nname: Build order\ndescription: build the engine before the window\ntype: project\n---\n\nThe engine comes first.\n' >.marvin/memory/build-order.md
for pair in "tidy-readme:Tidy the readme:open:low" "add-tests:Add a test for delta:open:high" "old-item:An item already done:done:medium"; do
  slug=${pair%%:*}; rest=${pair#*:}; title=${rest%%:*}; rest=${rest#*:}; status=${rest%%:*}; severity=${rest#*:}
  printf -- '---\nid: %s\ntitle: %s\nstatus: %s\nseverity: %s\nkind: unspecified\nblocked: false\nblockedOn: \nsessionId: %s\ncreated: %s\nupdated: %s\n---\n\nInvented body for %s.\n' "$slug" "$title" "$status" "$severity" "$S1" "$AT" "$AT" "$slug" >".marvin/backlog/$slug.md"
done
printf -- '- [Tidy the readme](backlog/tidy-readme.md)\n- [Add a test for delta](backlog/add-tests.md)\n' >.marvin/backlog.md
printf '# Invented plan\n\n## Steps\n\n1. [x] Read the file\n2. [ ] Change the file\n\n## Definition of Done\n\n- the file changed\n' >.marvin/plans/2026-01-05-invented-plan.md

# The registry of the version under test.
printf '{\n  "projects": [\n    {\n      "id": "%s",\n      "name": "demo",\n      "workDir": "%s",\n      "createdAt": "%s",\n      "lastUsedAt": null\n    }\n  ]\n}' "$ID" "$DEMO" "$AT" >"$DATA/projects.json"

# Two sessions, as the engine writes them.
for S in $S1 $S2; do
  {
    printf '{"type":"turn.user","at":"%s","message":"Invented question %s"}\n' "$AT" "$S"
    printf '{"type":"turn.started","at":"%s","marvinSessionId":"%s","projectId":"%s","model":"claude-opus-5","advisorModel":null,"runtimeMode":"opus","personality":"neutral","permissionStrategy":"gated","turnId":"turn-1","cwd":"%s","tree":{"mode":"shared"}}\n' "$AT" "$S" "$ID" "$DEMO"
    printf '{"type":"cli.event","at":"%s","event":{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"Invented answer — ünïcode 🙂"}]}}}\n' "$AT"
    printf '{"type":"turn.completed","at":"%s","durationMs":1200,"costUsd":0.01,"tokenUsage":{"input_tokens":10,"output_tokens":5},"sessionId":"sdk-%s"}\n' "$AT" "$S"
  } >"$DATA/sessions/$ID/$S.jsonl"
  printf '{"version":1,"marvinSessionId":"%s","projectId":"%s","workDir":"%s","createdAt":"%s","updatedAt":"%s","tree":{"mode":"shared"},"posture":{"personality":"neutral","permissionStrategy":"gated"},"title":"Invented tab"}' "$S" "$ID" "$DEMO" "$AT" "$AT" >"$DATA/sessions/$ID/$S.meta.json"
done
printf '{"plans":[{"id":"invented","title":"Invented plan","steps":[]}]}' >"$DATA/sessions/$ID/$S1.plans.json"

# Two repositories to install from, over `file://`.
for repo in skill-repo plugin-repo; do mkdir -p "$ROOT/$repo"; done
mkdir -p "$ROOT/skill-repo/skills/made-one" "$ROOT/skill-repo/skills/made-two"
printf -- '---\nname: made-one\ndescription: First invented skill.\n---\n\nOne.\n' >"$ROOT/skill-repo/skills/made-one/SKILL.md"
printf -- '---\nname: made-two\ndescription: Second invented skill.\n---\n\nTwo.\n' >"$ROOT/skill-repo/skills/made-two/SKILL.md"
mkdir -p "$ROOT/plugin-repo/.claude-plugin" "$ROOT/plugin-repo/commands"
printf '{"name":"invented-plugin","version":"1.0.0","description":"An invented plugin."}\n' >"$ROOT/plugin-repo/.claude-plugin/plugin.json"
printf -- '---\ndescription: Say hello.\n---\n\nHello.\n' >"$ROOT/plugin-repo/commands/hello.md"
for repo in skill-repo plugin-repo; do
  git -C "$ROOT/$repo" init -q
  git -C "$ROOT/$repo" add -A
  git -C "$ROOT/$repo" commit -q -m "first"
done

# Same file times on every build.
find "$ROOT" ! -type l -exec touch -h -t 202601050900.00 {} +

# What is recent, written after the touch: the watch lists a session only for a
# week, the cost summary counts today and the last seven days, and a notice
# lives a day. Every recorded time is normalised.
S3=33333333-3333-4333-8333-333333333333
S4=44444444-4444-4444-8444-444444444444
NOW=$(date -u +%Y-%m-%dT%H:%M:%S.000Z)
TOMORROW=$(date -u -v+1d +%Y-%m-%dT%H:%M:%S.000Z 2>/dev/null || date -u -d '+1 day' +%Y-%m-%dT%H:%M:%S.000Z)
# One finished turn that asked a question, one that never ended.
for S in $S3 $S4; do
  {
    printf '{"type":"turn.user","at":"%s","message":"Invented recent question %s — ünïcode 🙂"}\n' "$NOW" "$S"
    printf '{"type":"turn.started","at":"%s","marvinSessionId":"%s","projectId":"%s","model":"claude-opus-5","advisorModel":null,"personality":"neutral","permissionStrategy":"gated","turnId":"turn-%s"}\n' "$NOW" "$S" "$ID" "$S"
    printf '{"type":"cli.event","at":"%s","event":{"type":"assistant","session_id":"sdk-%s","message":{"content":[{"type":"tool_use","id":"u1","name":"Read","input":{"file_path":"src/main.txt"}},{"type":"tool_use","id":"u2","name":"mcp__marvin-graph__graph_summary","input":{}}]}}}\n' "$NOW" "$S"
  } >"$DATA/sessions/$ID/$S.jsonl"
done
printf '{"type":"turn.completed","at":"%s","durationMs":900,"costUsd":0.25,"tokenUsage":null,"sessionId":"sdk-%s"}\n' "$NOW" "$S3" >>"$DATA/sessions/$ID/$S3.jsonl"
printf '{"version":1,"marvinSessionId":"%s","projectId":"%s","workDir":"%s","createdAt":"%s","updatedAt":"%s","tree":{"mode":"shared"},"posture":{"model":"claude-opus-5","advisorModel":null,"personality":"neutral","permissionStrategy":"gated","thinkingMode":"high"},"lastTurn":{"turnId":"turn-3","startedAt":"%s","endedAt":"%s","outcome":"completed"},"attention":{"kind":"question","excerpt":"Shall I go on?","turnId":"turn-3","since":"%s"},"postureRevision":2,"postureAck":1,"laterField":{"kept":true}}' "$S3" "$ID" "$DEMO" "$NOW" "$NOW" "$NOW" "$NOW" "$NOW" >"$DATA/sessions/$ID/$S3.meta.json"
printf '{"version":1,"marvinSessionId":"%s","projectId":"%s","workDir":"%s","createdAt":"%s","updatedAt":"%s","tree":{"mode":"shared"},"posture":{"model":"claude-opus-5","advisorModel":null,"personality":"neutral","permissionStrategy":"auto","thinkingMode":"high"},"lastTurn":{"turnId":"turn-4","startedAt":"%s"},"title":"Invented unfinished tab"}' "$S4" "$ID" "$DEMO" "$NOW" "$NOW" "$NOW" >"$DATA/sessions/$ID/$S4.meta.json"

# A ledger with old and recent turns, two of them of one session.
{
  printf '{"entries":['
  printf '{"at":"2025-11-01T10:00:00.000Z","projectId":"%s","costUsd":1.5,"inputTokens":100,"outputTokens":50,"cacheCreationTokens":0,"cacheReadTokens":0},' "$ID"
  printf '{"id":"c1","v":2,"at":"%s","projectId":"%s","marvinSessionId":"%s","costUsd":0.1,"costKind":"billed","inputTokens":10,"outputTokens":5,"cacheCreationTokens":3,"cacheReadTokens":7,"model":"claude-opus-5","authMode":"anthropic-api"},' "$AT" "$ID" "$S1"
  printf '{"id":"c2","v":2,"at":"%s","projectId":"%s","marvinSessionId":"%s","costUsd":0.2,"costKind":"api-equivalent","inputTokens":20,"outputTokens":6,"cacheCreationTokens":0,"cacheReadTokens":9,"model":"claude-opus-5","authMode":"subscription","models":[{"model":"claude-opus-5","costUsd":0.2,"inputTokens":20,"outputTokens":6,"cacheReadTokens":9,"cacheCreationTokens":0}]},' "$NOW" "$ID" "$S3"
  printf '{"id":"c3","v":2,"at":"%s","projectId":"other-project","marvinSessionId":"%s","costUsd":0.30000000000000004,"costKind":"estimate","inputTokens":1,"outputTokens":1,"cacheCreationTokens":0,"cacheReadTokens":0,"authMode":"openrouter"}' "$NOW" "$S3"
  printf '],"claudeRateLimits":{"five_hour":{"type":"five_hour","status":"allowed","utilization":0.42,"resetsAt":4000000000,"at":"%s"}}}' "$NOW"
} >"$DATA/cost-tracker.json"

printf '[{"id":"n-first","text":"An invented notice for the fixture.","createdAt":"%s","expiresAt":"%s","author":"user"},{"id":"n-old","text":"Expired.","createdAt":"%s","expiresAt":"%s","author":"user"}]' "$NOW" "$TOMORROW" "$AT" "$AT" >"$DEMO/.marvin/notices.json"

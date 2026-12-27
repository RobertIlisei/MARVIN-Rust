#!/usr/bin/env python3
"""Writes the requests to record, in the order they run, as rust-anything's
`--inputs` lines. Run: python3 cases.py > cases.jsonl"""

import json
import sys
from urllib.parse import quote, urlencode

ROOT = "/private/tmp/marvin-rust-fixture"
DEMO = ROOT + "/demo"
ID = "private-tmp-marvin-rust-fixture-demo"
S1 = "11111111-1111-4111-8111-111111111111"
S2 = "22222222-2222-4222-8222-222222222222"
S3 = "33333333-3333-4333-8333-333333333333"
S4 = "44444444-4444-4444-8444-444444444444"
CLIENT = {"X-Marvin-Client": "1"}
JSON = {"X-Marvin-Client": "1", "content-type": "application/json"}

cases = []


def add(name, method, path, query=None, body=None, headers=None, raw=None):
    case = {"name": f"{len(cases) + 1:03d}-{name}", "method": method, "path": path}
    if query:
        case["path"] += "?" + urlencode(query, quote_via=quote)
    if headers is None:
        headers = {} if method == "GET" else (CLIENT if body is None and raw is None else JSON)
    if headers:
        case["headers"] = headers
    if body is not None:
        case["body"] = json.dumps(body, ensure_ascii=False)
    if raw is not None:
        case["body"] = raw
    cases.append(case)


def get(name, url, **query):
    add(name, "GET", url, query)


def token(name, method, path, query=None, body=None):
    """A request to a route that wants the per-boot supervisor token."""
    headers = {**(CLIENT if body is None else JSON), "x-marvin-supervisor-token": "{boot-token}"}
    add(name, method, path, query, body=body, headers=headers)


def confirmed(name, path, body):
    add(name, "POST", path, body=body, headers={**JSON, "x-marvin-confirmed": "{confirm-token}"})


def post(name, path, body=None, **kw):
    add(name, "POST", path, body=body, **kw)


W = {"workDir": DEMO}
C = {"cwd": DEMO}
P = {"projectId": ID}

# ---- reads ----------------------------------------------------------------
get("health", "/api/health")
get("projects", "/api/projects")
get("projects-active-none", "/api/projects/active")
get("projects-verify", "/api/projects/verify", path=DEMO)
get("projects-verify-missing", "/api/projects/verify", path=ROOT + "/nope")
get("projects-verify-file", "/api/projects/verify", path=DEMO + "/README.md")
get("projects-verify-no-path", "/api/projects/verify")
get("auth-config", "/api/auth/config")
get("models", "/api/models")
get("models-roles", "/api/models/roles")
get("cost", "/api/cost")
get("cost-session", "/api/cost", marvinSessionId=S1, **P)

get("sessions", "/api/sessions", **P)
get("sessions-no-project", "/api/sessions")
get("sessions-unknown-project", "/api/sessions", projectId="nothing-here")
get("session-read", f"/api/sessions/{S1}", **P)
get("session-tail", f"/api/sessions/{S1}", tail="2", **P)
get("session-missing", "/api/sessions/99999999-9999-4999-8999-999999999999", **P)
get("session-bad-id", "/api/sessions/bad%20id!", **P)
get("session-meta", "/api/sessions/meta", sessionId=S1, **P)
get("session-meta-missing", "/api/sessions/meta", **P)
get("session-meta-escape", "/api/sessions/meta", sessionId="../../projects", **P)
get("session-plans", "/api/sessions/plans", sessionId=S1, **P)
get("session-plans-none", "/api/sessions/plans", sessionId=S2, **P)
get("session-plans-bad-id", "/api/sessions/plans", sessionId="../x", **P)
get("session-interrupted", "/api/sessions/interrupted", **P)
get("session-watch", "/api/sessions/watch", **P)
get("session-watch-none", "/api/sessions/watch")
get("session-stop-all-no-header", "/api/session/stop-all", **P)
add("session-stop-all", "GET", "/api/session/stop-all", {"marvinSessionId": S1, **P}, headers=CLIENT)
get("wakeups", "/api/wakeups", **P)
get("background-jobs", "/api/background-jobs", sessionId=S1)
get("background-jobs-none", "/api/background-jobs")
get("worktrees", "/api/worktrees", **C)
get("worktrees-no-cwd", "/api/worktrees")
get("worktrees-job", "/api/worktrees/job", **C)

get("files-tree", "/api/files/tree", **C)
get("files-tree-depth", "/api/files/tree", depth="1", **C)
get("files-tree-no-cwd", "/api/files/tree")
get("files-content", "/api/files/content", path="src/main.txt", **C)
get("files-content-unicode", "/api/files/content", path="src/unicode.txt", **C)
get("files-content-escape", "/api/files/content", path="../elsewhere", **C)
get("files-content-outside", "/api/files/content", path="/etc/hosts", **C)
get("files-content-missing", "/api/files/content", path="src/nope.txt", **C)
get("files-content-dir", "/api/files/content", path="src", **C)
get("files-content-no-path", "/api/files/content", **C)
get("files-raw", "/api/files/raw", path="README.md", **C)
get("files-raw-png", "/api/files/raw", path="assets/pixel.png", **C)
get("files-raw-escape", "/api/files/raw", path="../../x", **C)
get("files-search", "/api/files/search", q="alpha", **C)
get("files-search-no-q", "/api/files/search", **C)
get("files-status", "/api/files/status", **C)

get("git-status", "/api/git/status", **C)
get("git-status-not-repo", "/api/git/status", cwd=ROOT + "/bin")
get("git-status-missing", "/api/git/status")
get("git-log", "/api/git/log", **C)
get("git-log-path", "/api/git/log", path="src/main.txt", limit="1", **C)
get("git-graph", "/api/git/graph", **C)
get("git-graph-all", "/api/git/graph", all="1", limit="5", **C)
get("git-diff", "/api/git/diff", path="src/main.txt", **C)
get("git-diff-staged", "/api/git/diff", path="AGENTS.md", mode="staged", **C)
get("git-diff-bad-path", "/api/git/diff", path="../x", **C)
get("git-branch", "/api/git/branch", **C)
get("git-repos", "/api/git/repos", **C)
get("git-stash", "/api/git/stash", **C)
get("changes", "/api/changes", **C)
get("changes-diff", "/api/changes/diff", path="src/main.txt", **C)
get("changes-diff-no-path", "/api/changes/diff", **C)
get("changes-session", "/api/changes", marvinSessionId=S1, **C)
get("changes-diff-session", "/api/changes/diff", path="src/main.txt", marvinSessionId=S1, **C)

get("backlog", "/api/backlog", **W)
get("backlog-status", "/api/backlog", status="done", **W)
get("backlog-counts", "/api/backlog/counts", **W)
get("backlog-groom", "/api/backlog/groom", **W)
get("backlog-unregistered", "/api/backlog", workDir=ROOT + "/bin")
get("backlog-relative", "/api/backlog", workDir="demo")
get("backlog-no-workdir", "/api/backlog")
get("context", "/api/context", **W)
get("context-no-workdir", "/api/context")
get("commands", "/api/commands", **W, **P)
get("commands-no-workdir", "/api/commands")
get("graph-html-none", "/api/graph/html", cwd=ROOT + "/bin")
get("graph-html", "/api/graph/html", **C)
get("graph-query", "/api/graph/query", q="demo", **C)
get("graph-query-summary", "/api/graph/query", **C)
get("graph-query-no-cwd", "/api/graph/query")
get("audit", "/api/audit", **W)
get("audit-auto", "/api/audit/auto", **C)
get("audit-auto-no-cwd", "/api/audit/auto")
get("notices", "/api/notices", **P)
get("notices-unknown", "/api/notices", projectId="nothing-here")
get("plugins", "/api/plugins", **W)
get("plugins-no-workdir", "/api/plugins")
get("skills", "/api/skills", **W)
get("skills-no-workdir", "/api/skills")
get("skills-content", "/api/skills/content", path=ROOT + "/home/.claude/skills/demo-skill/SKILL.md")
get("skills-content-escape", "/api/skills/content", path=ROOT + "/home/data/projects.json")
get("skills-park", "/api/skills/park", **W)
get("honeycomb-config", "/api/honeycomb/config", **C)
get("honeycomb-config-no-cwd", "/api/honeycomb/config")
get("practice", "/api/practice", **P)
get("practice-unknown", "/api/practice", projectId="nothing-here")

get("supervisor-no-token", "/api/supervisor", **P)
get("supervisor-ledger", "/api/supervisor/ledger", **P)
get("supervisor-inbox", "/api/supervisor/inbox", **P)
get("supervisor-queue", "/api/supervisor/queue", **P)
get("supervisor-message", "/api/supervisor/message", **P)
get("supervisor-follows", "/api/supervisor/follows", **P)
get("supervisor-merge", "/api/supervisor/merge", **P)
get("supervisor-stats", "/api/supervisor/stats", **P)
get("supervisor-inbox-bad-state", "/api/supervisor/inbox", state="nope", **P)

get("chat-resume-none", "/api/chat/resume", marvinSessionId=S1)
get("chat-resume-no-id", "/api/chat/resume")
get("chat-announce-no-project", "/api/chat/announce")
get("no-such-route", "/api/nope")
add("method-not-allowed", "DELETE", "/api/health")

# ---- the routes behind the supervisor token -------------------------------
for name, path in [
    ("supervisor", ""), ("ledger", "/ledger"), ("inbox", "/inbox"), ("queue", "/queue"),
    ("message", "/message"), ("follows", "/follows"), ("merge", "/merge"), ("stats", "/stats"),
]:
    token(f"token-{name}", "GET", "/api/supervisor" + path, P)
token("token-notices", "GET", "/api/notices", P)
token("token-notices-unknown", "GET", "/api/notices", {"projectId": "nothing-here"})

# ---- refusals the original makes on writes --------------------------------
post("csrf-no-header", "/api/backlog", {"workDir": DEMO, "title": "x"}, headers={"content-type": "application/json"})
post("csrf-bad-origin", "/api/backlog", {"workDir": DEMO, "title": "x"}, headers={**JSON, "Origin": "http://evil.example"})
post("csrf-cross-site", "/api/backlog", {"workDir": DEMO, "title": "x"}, headers={**JSON, "Sec-Fetch-Site": "cross-site"})
post("bad-json", "/api/backlog", raw="{not json")
post("chat-no-message", "/api/chat", {"cwd": DEMO})
post("chat-no-cwd", "/api/chat", {"message": "hi"})
post("chat-relative-cwd", "/api/chat", {"message": "hi", "cwd": "demo"})
post("chat-unregistered", "/api/chat", {"message": "hi", "cwd": ROOT + "/bin"})
post("chat-cancel-none", "/api/chat/cancel", {"marvinSessionId": S1})
post("chat-cancel-no-id", "/api/chat/cancel", {})
post("confirm-unknown", "/api/confirm", {"turnId": "t", "toolUseId": "u", "decision": "allow"})
post("confirm-missing", "/api/confirm", {})
post("confirm-answer-missing", "/api/confirm/answer", {})

# ---- projects, sessions, settings -----------------------------------------
add("projects-active-set", "PUT", "/api/projects/active", body={"id": ID})
get("projects-active", "/api/projects/active")
post("projects-add-missing", "/api/projects", {})
post("projects-add-not-there", "/api/projects", {"workDir": ROOT + "/nope"})
post("projects-add", "/api/projects", {"name": "bin", "workDir": ROOT + "/bin"})
add("projects-remove", "DELETE", "/api/projects", {"id": "private-tmp-marvin-rust-fixture-bin"})
add("projects-remove-no-id", "DELETE", "/api/projects")

add("session-meta-rename", "PUT", "/api/sessions/meta", body={"projectId": ID, "sessionId": S1, "title": "Renamed tab"})
add("session-meta-unknown-project", "PUT", "/api/sessions/meta", body={"projectId": "nothing-here", "sessionId": S1, "title": "x"})
add("session-meta-no-ids", "PUT", "/api/sessions/meta", body={})
add("session-posture", "PUT", "/api/sessions/posture", body={"projectId": ID, "marvinSessionId": S1, "posture": {"personality": "marvin", "mode": "plan"}})
add("session-posture-bad", "PUT", "/api/sessions/posture", body={"projectId": ID, "marvinSessionId": S1, "posture": {"nope": 1}})
add("session-plans-put", "PUT", f"/api/sessions/plans?projectId={ID}&sessionId={S2}", body={"plans": []})
get("session-plans-after", "/api/sessions/plans", sessionId=S2, **P)
post("session-attention", "/api/sessions/attention", {"projectId": ID, "marvinSessionId": S1})
post("session-attention-missing", "/api/sessions/attention", {})
post("session-close-missing", "/api/sessions/close", {})
post("session-resume-missing", "/api/sessions/resume", {})
post("session-rewind-missing", "/api/sessions/rewind", {})
post("session-sync-missing", "/api/sessions/sync", {})
post("session-stop-all-none", "/api/session/stop-all", {"projectId": ID})
add("wakeup-remove-no-id", "DELETE", "/api/wakeups")
add("wakeup-remove-unknown", "DELETE", "/api/wakeups?" + urlencode({"id": "nope", **P}))
add("background-jobs-stop-unknown", "DELETE", "/api/background-jobs?" + urlencode({"id": "nope", "sessionId": S1}))
add("models-roles-patch-bad", "PATCH", "/api/models/roles", body={"roles": "nope"})
add("models-roles-bad", "PUT", "/api/models/roles", body={"role": "nope", "model": None})
add("auth-config-bad", "POST", "/api/auth/config", body={"mode": "nope"})
add("auth-config-save", "POST", "/api/auth/config", body={"mode": "cli"})
get("auth-config-after", "/api/auth/config")
add("auth-config-delete", "DELETE", "/api/auth/config")

# ---- files ----------------------------------------------------------------
F = "/api/files/write/"
post("save-token", F + "confirm", {"cwd": DEMO, "op": {"kind": "create-file", "path": DEMO + "/src/saved.txt", "bytes": 6}})
post("file-save", F + "save", {"cwd": DEMO, "path": "src/saved.txt", "content": "saved\n"})
post("file-save-existing", F + "save", {"cwd": DEMO, "path": "src/unicode.txt", "content": "nouă 🙂\n"})
post("file-save-escape", F + "save", {"cwd": DEMO, "path": "../escaped.txt", "content": "x"})
post("file-create-dir", F + "create", {"cwd": DEMO, "path": "src/made", "kind": "dir"})
post("file-create", F + "create", {"cwd": DEMO, "path": "src/made/a.txt", "kind": "file", "content": "a\n"})
post("file-create-exists", F + "create", {"cwd": DEMO, "path": "src/made/a.txt", "kind": "file", "content": "b\n"})
post("file-rename", F + "rename", {"cwd": DEMO, "from": "src/made/a.txt", "to": "src/made/b.txt"})
post("file-move", F + "move", {"cwd": DEMO, "from": ["src/made/b.txt"], "to": "src"})
post("file-delete", F + "delete", {"cwd": DEMO, "paths": ["src/b.txt"], "mode": "permanent"})
post("file-delete-missing", F + "delete", {"cwd": DEMO})
post("delete-token", F + "confirm", {"cwd": DEMO, "op": {"kind": "delete-permanent", "paths": [DEMO + "/src/made"]}})
confirmed("file-delete-confirmed", F + "delete", {"cwd": DEMO, "paths": ["src/made"], "mode": "permanent"})
BOUNDARY = "fixture-boundary"
multipart = "".join(
    f'--{BOUNDARY}\r\nContent-Disposition: form-data; name="{n}"{extra}\r\n\r\n{v}\r\n'
    for n, extra, v in [
        ("cwd", "", DEMO),
        ("destDir", "", "src"),
        ("file", '; filename="up.txt"\r\nContent-Type: text/plain', "uploaded ünï\n"),
    ]
) + f"--{BOUNDARY}--\r\n"
UPLOAD = {**CLIENT, "content-type": f"multipart/form-data; boundary={BOUNDARY}"}
add("file-upload", "POST", F + "upload", raw=multipart, headers=UPLOAD)
add("file-upload-not-multipart", "POST", F + "upload", raw="plain", headers={**CLIENT, "content-type": "text/plain"})
get("file-after-writes", "/api/files/tree", **C)
get("file-uploaded-content", "/api/files/content", path="src/up.txt", **C)
post("changes-resolve-missing", "/api/changes/resolve", {"cwd": DEMO})
post("changes-resolve", "/api/changes/resolve", {"cwd": DEMO, "path": "src/main.txt", "action": "accept"})
post("files-reveal-missing", "/api/files/reveal", {"cwd": DEMO})

# ---- git ------------------------------------------------------------------
G = "/api/git/"
post("git-stage", G + "stage", {"cwd": DEMO, "paths": ["src/untracked.txt"]})
post("git-stage-escape", G + "stage", {"cwd": DEMO, "paths": ["../x"]})
post("git-unstage", G + "unstage", {"cwd": DEMO, "paths": ["src/untracked.txt"]})
post("git-commit-no-message", G + "commit", {"cwd": DEMO})
post("git-commit", G + "commit", {"cwd": DEMO, "message": "third: staged line"})
post("git-commit-nothing", G + "commit", {"cwd": DEMO, "message": "nothing"})
post("git-branch-create", G + "branch/create", {"cwd": DEMO, "name": "topic/new"})
post("git-branch-create-exists", G + "branch/create", {"cwd": DEMO, "name": "topic/new"})
post("git-branch-create-bad", G + "branch/create", {"cwd": DEMO, "name": "-bad"})
post("git-branch-switch-dirty", G + "branch/switch", {"cwd": DEMO, "name": "feature/side"})
post("git-branch-switch-missing", G + "branch/switch", {"cwd": DEMO, "name": "nope"})
post("git-branch-delete", G + "branch/delete", {"cwd": DEMO, "name": "topic/new"})
post("git-confirm-discard", G + "confirm", {"cwd": DEMO, "op": {"kind": "discard", "paths": ["src/main.txt"], "mode": "working"}})
confirmed("git-discard", G + "discard", {"cwd": DEMO, "paths": ["src/main.txt"], "mode": "working"})
post("git-discard-no-token", G + "discard", {"cwd": DEMO, "paths": ["src/main.txt"], "mode": "working"})
post("git-discard-missing", G + "discard", {"cwd": DEMO})
post("git-stash-push", G + "stash", {"cwd": DEMO, "action": "push", "message": "second invented stash"})
post("git-stash-bad", G + "stash", {"cwd": DEMO, "action": "nope"})
post("git-fetch", G + "fetch", {"cwd": DEMO})
post("git-pull", G + "pull", {"cwd": DEMO, "strategy": "ff-only"})
post("git-push", G + "push", {"cwd": DEMO})
get("git-after-writes", "/api/git/graph", **C)

# ---- backlog, notices, skills, plugins ------------------------------------
post("backlog-add", "/api/backlog", {"workDir": DEMO, "title": "An invented follow-up", "body": "Body.", "severity": "low"})
post("backlog-add-no-title", "/api/backlog", {"workDir": DEMO})
post("backlog-add-bad-severity", "/api/backlog", {"workDir": DEMO, "title": "t", "severity": "huge"})
add("backlog-resolve", "PATCH", "/api/backlog", body={"workDir": DEMO, "id": "tidy-readme", "status": "done", "note": "done"})
add("backlog-patch-missing-item", "PATCH", "/api/backlog", body={"workDir": DEMO, "id": "no-such", "status": "done"})
add("backlog-patch-no-id", "PATCH", "/api/backlog", body={"workDir": DEMO})
get("backlog-after", "/api/backlog", **W)
post("backlog-promote-missing", "/api/backlog/promote-issue", {"workDir": DEMO})
post("notice-add", "/api/notices", {"projectId": ID, "text": "An invented notice.", "ttlHours": 24})
get("notices-after", "/api/notices", **P)
add("notice-remove-no-token", "DELETE", "/api/notices?" + urlencode({"projectId": ID, "id": "nope"}))
token("token-notice-add", "POST", "/api/notices", body={"projectId": ID, "text": "An invented notice.", "ttlHours": 24})
token("token-notices-after", "GET", "/api/notices", P)
token("token-notice-remove-missing", "DELETE", "/api/notices", {"projectId": ID, "id": "nope"})
post("skills-enable", "/api/skills/enable", {"workDir": DEMO, "enabled": ["demo-skill"]})
post("skills-enable-bad", "/api/skills/enable", {"workDir": DEMO, "enabled": "demo-skill"})
post("skills-enable-unregistered", "/api/skills/enable", {"workDir": ROOT + "/bin", "enabled": []})
get("skills-after", "/api/skills", **W)
post("skills-park", "/api/skills/park", {"workDir": DEMO, "parkedNames": ["other-skill"], "note": "later"})
add("skills-unpark", "DELETE", "/api/skills/park?" + urlencode(W))
post("skills-scaffold", "/api/skills/scaffold", {"workDir": DEMO, "name": "made-here", "description": "Invented.", "body": "# Made\n"})
post("skills-scaffold-bad", "/api/skills/scaffold", {"workDir": DEMO, "name": "Bad Name", "description": "x"})
post("skills-add-missing", "/api/skills/add", {})
post("plugins-set", "/api/plugins", {"workDir": DEMO, "enabled": []})
post("plugins-set-bad", "/api/plugins", {"workDir": DEMO, "enabled": "x"})
post("plugins-install-missing", "/api/plugins/install", {})
post("plugins-update-check", "/api/plugins/update", {"checkOnly": True, "all": True})
post("honeycomb-save", "/api/honeycomb/config", {"cwd": DEMO, "apiKey": "invented-key-0000", "environment": "test", "apiUrl": "https://api.invented.honeycomb.io"})
post("honeycomb-save-bad-url", "/api/honeycomb/config", {"cwd": DEMO, "apiKey": "invented-key-0000", "environment": "test", "apiUrl": "https://evil.example"})
add("honeycomb-delete", "DELETE", "/api/honeycomb/config?" + urlencode(C))
post("honeycomb-test-missing", "/api/honeycomb/test", {})
post("audit-missing", "/api/audit", {})
post("graph-query-post", "/api/graph/query", {"cwd": DEMO, "q": "alpha", "limit": 5})
post("graph-query-post-no-cwd", "/api/graph/query", {"q": "x"})

# ---- practice -------------------------------------------------------------
post("practice-run", "/api/practice/run", {"projectId": ID})
post("practice-config", "/api/practice", {"projectId": ID, "config": {}})
post("practice-findings-missing", "/api/practice/findings", {"projectId": ID})
post("practice-rules-missing", "/api/practice/rules", {"projectId": ID})
post("practice-fit", "/api/practice/fit", {"projectIds": [ID]})
post("practice-draft-missing", "/api/practice/draft", {"projectId": ID})

# ---- supervisor switches --------------------------------------------------
SUP = "/api/supervisor"
for action, extra in [
    ("start", {}),
    ("mode", {"mode": "shadow"}),
    ("cap", {"capUsd": 3}),
    ("cap", {"capUsd": -1}),
    ("delegate", {"marvinSessionId": S1, "level": "observe"}),
    ("delegate", {"marvinSessionId": S1, "level": "nope"}),
    ("autonomy", {"category": "nope", "value": "shadow"}),
    ("personality", {"personality": "neutral"}),
    ("charter", {"text": "Invented charter."}),
    ("pause", {}),
    ("nope", {}),
    ("stop", {}),
]:
    token(f"supervisor-{action}", "POST", SUP, body={"action": action, "projectId": ID, **extra})
token("supervisor-after", "GET", SUP, P)
token("supervisor-ledger-after", "GET", SUP + "/ledger", P)
post("supervisor-switch-no-token", SUP, {"action": "start", "projectId": ID})
token("supervisor-queue-cap", "POST", SUP + "/queue", body={"projectId": ID, "action": "cap", "cap": 2})
token("supervisor-queue-bad", "POST", SUP + "/queue", body={"projectId": ID, "action": "nope"})
token("supervisor-follows-bad", "POST", SUP + "/follows", body={"projectId": ID, "action": "nope"})
token("supervisor-inbox-missing", "POST", SUP + "/inbox", body={"projectId": ID})
token("supervisor-merge-bad", "POST", SUP + "/merge", body={"projectId": ID, "action": "nope"})
token("supervisor-message-empty", "POST", SUP + "/message", body={"projectId": ID, "text": ""})
token("supervisor-reveal-missing", "POST", SUP + "/reveal", body={"projectId": ID})
post("worktrees-bad-action", "/api/worktrees", {"cwd": DEMO, "action": "nope"})

# ---- the ported backlog and plan routes ----------------------------------
def patch(name, **body):
    add(name, "PATCH", "/api/backlog", body={"workDir": DEMO, **body})


post("backlog-full-add", "/api/backlog", {"workDir": DEMO, "title": "Retry the invented upload after a timeout", "body": "See src/missing.ts and ADR-0001.", "priority": "high"})
post("backlog-full-again", "/api/backlog", {"workDir": DEMO, "title": "Retry the invented upload after a timeout"})
post("backlog-restated", "/api/backlog", {"workDir": DEMO, "title": "After a timeout, retry the invented upload"})
post("backlog-long-title", "/api/backlog", {"workDir": DEMO, "title": "x" * 121})
post("backlog-long-body", "/api/backlog", {"workDir": DEMO, "title": "A body over the cap", "body": "y" * 2001})
post("backlog-too-large", "/api/backlog", {"workDir": DEMO, "title": "t", "body": "z" * 17000})
post("backlog-add-null-severity", "/api/backlog", {"workDir": DEMO, "title": "Null severity", "severity": None})
post("backlog-add-number-title", "/api/backlog", {"workDir": DEMO, "title": 7})
post("backlog-add-unregistered", "/api/backlog", {"workDir": ROOT + "/bin", "title": "t"})
patch("backlog-edit", id="add-tests", severity="med", body="Rewritten: invented body.", kind="test", blocked=True, blockedOn="an invented reason")
patch("backlog-edit-bad-kind", id="add-tests", kind="epic")
patch("backlog-edit-bad-status", id="add-tests", status="closed")
patch("backlog-edit-bad-severity", id="add-tests", severity="urgent")
patch("backlog-edit-nothing", id="add-tests", note="only a note")
patch("backlog-edit-huge-body", id="add-tests", body="q" * 16385)
patch("backlog-edit-wrong-type", id="add-tests", blocked="yes")
patch("backlog-claim", id="add-tests", status="doing", sessionId=S1, branch="marvin/tab/invented")
patch("backlog-claim-held", id="add-tests", status="doing", sessionId=S2)
patch("backlog-claim-again", id="add-tests", status="doing", sessionId=S1)
get("backlog-open-only", "/api/backlog", status="open", **W)
get("backlog-doing-only", "/api/backlog", status="doing", **W)
patch("backlog-dismiss", id="add-tests", status="dismissed", note="not needed")
patch("backlog-claim-closed", id="add-tests", status="doing", sessionId=S2)
get("backlog-page-resolved", "/api/backlog", status="resolved", **W)
get("backlog-page-one", "/api/backlog", status="resolved", limit="1", offset="1", **W)
get("backlog-page-junk", "/api/backlog", status="dismissed", limit="-3", offset="x", **W)
patch("backlog-reopen", id="add-tests", status="open")
get("backlog-groom-options", "/api/backlog/groom", staleDays="1", maxFindings="2", **W)
get("backlog-groom-junk", "/api/backlog/groom", staleDays="0", maxFindings="x", **W)
get("backlog-groom-unregistered", "/api/backlog/groom", workDir=ROOT + "/bin")
get("backlog-end", "/api/backlog", **W)
post("backlog-promote-no-id", "/api/backlog/promote-issue", {"workDir": DEMO})
post("backlog-promote-unknown", "/api/backlog/promote-issue", {"workDir": DEMO, "id": "no-such"})
post("csrf-ipv6-origin", "/api/backlog", {"workDir": DEMO, "title": "x"}, headers={**JSON, "Origin": "http://[::1]:3030"})
post("csrf-referer", "/api/backlog", {"workDir": DEMO, "title": "x"}, headers={**JSON, "Referer": "http://evil.example/page"})
add("session-plans-put-bad-json", "PUT", f"/api/sessions/plans?projectId={ID}&sessionId={S2}", raw="{no")
add("session-plans-put-merge", "PUT", f"/api/sessions/plans?projectId={ID}&sessionId={S1}", body={"plans": [{"id": "mine", "steps": []}], "activePlanId": "mine"})
get("session-plans-merged", "/api/sessions/plans", sessionId=S1, **P)
get("session-plans-no-id", "/api/sessions/plans", sessionId=" ", **P)

# ---- the successes of the file and git routes --------------------------------
post("files-reveal", "/api/files/reveal", {"cwd": DEMO, "path": "src/main.txt"})


def asked(name, path, op, body):
    post(name + "-token", G + "confirm", {"cwd": DEMO, "op": op})
    confirmed(name, G + path, {"cwd": DEMO, **body})


untracked = {"paths": ["."], "mode": "untracked"}
asked("ok-discard-untracked", "discard", {"kind": "discard", **untracked}, untracked)
get("ok-status-clean", "/api/git/status", **C)
post("ok-pull-ff", G + "pull", {"cwd": DEMO, "strategy": "ff-only"})
asked("ok-pull-rebase", "pull", {"kind": "pull", "strategy": "rebase"}, {"strategy": "rebase"})
post("ok-switch", G + "branch/switch", {"cwd": DEMO, "name": "feature/side"})
post("ok-switch-back", G + "branch/switch", {"cwd": DEMO, "name": "main"})
post("ok-switch-detach", G + "branch/switch", {"cwd": DEMO, "name": "main", "detach": True})
get("ok-branch-detached", "/api/git/branch", **C)
post("ok-switch-again", G + "branch/switch", {"cwd": DEMO, "name": "main"})
post("ok-stash-pop", G + "stash", {"cwd": DEMO, "action": "pop"})
post("ok-stash-push", G + "stash", {"cwd": DEMO, "action": "push", "includeUntracked": True})
get("ok-stash-list", "/api/git/stash", **C)
drop = {"kind": "stash", "action": "drop"}
post("ok-stash-drop-count", G + "confirm", {"cwd": DEMO, "op": {**drop, "entryCount": 2}})
confirmed("ok-stash-drop", G + "stash", {"cwd": DEMO, "action": "drop", "index": 0})
post("ok-branch-create", G + "branch/create", {"cwd": DEMO, "name": "topic/two", "from": "main"})
asked("ok-branch-delete", "branch/delete",
      {"kind": "branch-delete", "name": "topic/two", "merged": True, "isCurrent": False},
      {"name": "topic/two", "force": True})
post("ok-new-file", F + "create", {"cwd": DEMO, "path": "src/fresh.txt", "kind": "file", "content": "fresh\n"})
post("ok-stage", G + "stage", {"cwd": DEMO, "paths": ["src/fresh.txt"]})
get("ok-diff-staged", "/api/git/diff", path="src/fresh.txt", mode="staged", **C)
get("ok-diff-head", "/api/git/diff", path="src/fresh.txt", mode="head", **C)
post("ok-commit", G + "commit", {"cwd": DEMO, "message": "add a fresh file"})
amend = {"message": "add a fresh file, reworded", "amend": True}
asked("ok-commit-amend", "commit",
      {"kind": "commit", **amend, "hasPushedHead": False}, amend)
post("ok-push", G + "push", {"cwd": DEMO})
post("ok-push-new-branch", G + "branch/create", {"cwd": DEMO, "name": "topic/pushed"})
post("ok-push-upstream", G + "push", {"cwd": DEMO, "branch": "topic/pushed", "setUpstream": True})
asked("ok-push-lease", "push",
      {"kind": "push", "force": "with-lease", "branch": "topic/pushed", "upstreamAhead": 0, "setUpstream": False},
      {"branch": "topic/pushed", "forceWithLease": True})
post("ok-fetch", G + "fetch", {"cwd": DEMO, "remote": "origin"})
get("ok-repos", "/api/git/repos", **C)
get("ok-graph", "/api/git/graph", all="0", **C)
get("ok-log", "/api/git/log", limit="3", **C)
get("ok-files-status", "/api/files/status", **C)

# ---- sessions, cost and notices: what is recent, and reads after writes -----
get("session-watch-named", "/api/sessions/watch", ids=f"{S1},{S3}", **P)
get("cost-project", "/api/cost", **P)
get("cost-recent-session", "/api/cost", marvinSessionId=S3, **P)
get("session-recent", f"/api/sessions/{S3}", **P)
get("session-recent-tail", f"/api/sessions/{S3}", tail="1", **P)
get("session-tail-bad", f"/api/sessions/{S3}", tail="many", **P)
get("session-meta-recent", "/api/sessions/meta", sessionId=S3, **P)
# What the original wrote, read back.
add("session-posture-narrow", "PUT", "/api/sessions/posture", body={"projectId": ID, "marvinSessionId": S3, "posture": {"mode": "plan", "permissionStrategy": "gated", "thinkingMode": "max"}})
get("session-meta-after-posture", "/api/sessions/meta", sessionId=S3, **P)
post("session-attention-clear", "/api/sessions/attention", {"projectId": ID, "marvinSessionId": S3, "turnId": "turn-3"})
get("session-meta-after-attention", "/api/sessions/meta", sessionId=S3, **P)
post("session-close", "/api/sessions/close", {"projectId": ID, "marvinSessionId": S3, "worktree": "keep"})
get("session-meta-after-close", "/api/sessions/meta", sessionId=S3, **P)
get("sessions-after-close", "/api/sessions", **P)
get("session-watch-after-close", "/api/sessions/watch", **P)
# ---- settings: the answers that change something --------------------------
add("models-roles-set", "PUT", "/api/models/roles", body={"role": "scout", "model": "claude-haiku-5-5"})
add("models-roles-patch", "PATCH", "/api/models/roles", body={"role": "graphExtractor", "model": "claude-opus-5"})
add("models-roles-patch-effort", "PATCH", "/api/models/roles", body={"role": "supervisor", "effort": "low"})
get("models-roles-set-after", "/api/models/roles")
SKILLS_REPO = "file://" + ROOT + "/skill-repo"
post("skills-add-list", "/api/skills/add", {"url": SKILLS_REPO})
post("skills-add", "/api/skills/add", {"url": SKILLS_REPO, "only": ["made-one"]})
post("skills-add-project", "/api/skills/add", {"url": SKILLS_REPO, "only": ["made-two"], "scope": "project-local", "workDir": DEMO})
get("skills-after-add", "/api/skills", **W)
post("skills-update-check", "/api/skills/update", {"name": "made-one", "checkOnly": True})
post("skills-update-one", "/api/skills/update", {"name": "made-one"})
post("skills-update-all", "/api/skills/update", {"all": True, "scope": "project-local", "workDir": DEMO})
PLUGIN_REPO = "file://" + ROOT + "/plugin-repo"
post("plugins-install", "/api/plugins/install", {"url": PLUGIN_REPO})
get("plugins-after-install", "/api/plugins", **W)
post("plugins-set-installed", "/api/plugins", {"workDir": DEMO, "enabled": ["invented-plugin"]})
get("commands-after-install", "/api/commands", **W, **P)
post("plugins-update-check-installed", "/api/plugins/update", {"checkOnly": True, "all": True})
post("plugins-update-all", "/api/plugins/update", {"all": True})
post("honeycomb-test-foreign-host", "/api/honeycomb/test", {"cwd": DEMO, "apiKey": "invented-key-0000", "apiUrl": "http://127.0.0.1:9"})
post("honeycomb-test-unconfigured", "/api/honeycomb/test", {"cwd": DEMO})

for case in cases:
    sys.stdout.write(json.dumps(case, ensure_ascii=False) + "\n")

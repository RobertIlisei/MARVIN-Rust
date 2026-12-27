#!/usr/bin/env python3
"""Differential run of the port against the TypeScript original.

    cargo build --release -p marvin-sessions --example difftest
    python3 drive.py <work folder> transcripts|meta|posture|cost [count] [seed]

Each sequence runs on the original, then, from an empty folder at the same path,
on the port; every answer and every file is compared. Only the clock, random ids
and the times in temporary names are masked. `MARVIN_SIDECAR` points at the
sidecar whose node_modules hold typescript (default: this repository's).
"""

import datetime
import json
import os
import queue
import random
import re
import shutil
import subprocess
import sys
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
SIDE = os.environ.get("MARVIN_SIDECAR", os.path.join(REPO, "sidecar"))
PORT_BIN = os.environ.get("DIFFTEST_BIN", os.path.join(REPO, "rust", "target", "release", "examples", "difftest"))
LIMIT_S = float(os.environ.get("DIFFTEST_LIMIT_S", "15"))


class Side:
    def __init__(self, kind, work):
        env = {"HOME": os.path.join(work, "home"), "PATH": os.environ["PATH"], "TZ": "UTC", "SIDE": SIDE, "LANG": "en_US.UTF-8"}
        if kind == "original":
            self.argv = ["node", "--max-old-space-size=2048", "--import", os.path.join(HERE, "loader.mjs"), os.path.join(HERE, "original.mjs")]
        else:
            self.argv = [PORT_BIN]
        self.env = env
        self.kind = kind
        self.start()

    def start(self):
        self.child = subprocess.Popen(self.argv, env=self.env, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.lines = queue.Queue()

        def read(out, lines):
            for line in iter(out.readline, b""):
                lines.put(line)
            lines.put(b"")

        threading.Thread(target=read, args=(self.child.stdout, self.lines), daemon=True).start()

    def restart(self):
        """Only ever this object's own child."""
        self.child.kill()
        self.child.wait()
        self.start()

    def ask(self, request):
        self.child.stdin.write((json.dumps(request) + "\n").encode("utf-8", "surrogatepass"))
        self.child.stdin.flush()
        deadline = time.monotonic() + LIMIT_S
        while True:
            try:
                line = self.lines.get(timeout=max(0, deadline - time.monotonic()))
            except queue.Empty:
                self.restart()
                return {"unfinished": f"no answer in {LIMIT_S:g} s"}
            if not line:
                self.restart()
                return {"unfinished": "the process ended"}
            if self.kind == "original":
                return json.loads(line.decode("utf-8", "surrogatepass"))
            if b"\x01" in line:
                return json.loads(line[line.index(b"\x01") + 1:].decode("utf-8", "surrogatepass"))

    def close(self):
        self.child.stdin.close()
        self.child.wait()


# ---- the clock --------------------------------------------------------------
START = datetime.datetime.now(datetime.timezone.utc).replace(microsecond=0)
T0 = int(START.timestamp() * 1000)


def iso(ms):
    d = datetime.datetime.fromtimestamp(ms / 1000, datetime.timezone.utc)
    return d.strftime("%Y-%m-%dT%H:%M:%S.") + f"{ms % 1000:03d}Z"


# Every generated time is before the run; what is stamped later is the clock's.
def past(r):
    return iso(T0 - r.choice([1000, 60_000, 3_600_000, 86_400_000, 6 * 86_400_000, 8 * 86_400_000, 30 * 86_400_000]) - r.randint(0, 999))


STAMP = re.compile(rb"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z")
UUID = re.compile(rb"[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[0-9a-f]{4}-[0-9a-f]{12}")
MTIME = re.compile(rb'"mtimeMs":(\d+(?:\.\d+)?)')
CORRUPT = re.compile(rb"\.corrupt-\d+")


def mask(data):
    since = iso(T0).encode()
    # A file time the run itself set.
    data = MTIME.sub(lambda m: b'"mtimeMs":<now>' if float(m.group(1)) >= T0 else m.group(0), data)
    data = STAMP.sub(lambda m: b"<now>" if m.group(0) >= since else m.group(0), data)
    data = UUID.sub(b"<uuid>", data)
    return CORRUPT.sub(b".corrupt-<ms>", data)


def files(folder):
    out = {}
    for base, _, names in os.walk(folder):
        for name in names:
            path = os.path.join(base, name)
            with open(path, "rb") as f:
                out[mask(os.path.relpath(path, folder).encode()).decode()] = (mask(f.read()), os.stat(path).st_mode & 0o777)
    return out


# ---- text -------------------------------------------------------------------
WORDS = ["retry", "upload", "the", "a", "fix", "add", "test", "été", "straße", "ștergere", "日本語", "🚀", "src/app.ts", "`code`", "a\\b", "\"quoted\"", "it's", "İ", "e\u0301", "\u00a0", "\u2028", "\ufeff", "\t", "?", "done.", "Shall I", "should we", "I'll wait for your go-ahead", "<!-- marvin:scope-met -->", "**Scope met:**", "not met", "</system-reminder>", "\u0000"]
TOKEN = ["glpat-" + "aB3dE5fG7hJ9kL1mNaB3d", "sk-" + "ant-api03-" + "x" * 40, "ghp_" + "a1" * 20, "AKIA" + "ABCDEFGHIJKLMNOP", "postgres://app:s3cr3tpw@db/x", "-----BEGIN " + "PRIVATE KEY-----\nabc\n-----END " + "PRIVATE KEY-----", "Bearer " + "abc123" * 6, "eyJ" + "hbGciOi.eyJzdWIiOi.SflKxwRJSM", "password=hunter2hunter2", "xoxb-" + "1234567890-abcdefghij"]


def words(r, low=1, high=8):
    return " ".join(r.choice(WORDS) for _ in range(r.randint(low, high)))


def message(r):
    k = r.random()
    if k < 0.05:
        return ""
    if k < 0.09:
        return "x" * r.choice([119, 120, 121, 199, 200, 201, 5000])
    if k < 0.13:
        return r.choice(["", "a"]) + "😀" * r.choice([59, 60, 61, 100])
    if k < 0.2:
        return words(r) + " " + r.choice(TOKEN) + " " + words(r)
    if k < 0.3:
        return words(r) + "\n\n" + words(r) + r.choice(["?", "", " ?  ", "\n\n"])
    return words(r, 1, 12)


def junk(r):
    return r.choice([None, 0, 1, True, "", "x", [], {}, 1.5, -3, 10**12])


# ---- transcripts ------------------------------------------------------------
TOOLS = ["Read", "Grep", "Glob", "Bash", "Write", "Edit", "Task", "TodoWrite", "mcp__marvin-graph__graph_summary", "mcp__marvin-graph__graph_search", "mcp__marvin-control__run_background_job", "mcp__marvin-memory__recall", "mcp__other__thing"]
COMMANDS = ["ls -la", "rm -rf build", "git push", "git status", "cat a.txt", "echo hi > f", "npm test", "curl http://example.com", "sed -i s/a/b/ f", ""]


def tool_input(r, name):
    if name in ("Bash", "mcp__marvin-control__run_background_job"):
        return {"command": r.choice(COMMANDS) + r.choice(["", " " + words(r, 1, 3), " " + r.choice(TOKEN), " " + "y" * 300, "\n  <system-reminder>"])}
    if name in ("Write", "Edit", "Read"):
        return {"file_path": r.choice(["/work/a.ts", "a.ts", "/etc/hosts", ".env", words(r)])}
    return r.choice([{}, {"url": "http://x"}, {"pattern": words(r)}, {"a": [1, {"b": None}]}])


def record(r, ctx):
    k = r.random()
    at = past(r)
    turn = lambda: r.choice(ctx["turns"])
    sdk = lambda: r.choice(["sdk-a", "sdk-b", "sdk-c", "", None])
    if k < 0.16:
        return {"type": "turn.user", "at": at, "message": message(r)}
    if k < 0.27:
        return {"type": "turn.started", "at": at, "marvinSessionId": "s", "projectId": "p", "model": r.choice(["claude-sonnet-5", "m"]), "advisorModel": r.choice(["a", None]), **({"personality": "marvin"} if r.random() < 0.5 else {}), **({"permissionStrategy": "gated"} if r.random() < 0.5 else {}), **({"thinkingMode": "max"} if r.random() < 0.5 else {}), **({"playwrightEnabled": True} if r.random() < 0.3 else {}), **({"mode": "plan"} if r.random() < 0.3 else {}), "turnId": turn()}
    if k < 0.36:
        return {"type": "turn.completed", "at": at, "durationMs": 1, "costUsd": 0.1, "tokenUsage": None, "sessionId": sdk()}
    if k < 0.41:
        return {"type": "turn.error", "at": at, "error": r.choice(["boom", "Stopped.", "Cancelled by the MARVIN supervisor, not by the user.", "interrupted"]), **({"interrupted": True} if r.random() < 0.4 else {})}
    if k < 0.44:
        return {"type": "turn.rewound", "at": at, **some(r, [("turnId", 0.8, turn), ("targetTurnId", 0.8, turn), ("rewindId", 0.5, lambda: r.choice(["r1", "r2"])), ("scope", 0.7, lambda: r.choice(["code", "conversation", "both", "x"]))])}
    if k < 0.66:
        name = r.choice(TOOLS)
        blocks = [{"type": "tool_use", "id": r.choice(ctx["ids"]), "name": name, "input": tool_input(r, name)}]
        if r.random() < 0.3:
            blocks.insert(0, {"type": "text", "text": words(r)})
        if r.random() < 0.2:
            n = r.choice(TOOLS)
            blocks.append({"type": "tool_use", "id": r.choice(ctx["ids"]), "name": n, "input": tool_input(r, n)})
        return {"type": "cli.event", "at": at, "event": {"type": "assistant", **({"session_id": sdk()} if r.random() < 0.7 else {}), "message": {"content": blocks}}}
    if k < 0.78:
        return {"type": "cli.event", "at": at, "event": {"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": r.choice(ctx["ids"]), "content": message(r)}]}}}
    if k < 0.84:
        return {"type": "cli.event", "at": at, "event": {"type": "system", "subtype": "init", "session_id": r.choice(["sdk-a", "sdk-z", "", 4, None])}}
    if k < 0.88:
        return {"type": "confirm.request", "at": at, "payload": {"turnId": turn(), "toolUseId": r.choice(ctx["ids"])}}
    return {"type": r.choice(["cli.event", "note", "turn.user", "confirm.decision"]), "at": at, "turnId": turn(), "message": junk(r), "quoted": '{"type":"turn.user","name":"Read"}'}


def some(r, fields):
    return {key: make() for key, p, make in fields if r.random() < p}


def line(r, ctx):
    k = r.random()
    if k < 0.015:
        return r.choice([b"", b"   ", b"not json", b"{", b"null", b"5", b'"x"', b"[]", b"[1,2]", b"{}", b"\x00\x00", b"\xff\xfe{", b'{"type":"turn.user","message":"\\ud800 half"}', b'{"type":"turn.user","message":"\\ude4f"}', b'{"a":1,"a":2,"type":"turn.user","message":"dup"}', b'{"type":"turn.user","message":"big","n":123456789012345678901234567890}', b'{"type":"turn.user","message":"e","n":1e400}'])
    if k < 0.02:
        return (b'{"type":"cli.event","x":' + b"[" * 200 + b"]" * 200 + b"}")
    # JSON as `JSON.stringify` writes it: no spaces, text as UTF-8.
    text = json.dumps(record(r, ctx), ensure_ascii=False, separators=(",", ":")).encode("utf-8", "replace")
    k = r.random()
    if k < 0.02:
        return text[: r.randint(0, len(text))]
    if k < 0.03:
        return b"\xef\xbb\xbf" + text
    if k < 0.04:
        return text + b"  "
    if k < 0.05:
        i = r.randrange(len(text))
        return text[:i] + bytes([r.randrange(256)]) + text[i + 1:]
    return text


def transcript(r, ctx):
    k = r.random()
    if k < 0.02:
        return b""
    count = r.choice([1, 2, 5, 10, 20, 40, 80])
    out = [line(r, ctx) for _ in range(count)]
    if r.random() < 0.01:
        # Lines of megabytes, and files past one chunk.
        big = json.dumps({"type": "turn.user", "at": past(r), "message": "é" * r.choice([200_000, 1_500_000])}, ensure_ascii=False, separators=(",", ":")).encode()
        out.insert(r.randrange(len(out) + 1), big)
    if r.random() < 0.01:
        out = out * (6_000_000 // max(1, sum(map(len, out))) + 1)
    if r.random() < 0.02:
        # A multi-byte character or a marker across the head window.
        out.insert(0, json.dumps({"type": "cli.event", "pad": "é" * ((262144 - r.randint(0, 80)) // 2)}, ensure_ascii=False, separators=(",", ":")).encode())
    end = r.choice([b"\n", b"\r\n"]) if r.random() < 0.1 else b"\n"
    text = end.join(out) + (end if r.random() < 0.85 else b"")
    return text


def transcripts_sequence(r, root, data, ask):
    ctx = {"turns": ["t1-aaaaaaaa", "t2", "t3"], "ids": ["u1", "u2", "u3", "u4", "u5", "u6", "u7"]}
    project = f"proj{r.randrange(3)}"
    ids = [f"s{i}" for i in range(r.randint(1, 3))]
    folder = os.path.join(data, "sessions", project)
    os.makedirs(folder, exist_ok=True)
    work = os.path.join(root, "work")
    os.makedirs(work, exist_ok=True)
    with open(os.path.join(data, "projects.json"), "w") as f:
        json.dump({"projects": [{"id": project, "name": project, "workDir": work, "createdAt": past(r)}]}, f)

    def put(sid, content, mode="wb"):
        path = os.path.join(folder, sid + ".jsonl")
        with open(path, mode) as f:
            f.write(content)
        # One time for both sides.
        t = (T0 - 1000 * (ids.index(sid) + 1) - r.choice([0, 0, 0, 8 * 86_400_000])) / 1000
        os.utime(path, (t, t))

    for sid in ids:
        put(sid, transcript(r, ctx))
        if r.random() < 0.4:
            write_meta(r, folder, project, sid, work)
    if r.random() < 0.05:
        with open(os.path.join(folder, ".summaries.json"), "wb") as f:
            f.write(r.choice([b"{", b"[]", b"null", b'{"s0":{"mtimeMs":1,"bytes":1}}', b'{"s0":5,"other":{}}']))
    partial = None
    for _ in range(r.randint(4, 14)):
        sid = r.choice(ids)
        k = r.random()
        q = {"p": project, "s": sid}
        if k < 0.14:
            ask(dict(q, op="list"))
        elif k < 0.17:
            ask(dict(q, op="listSessions"))
        elif k < 0.29:
            ask(dict(q, op="load"))
        elif k < 0.40:
            ask(dict(q, op="tail", n=r.choice([1, 2, 3, 10, 200, 100000])))
        elif k < 0.45:
            ask(dict(q, op="preview"))
        elif k < 0.51:
            ask(dict(q, op="last"))
        elif k < 0.60:
            ask(dict(q, op="interrupted", marked=r.random() < 0.5, maxAge=r.choice([7 * 86_400_000, 3_600_000, 365 * 86_400_000]), now=T0 + 1000))
        elif k < 0.68:
            ask(dict(q, op="outcome", before=r.choice([None, "", "t1-aaaaaaaa", "t2", "none"])))
        elif k < 0.72:
            ask(dict(q, op="resume", now=T0, prompt=r.choice([None, None, "go on"])))
        elif k < 0.75:
            ask(dict(q, op="mark", stopped=r.choice([[], [sid]])))
        elif k < 0.80:
            ask(dict(q, op="append", turn=record(r, ctx)))
        else:
            # A turn that is running: the last line arrives in two writes.
            if partial and partial[0] == sid:
                put(sid, partial[1] + b"\n", "ab")
                partial = None
            else:
                text = line(r, ctx)
                cut = r.randint(0, len(text))
                put(sid, text[:cut], "ab")
                partial = (sid, text[cut:])
    for sid in ids:
        ask({"op": "load", "p": project, "s": sid})
    ask({"op": "list", "p": project})
    ask({"op": "redact", "text": " ".join(message(r) for _ in range(3))})
    ask({"op": "ending", "text": message(r) + r.choice(["", "\n\n" + message(r)])})
    ask({"op": "failure", "error": r.choice(["boom", "claude exited with code 143", "exited with code 1430", "subprocess received SIGTERM", "MARVIN ended this turn while work was still running. A tool call refused at its end was not refused by the user."]), "cancelled": r.random() < 0.3})
    ask({"op": "attention", "input": {"turnId": "t", "finalText": message(r) + r.choice(["", "\n\nShall I go ahead?", "\n\nI'll wait for your go-ahead.", " \n \n" + "really " * 60 + "?"]), "askedUserQuestion": r.random() < 0.1, "scopeMet": r.random() < 0.1, "waitingOnOwn": r.random() < 0.1, "proseQuestionOff": r.random() < 0.1, "chainCap": r.choice([None, None, None, {"what": "job", "label": message(r)}, {"what": "wakeup", "label": "x"}])}})


# ---- metas ------------------------------------------------------------------
def posture(r):
    out = {"model": r.choice(MODEL_IDS), "advisorModel": r.choice([None, *MODEL_IDS]), "personality": "ultron", "permissionStrategy": r.choice(["gated", "auto", "full"]), "thinkingMode": r.choice(["low", "medium", "high", "xhigh", "max", "turbo"])}
    if r.random() < 0.6:
        out["mode"] = r.choice(["ask", "plan", "agent"])
    return out


def tree(r, work):
    if r.random() < 0.3:
        return {"mode": "worktree", "slug": "x", "path": r.choice([work, work + "/none"]), "branch": "marvin/tab/x", "base": "abc"}
    return r.choice([{"mode": "shared"}, {"mode": "shared", "lane": ["src"]}])


def meta_value(r, project, sid, work):
    m = {"version": 1, "marvinSessionId": sid, "projectId": project, "workDir": work, "createdAt": past(r), "updatedAt": past(r), "tree": tree(r, work), "posture": posture(r)}
    m.update(some(r, [("title", 0.3, lambda: message(r)), ("closedAt", 0.3, lambda: past(r)), ("lastTurn", 0.3, lambda: last_turn(r)), ("unknownField", 0.2, lambda: {"z": [junk(r)], "1": 2, "é": "ș"}), ("postureRevision", 0.2, lambda: r.choice([0, 1, 2, 5])), ("postureAck", 0.2, lambda: r.choice([0, 1, 5])), ("postureOverride", 0.2, lambda: {"mode": "ask"}), ("supervisorTouched", 0.1, lambda: {"turnId": "t1", "by": "message"}), ("waitStretch", 0.3, lambda: r.choice([{"since": past(r)}, {"since": past(r), "cause": "restart"}, {"since": "junk"}, {"since": 4}, {"since": past(r), "cause": "other"}, "x"]))]))
    return m


def last_turn(r):
    return {"turnId": r.choice(["t1", "t2"]), "startedAt": past(r), **some(r, [("endedAt", 0.5, lambda: past(r)), ("outcome", 0.7, lambda: r.choice(["completed", "error", "interrupted"]))])}


def write_meta(r, folder, project, sid, work):
    path = os.path.join(folder, sid + ".meta.json")
    k = r.random()
    m = meta_value(r, project, sid, work)
    text = (json.dumps(m, indent=2, ensure_ascii=False) + "\n").encode("utf-8", "replace")
    if k < 0.05:
        text = text[: r.randrange(len(text))]
    elif k < 0.08:
        m[r.choice(list(m))] = junk(r)
        text = json.dumps(m).encode()
    elif k < 0.09:
        text = r.choice([b"", b"null", b"[]", b"{}", b'"x"'])
    with open(path, "wb") as f:
        f.write(text)


def a_patch(r, work):
    fields = [("title", lambda: message(r)), ("closedAt", lambda: r.choice([past(r), {"__remove": True}])), ("lastTurn", lambda: last_turn(r)), ("tree", lambda: tree(r, work)), ("scopeMetAt", lambda: r.choice([past(r), {"__remove": True}])), ("attention", lambda: {"__remove": True}), ("failedTurnsInARow", lambda: r.choice([1, 2, {"__remove": True}])), ("postureAck", lambda: r.choice([0, 3])), ("extra", lambda: junk(r))]
    picked = r.sample(fields, r.randint(0, 3))
    if r.random() < 0.01:
        return [["huge", "x" * 70_000]]
    return [[k, make()] for k, make in picked]


def meta_sequence(r, root, data, ask):
    project = r.choice(["proj", "p2"])
    ids = ["a", "b", "c"]
    work = os.path.join(root, "work")
    os.makedirs(work, exist_ok=True)
    folder = os.path.join(data, "sessions", project)
    os.makedirs(folder, exist_ok=True)
    for sid in ids:
        if r.random() < 0.6:
            write_meta(r, folder, project, sid, work)
    if r.random() < 0.2:
        plan_state(r, folder, "a")
    seed = lambda: {"workDir": work, "tree": tree(r, work), "posture": posture(r)}
    for _ in range(r.randint(5, 16)):
        sid = r.choice(ids + ["..", "a/b", "é"]) if r.random() < 0.1 else r.choice(ids)
        q = {"p": project, "s": sid}
        k = r.random()
        if k < 0.14:
            ask(dict(q, op="upsert", seed=seed(), patch=a_patch(r, work)))
        elif k < 0.26:
            ask(dict(q, op="update", patch=a_patch(r, work)))
        elif k < 0.30:
            ask(dict(q, op="write", meta=meta_value(r, project, sid, work)))
        elif k < 0.38:
            ask(dict(q, op="read"))
        elif k < 0.43:
            ask(dict(q, op="metas"))
        elif k < 0.52:
            ask(dict(q, op="cached", skip=r.choice([None, 7 * 86_400_000, 3_600_000]), include=r.choice([[], ["a"], ["b", "zz"]]), now=T0 + 1000))
        elif k < 0.55:
            ask(dict(q, op="cwd"))
        elif k < 0.60:
            ask(dict(q, op="lane", lane=r.choice([junk(r), [r.choice(["src/", "./a", "/etc", "..", "a/../..", "a\\b", ".", "", "  ", "a//b/", "../x", "é", "a/b/../c", "..a", 4]) for _ in range(r.randint(0, 5))], [f"p{i}" for i in range(40)]])))
        elif k < 0.64:
            ask(dict(q, op="failedRow", prev=r.choice([None, 0, 1, 7]), outcome=r.choice(["completed", "error", "interrupted"])))
        elif k < 0.76:
            event = {"phase": "start", "kind": r.choice(["human", "machine"]), "pending": r.random() < 0.5, **({"author": r.choice(["user", "supervisor"])} if r.random() < 0.5 else {})} if r.random() < 0.5 else {"phase": "end", "filesEdited": r.random() < 0.5, "waitStart": r.choice([None, past(r)])}
            if r.random() < 0.5:
                ask(dict(q, op="settle", event=event))
            else:
                ask(dict(q, op="stretch", event=event, prev=r.choice([None, {"since": past(r)}, {"since": past(r), "cause": "restart"}])))
        elif k < 0.79:
            ask(dict(q, op="rearm", since=past(r)))
        elif k < 0.87:
            job = r.choice([None, {"reason": r.choice(["", "gate"]), "command": message(r), "startedAt": past(r)}])
            wakeup = r.choice([None, {"reason": words(r), "createdAt": past(r), **({"cause": "restart"} if r.random() < 0.3 else {})}])
            ask(dict(q, op="waiting", input={"job": job, "wakeup": wakeup, "count": r.choice([0, 1, 4]), "stretch": r.choice([None, {"since": past(r)}, {"since": past(r), "cause": "restart"}])}))
        elif k < 0.93:
            ask(dict(q, op="state", input={"live": r.random() < 0.3, "pending": r.choice([0, 1]), "attention": r.random() < 0.2, "scopeMet": r.random() < 0.3, "now": T0, **some(r, [("lastOutcome", 0.7, lambda: r.choice(["completed", "error", "interrupted"])), ("lastStartedAt", 0.6, lambda: past(r)), ("waitingOn", 0.3, lambda: r.choice(["job", "wakeup"]))])}))
        elif k < 0.96:
            ask(dict(q, op="plan"))
        else:
            content = [r.choice([{"type": "tool_use", "name": r.choice(["Bash", "", None])}, {"type": "text", "text": "x"}, {"type": "thinking"}, {"type": "tool_result"}]) for _ in range(r.randint(0, 3))]
            ask(dict(q, op="activity", event=r.choice([None, {"type": "assistant", "message": {"content": content}}, {"type": "user", "message": {"content": content}}, {"type": "system"}, {"type": "result"}])))


def plan_state(r, folder, sid):
    steps = lambda: [{"status": r.choice(["completed", "superseded", "pending", "in_progress"])} for _ in range(r.randint(0, 4))]
    plans = [{"id": i, "steps": steps(), **({"seeded": True} if r.random() < 0.3 else {})} for i in ["x", "y"][: r.randint(0, 2)]]
    state = {"plans": plans, **some(r, [("activePlanId", 0.7, lambda: r.choice(["x", "y", "z", ""])), ("lastTodoAt", 0.5, lambda: r.choice([past(r), 4]))])}
    with open(os.path.join(folder, sid + ".plans.json"), "w") as f:
        f.write(r.choice([json.dumps(state), json.dumps(state), "{", "null", "[]"]))


# ---- posture ----------------------------------------------------------------
MODEL_IDS = ["claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-4-5", "or/cheap", "or/dear", "unknown/model", "tiered/priced", "no-tier"]
MODELS = {"claude-opus-5-5": {"tier": "opus"}, "claude-sonnet-5-5": {"tier": "sonnet"}, "claude-haiku-4-5": {"tier": "haiku"}, "or/cheap": {"tier": "other", "pricing": {"prompt": "0.000001"}}, "or/dear": {"tier": "other", "pricing": {"prompt": 0.00002}}, "tiered/priced": {"tier": "haiku", "pricing": {"prompt": "x"}}, "no-tier": {"pricing": {"prompt": ""}}}


def patch_value(r):
    fields = [("model", lambda: r.choice(MODEL_IDS + ["  claude-opus-5-5 ", "bad id", "", "x" * 201])), ("thinkingMode", lambda: r.choice(["low", "medium", "high", "xhigh", "max"])), ("permissionStrategy", lambda: r.choice(["gated", "auto", "full"])), ("mode", lambda: r.choice(["ask", "plan", "agent"]))]
    out = {k: make() for k, make in r.sample(fields, r.randint(1, 3))}
    k = r.random()
    if k < 0.04:
        out[r.choice(["personality", "1", "0", "zz", "model "])] = 1
    elif k < 0.08:
        out[r.choice(list(out))] = junk(r)
    elif k < 0.09:
        return junk(r)
    return out


def posture_sequence(r, root, data, ask):
    project, ids = "proj", ["a", "b"]
    work = os.path.join(root, "work")
    os.makedirs(work, exist_ok=True)
    folder = os.path.join(data, "sessions", project)
    os.makedirs(folder, exist_ok=True)
    for sid in ids:
        if r.random() < 0.85:
            m = {"version": 1, "marvinSessionId": sid, "projectId": project, "workDir": work, "createdAt": past(r), "updatedAt": past(r), "tree": {"mode": "shared"}, "posture": posture(r)}
            with open(os.path.join(folder, sid + ".meta.json"), "w") as f:
                f.write(json.dumps(m, indent=2) + "\n")
        elif r.random() < 0.3:
            write_meta(r, folder, project, sid, work)
    for n in range(r.randint(6, 18)):
        sid = r.choice(ids + ["none"]) if r.random() < 0.1 else r.choice(ids)
        q = {"p": project, "s": sid, "models": MODELS}
        k = r.random()
        if k < 0.35:
            ask(dict(q, op="apply", patch=patch_value(r), actor=r.choice(["user", "user", "supervisor"]), turn=f"turn{n}"))
        elif k < 0.45:
            ask(dict(q, op="hold", client=r.choice([None, 0, 1, 2, 9])))
        elif k < 0.55:
            ask(dict(q, op="ack", client=r.choice([None, -3, 0, 1, 99, 1.5])))
        elif k < 0.65:
            ask(dict(q, op="update", patch=[["postureAck", r.choice([0, 1, 2, 9])]]))
        elif k < 0.75:
            ask(dict(q, op="validate", input=patch_value(r)))
        elif k < 0.85:
            ask(dict(q, op="classify", **{"from": posture(r)}, patch=patch_value(r)))
        else:
            rec = {"model": r.choice(MODEL_IDS), "permissionStrategy": r.choice(["gated", "auto", "full"]), "thinkingMode": r.choice(["low", "high", "max", "odd"]), **some(r, [("mode", 0.5, lambda: r.choice(["ask", "plan", "agent"]))])}
            ask(dict(q, op="scheduled", record=rec, tab=r.choice([None, posture(r)]), override=r.choice([None, patch_value(r) if r.random() < 0.5 else {"model": r.choice(MODEL_IDS)}])))


# ---- cost -------------------------------------------------------------------
def number(r):
    return r.choice([0, 1, 2, 5, 100, 12058, 3363298, 0.1, 0.2, 0.3, 1.555, 4.73, 11.83, 28.7, 32.32, 1e-9, 0.1 + 0.2, 1234567.891234, -1, -0.5, 1e21, r.random() * 100, r.randrange(10**9)])


def amount(r):
    # What the CLI never reports is rare: one of them in a ledger hands the
    # whole summary to the original.
    return r.choice([number(r), number(r), number(r), None]) if r.random() < 0.995 else r.choice(["3", True, "x", [], {}])


def model_usage(r):
    out = {}
    for name in r.sample(["claude-opus-5-5", "claude-fable-5-1", "z-ai/glm-5", "é"], r.randint(0, 3)):
        out[name] = some(r, [(k, 0.8, lambda: amount(r)) for k in ["inputTokens", "outputTokens", "cacheReadInputTokens", "cacheCreationInputTokens", "costUSD"]] + [("costBasis", 0.5, lambda: r.choice(["list", "unknown", ""]))])
    return out


def turn_input(r):
    usage = lambda: {**some(r, [(k, 0.6, lambda: amount(r)) for k in ["input_tokens", "output_tokens", "cache_creation_input_tokens", "cache_read_input_tokens"]]), **some(r, [("cache_creation", 0.3, lambda: some(r, [("ephemeral_5m_input_tokens", 0.8, lambda: amount(r)), ("ephemeral_1h_input_tokens", 0.8, lambda: amount(r))]))])}
    sdk = lambda: some(r, [("sessionId", 0.9, lambda: r.choice(["s1", "s2", "s3"])), ("totalCostUsd", 0.85, lambda: r.choice([0, number(r), number(r), None])), ("modelUsage", 0.5, lambda: model_usage(r))])
    out = {"projectId": r.choice(["p", "q"]), **some(r, [("marvinSessionId", 0.7, lambda: r.choice(["m1", "m2", ""])), ("authMode", 0.8, lambda: r.choice(["subscription", "anthropic-api", "openrouter", "gateway", "cloud-provider", "other"])), ("model", 0.6, lambda: r.choice(["claude-opus-5-5", "x/y"])), ("advisorModel", 0.2, lambda: r.choice(["claude-fable-5-1", None])), ("tokenUsage", 0.6, usage), ("sdk", 0.7, sdk), ("costUsd", 0.2, lambda: r.choice([number(r), None])), ("estimateUsd", 0.2, lambda: r.choice([number(r), None]))])}
    return out


def window(r):
    return {"type": r.choice(WINDOWS), "status": r.choice(["allowed", "rejected"]), "at": past(r), **some(r, [("resetsAt", 0.6, lambda: r.choice([1, T0 // 1000 - 3600, T0 // 1000 + 3600, 4_000_000_000])), ("utilization", 0.5, lambda: r.random())])}


WINDOWS = ["five_hour", "seven_day", "seven_day_opus", "seven_day_sonnet", "seven_day_overage_included", "overage", "thirty_day", "14_days", "1_weeks", "5_hours", "7_days", "some_new_thing", "unknown", "", "_", "a__b", "one_minute", "Ω_day"]


def cost_entry(r):
    """A line of an older or a current ledger."""
    e = {"at": past(r), "projectId": r.choice(["p", "q"]), "costUsd": number(r), "inputTokens": number(r), "outputTokens": number(r), "cacheCreationTokens": number(r), "cacheReadTokens": number(r)}
    e.update(some(r, [("v", 0.7, lambda: 2), ("marvinSessionId", 0.6, lambda: r.choice(["m1", "m2"])), ("authMode", 0.5, lambda: r.choice(["subscription", "openrouter", "weird"])), ("model", 0.5, lambda: "x/y"), ("costKind", 0.5, lambda: r.choice(["billed", "api-equivalent", "estimate", "unknown"])), ("sdkSessionId", 0.3, lambda: r.choice(["s1", "s2"])), ("sdkCumulative", 0.3, lambda: {"costUsd": number(r), "models": {}}), ("models", 0.2, lambda: [{"model": "é", "costUsd": number(r), "inputTokens": 1, "outputTokens": 1, "cacheReadTokens": 1, "cacheCreationTokens": 1}]), ("extra", 0.1, lambda: junk(r))]))
    return e


def cost_sequence(r, root, data, ask):
    os.makedirs(data, exist_ok=True)
    path = os.path.join(data, "cost-tracker.json")
    k = r.random()
    if k < 0.3:
        entries = [cost_entry(r) for _ in range(r.randint(0, 8))]
        with open(path, "w") as f:
            json.dump({"entries": entries, **some(r, [("unknownTop", 0.3, lambda: {"2": 1, "b": [None]}), ("openRouter", 0.1, lambda: {"totalCredits": 5, "totalUsage": 1, "fetchedAt": past(r)}), ("claudeRateLimits", 0.2, lambda: {w["type"]: w for w in [window(r)]})])}, f, indent=r.choice([2, None]))
    elif k < 0.34:
        with open(path, "wb") as f:
            f.write(r.choice([b"", b"{", b'{"entries":[{"at":"2026-', b"null", b"5", b"{}", b'{"entries":5}', b'"x"', b"\xff"]))
    for _ in range(r.randint(5, 20)):
        k = r.random()
        p = r.choice(["p", "q"])
        if k < 0.42:
            ask({"op": "turnCost", "input": turn_input(r)})
        elif k < 0.55:
            info = some(r, [("status", 0.95, lambda: r.choice(["allowed", "allowed_warning", "rejected", "x"])), ("rateLimitType", 0.8, lambda: r.choice(WINDOWS)), ("utilization", 0.5, lambda: r.choice([r.random(), None, "1"])), ("resetsAt", 0.5, lambda: r.choice([1, 4_000_000_000, T0 // 1000 + 60])), ("overageStatus", 0.2, lambda: "allowed"), ("isUsingOverage", 0.2, lambda: r.random() < 0.5), ("unifiedWindows", 0.5, lambda: {w: r.choice([some(r, [("utilization", 0.7, lambda: r.random()), ("resetsAt", 0.7, lambda: 4_000_000_000)]), None, 4]) for w in r.sample(WINDOWS, r.randint(0, 3))})])
            ask({"op": "rate", "info": info})
        elif k < 0.60:
            ask({"op": "account", "p": p, "info": r.choice([None, {}, {"subscriptionType": r.choice(["max", "ultra"]), "email": "someone@example.com", "apiProvider": r.choice(["firstParty", "gateway"])}, {"apiKeySource": "x" * r.choice([200, 201])}])})
        elif k < 0.63:
            ask({"op": "balance", "credits": number(r), "usage": number(r)})
        elif k < 0.66:
            ask({"op": "keyUsage", "usage": {"usage": number(r), **some(r, [("usageDaily", 0.5, lambda: number(r)), ("limitRemaining", 0.5, lambda: r.choice([None, number(r)]))])}})
        elif k < 0.80:
            ask({"op": "summary", "filter": some(r, [("projectId", 0.6, lambda: p), ("marvinSessionId", 0.3, lambda: r.choice(["m1", "m2"]))]), "now": T0 + r.choice([3_600_000, 2 * 86_400_000, 7 * 86_400_000 - 1000, 8 * 86_400_000])})
        elif k < 0.85:
            ask({"op": "totals", "p": p})
        elif k < 0.88:
            ask({"op": "label", "type": r.choice(WINDOWS + [words(r, 1, 2).replace(" ", "_")])})
        elif k < 0.92:
            ask({"op": "visible", "windows": [window(r) for _ in range(r.randint(0, 5))], "latest": r.choice([None, {"types": r.sample(WINDOWS, 3)}]), "now": T0})
        elif k < 0.97:
            ask({"op": "authMode", "auth": r.choice([None, {"mode": r.choice(["api-key", "oauth", "host-credentials", "none"]), **some(r, [("provider", 0.6, lambda: r.choice(["openrouter", "anthropic"]))])}]), "signals": some(r, [("apiProvider", 0.3, lambda: r.choice(["firstParty", "gateway", "vertex", ""])), ("apiKeySource", 0.5, lambda: r.choice(["none", "oauth", "ANTHROPIC_API_KEY", "user", "new", ""])), ("subscriptionType", 0.3, lambda: r.choice(["max", ""])), ("tokenSource", 0.3, lambda: "claude.ai")])})
        else:
            ask({"op": "delta", "current": number(r), "baseline": r.choice([None, number(r)])})


# ---- the run ----------------------------------------------------------------
SEQUENCES = {"transcripts": transcripts_sequence, "meta": meta_sequence, "posture": posture_sequence, "cost": cost_sequence}


# Why the port may hand a request to the original.
def unreadable_text(data):
    """A line or a file holding JSON that `serde` cannot hold as JavaScript does."""
    for line in data.split(b"\n"):
        if re.search(rb"\\u[dD][89a-fA-F][0-9a-fA-F]{2}", line) or line.count(b"[") > 100 or b"1e400" in line or re.search(rb"\d{20}", line):
            return True
    return False


def odd_ledger(data):
    try:
        ledger = json.loads(data)
        entries = ledger.get("entries", [])
        sums = ("costUsd", "inputTokens", "outputTokens", "cacheCreationTokens", "cacheReadTokens")
        rows = [m for e in entries for m in [e, *(e.get("models") or [])]]
        return any(k in m and (isinstance(m[k], bool) or not isinstance(m[k], (int, float, type(None)))) for m in rows for k in sums) or any(m.get(k, 0) is None for m in rows for k in sums)
    except (ValueError, AttributeError, TypeError):
        return True


def odd_closed_at(data):
    try:
        closed = json.loads(data).get("closedAt")
        return bool(closed or closed in ([], {})) and not isinstance(closed, str)
    except (ValueError, AttributeError):
        return False


def explained(part, q, left):
    if part in ("meta", "posture"):
        return q["op"] == "cached" and any(odd_closed_at(d) for name, (d, _) in left.items() if name.endswith(".meta.json"))
    if part == "cost":
        return any(odd_ledger(d) for name, (d, _) in left.items() if name.endswith("cost-tracker.json"))
    return any(unreadable_text(d) for name, (d, _) in left.items() if name.endswith(".jsonl"))


def run(side, make, seed, root):
    """One sequence on one side, from an empty folder; what it answered and left."""
    shutil.rmtree(root, ignore_errors=True)
    data = os.path.join(root, "data")
    os.makedirs(data)
    asked = []

    def ask(q):
        answer = side.ask(dict(q, data=data))
        asked.append((q, answer))

    make(random.Random(seed), root, data, ask)
    return asked, files(root)


LONE = re.compile("[\ud800-\udfff]")


def cut_pair(q, x, y):
    """The one known difference: the original cuts a text between the halves of a
    surrogate pair, which a Rust string cannot hold; the port has U+FFFD there.
    Only the units no route answers with."""
    if q["op"] not in ("interrupted", "waiting", "attention", "resume"):
        return False
    repaired = json.loads(LONE.sub("\ufffd", json.dumps(x, ensure_ascii=False)))
    return canon(repaired) == canon(y)


def parsed(op, answer):
    """The list is compared as the values its text holds."""
    if op == "list" and isinstance(answer.get("ok"), str):
        return {"ok": json.loads(answer["ok"])}
    return answer


def canon(value):
    return mask(json.dumps(value, sort_keys=True, ensure_ascii=False).encode("utf-8", "surrogatepass"))


def main():
    work, part = os.path.abspath(sys.argv[1]), sys.argv[2]
    count = int(sys.argv[3]) if len(sys.argv) > 3 else 100
    seed = int(sys.argv[4]) if len(sys.argv) > 4 else 1
    base = os.path.join(work, part)
    os.makedirs(os.path.join(base, "home"), exist_ok=True)
    original, port = Side("original", base), Side("port", base)
    root = os.path.join(base, "run")
    ops, operations, unsupported, different, cuts = {}, 0, {}, [], 0
    for n in range(seed, seed + count):
        a, fa = run(original, SEQUENCES[part], n, root)
        b, fb = run(port, SEQUENCES[part], n, root)
        operations += len(a)
        skipped = False
        for i, ((q, x), (_, y)) in enumerate(zip(a, b)):
            ops[q["op"]] = ops.get(q["op"], 0) + 1
            if "unsupported" in y and os.environ.get("DIFFTEST_SHOW"):
                print("unsupported", n, i, json.dumps(q)[:1500], file=sys.stderr)
            if "unsupported" in y:
                # The route hands this to the original: nothing to compare, and
                # what follows may rest on what only the original did.
                unsupported[q["op"]] = unsupported.get(q["op"], 0) + 1
                if not explained(part, q, fb):
                    different.append((n, i, "unexplained unsupported " + q["op"], q, x, y))
                skipped = True
                break
            if canon(parsed(q["op"], x)) != canon(parsed(q["op"], y)):
                if cut_pair(q, x, y):
                    cuts += 1
                    continue
                different.append((n, i, q["op"], q, x, y))
                skipped = True
                break
        if not skipped:
            if len(a) != len(b):
                different.append((n, -1, "length", {}, len(a), len(b)))
            elif fa != fb:
                names = sorted(k for k in set(fa) | set(fb) if fa.get(k) != fb.get(k))
                different.append((n, -1, "files", names, fa.get(names[0]), fb.get(names[0])))
        if len(different) >= 8:
            break
    original.close()
    port.close()
    shutil.rmtree(root, ignore_errors=True)
    print(json.dumps({"part": part, "sequences": n - seed + 1, "operations": operations, "ops": ops, "unsupported": unsupported, "cut_pairs": cuts, "differences": len(different)}))
    for n, i, op, q, x, y in different:
        print(f"--- seed {n} step {i} {op}")
        print("  asked   ", json.dumps(q, default=repr)[:700])
        first_difference(canon(x).decode(errors="replace"), canon(y).decode(errors="replace"))
    sys.exit(1 if different else 0)


def first_difference(x, y):
    at = next((i for i, (a, b) in enumerate(zip(x, y)) if a != b), min(len(x), len(y)))
    print("  original", x[max(0, at - 200): at + 300])
    print("  port    ", y[max(0, at - 200): at + 300])


if __name__ == "__main__":
    main()

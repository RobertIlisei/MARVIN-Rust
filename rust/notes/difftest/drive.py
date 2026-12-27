#!/usr/bin/env python3
"""Differential run of the port against the TypeScript original.

    cargo build --release -p marvin-notes --example difftest
    python3 drive.py <work folder> [sequences|parsers|writers|all] [count] [seed]

Each sequence of operations runs on the original, then, from an empty folder at
the same path, on the port; every answer and every file is compared. Only the
clock is masked. `MARVIN_SIDECAR` points at the sidecar whose node_modules hold
typescript (default: this repository's).
"""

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


# No input of a sensible size needs more; past it the answer is "unfinished".
LIMIT_S = float(os.environ.get("DIFFTEST_LIMIT_S", "15"))


class Side:
    def __init__(self, kind, work):
        env = {"HOME": os.path.join(work, "home"), "PATH": os.environ["PATH"], "MARVIN_DATA_DIR": os.path.join(work, "data"), "TZ": "UTC", "GIT_CONFIG_NOSYSTEM": "1", "SIDE": SIDE, "LANG": "en_US.UTF-8"}
        if kind == "original":
            self.argv = ["node", "--max-old-space-size=4096", "--import", os.path.join(HERE, "loader.mjs"), os.path.join(HERE, "original.mjs")]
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
                return json.loads(line[line.index(b"\x01") + 1:])

    def close(self):
        self.child.stdin.close()
        self.child.wait()


# ---- inputs -----------------------------------------------------------------
WORDS = ["retry", "upload", "timeout", "cache", "parser", "login", "export", "the", "a", "of", "fix", "add", "test", "docs", "queue", "index", "été", "naïve", "Ünicode", "straße", "ștergere", "日本語", "🚀", "src/app.ts", "lib/x/y.rs:12", "ADR-0007", "[[tidy-readme]]", "`code`", "shipped", "committed", "decided", "status", "v1.2.3", "#42", "a\\b", "\"quoted\"", "it's", "--", "*bold*", "İ", "ﬁ", "e\u0301", "\u00a0", "\u2028", "\ufeff", "\t"]


def words(r, low=1, high=8):
    return " ".join(r.choice(WORDS) for _ in range(r.randint(low, high)))


def maybe(r, p, value):
    return value if r.random() < p else None


def title(r):
    k = r.random()
    if k < 0.04:
        return ""
    if k < 0.08:
        return "x" * r.choice([119, 120, 121, 500])
    if k < 0.12:
        return "😀" * r.choice([59, 60, 61])
    if k < 0.18:
        return words(r) + r.choice(["\nstatus: done", "\r\nmore", " ---", ": colon", "  "])
    if k < 0.45:
        return r.choice(["Retry the upload after a timeout", "Fix the login parser cache", "Add a test for the export queue", "Retry upload after the timeout"])
    return words(r, 1, 9)


def body(r):
    k = r.random()
    if k < 0.25:
        return ""
    if k < 0.3:
        return "y" * r.choice([1999, 2000, 2001, 9000])
    if k < 0.34:
        return "> " + "n" * r.choice([3990, 3998, 4000, 20000])
    if k < 0.45:
        return words(r) + "\r\n\r\n" + words(r) + "\r\n"
    if k < 0.55:
        return r.choice(["---\nstatus: done\n---", "> done — old note\n" + words(r), "  \n" + words(r) + "\n\n\n", "committed in abc1234", "we decided to keep it"])
    return "\n".join(words(r, 1, 12) for _ in range(r.randint(1, 4)))


def severity(r):
    return r.choice(["low", "medium", "high", "med", "HIGH", " urgent ", "p0", "", "critical"])


KIND = ["unspecified", "bug", "feature", "investigate", "test", "docs", "chore"]
STATUS = ["provisional", "open", "doing", "done", "dismissed"]
SESSIONS = ["11111111-aaaa", "22222222-bbbb", "s", ""]
ATS = ["2026-01-05T09:30:00.000Z", "2026-06-01T00:00:00.000Z", "2026-11-30T23:59:59.999Z"]


def some(r, fields):
    out = {}
    for key, p, make in fields:
        if r.random() < p:
            out[key] = make()
    return out


def junk(r):
    return r.choice([None, 1, True, "", "x", [], {}, 1.5, -3, 10**12, "open"])


def tool_args(r, name, ids):
    pick = lambda: r.choice(ids) if ids and r.random() < 0.85 else r.choice(["no-such", "", "../x", "tidy-readme", words(r)])
    if name == "backlog_add":
        a = some(r, [("body", 0.6, lambda: body(r)), ("severity", 0.4, lambda: severity(r)), ("priority", 0.1, lambda: severity(r)), ("type", 0.1, lambda: r.choice(["bug", "chore", "debt", "idea", "no"])), ("kind", 0.3, lambda: r.choice(KIND + ["epic"])), ("release", 0.1, lambda: r.choice(["v1.2", "", "v3.0 freeze", "x" * 80])), ("origin", 0.1, lambda: words(r, 1, 3)), ("waitsOn", 0.1, lambda: words(r)), ("relatesTo", 0.15, pick), ("blocked", 0.15, lambda: r.choice([True, False])), ("blockedOn", 0.1, lambda: words(r)), ("provisional", 0.4, lambda: r.choice([True, False])), ("force", 0.1, lambda: True)])
        a["title"] = title(r)
    elif name == "backlog_list":
        a = some(r, [("status", 0.7, lambda: r.choice(STATUS + ["all", "x"])), ("limit", 0.3, lambda: r.choice([0, 1, 2, 500, 501, -1, 1.5])), ("offset", 0.3, lambda: r.choice([0, 1, 3, -1]))])
    elif name == "backlog_resolve":
        a = some(r, [("note", 0.5, lambda: r.choice([words(r), "", "a\nb\r\nc", "n" * 1000]))])
        a["id"] = pick()
        a["resolution"] = r.choice(["keep", "done", "dismissed", "done", "x"])
    elif name == "backlog_update":
        a = some(r, [("severity", 0.25, lambda: severity(r)), ("priority", 0.05, lambda: severity(r)), ("kind", 0.2, lambda: r.choice(KIND)), ("type", 0.1, lambda: r.choice(["bug", "idea"])), ("release", 0.1, lambda: r.choice(["v2", ""])), ("origin", 0.1, lambda: words(r, 1, 2)), ("waitsOn", 0.1, lambda: r.choice(["", words(r)])), ("blocked", 0.15, lambda: r.choice([True, False])), ("blockedOn", 0.1, lambda: r.choice(["", words(r), "z" * 201])), ("note", 0.2, lambda: r.choice(["", words(r), "n" * 4100])), ("body", 0.2, lambda: body(r))])
        a["id"] = pick()
    elif name == "backlog_groom":
        a = some(r, [("staleDays", 0.4, lambda: r.choice([0, 1, 30, -1, 1.5])), ("maxFindings", 0.4, lambda: r.choice([0, 1, 3, 100]))])
    elif name == "backlog_claim":
        a = {"id": pick()}
    elif name == "remember":
        a = some(r, [("body", 0.6, lambda: r.choice([body(r), "b" * 1500, "b" * 4001, ""])), ("type", 0.4, lambda: r.choice(["user", "feedback", "project", "reference", "practice", "x"]))])
        a["name"] = r.choice(["Port is shared", "port is SHARED", "Über cache", "日本語", "", "../x", "a\nb", "x" * 200, words(r, 1, 4)])
        a["hook"] = r.choice([words(r, 2, 12), "h" * r.choice([159, 160, 161, 400]), "", "a\nb   c", "shipped v1.2 and committed", "We tried x, it was wrong, do y instead"])
    else:
        a = some(r, [("limit", 0.4, lambda: r.choice([0, 1, 100, -1, 2.5]))])
        a["query"] = r.choice([words(r, 1, 2), "", "cache", "Ü", " "])
    if r.random() < 0.04 and a:
        a[r.choice(list(a))] = junk(r)
    if r.random() < 0.01:
        return r.choice([None, [], "x", 3])
    return a


# ---- damage -----------------------------------------------------------------
def item_text(r, slug):
    fm = [("id", slug), ("title", words(r)), ("status", r.choice(STATUS + ["", "weird"])), ("severity", severity(r)), ("kind", r.choice(KIND + ["?"])), ("release", r.choice(["", "v1"])), ("blocked", r.choice(["true", "false", "yes"])), ("blockedOn", r.choice(["", "kind: bug", words(r)])), ("sessionId", r.choice(SESSIONS)), ("claimedBy", r.choice(["", "11111111-aaaa"])), ("claimedBranch", r.choice(["", "marvin/tab/x"])), ("created", r.choice(ATS + ["", "yesterday", "2026-03-01"])), ("updated", r.choice(ATS + ["", "junk"])), ("resolvedBy", r.choice(["", "git:abc1234"])), ("reopenedAt", r.choice(["", ATS[1]]))]
    r.random() < 0.1 and r.shuffle(fm)
    text = "---\n" + "".join(f"{k}: {v}\n" for k, v in fm if r.random() < 0.85) + r.choice(["---\n", "---\n", "---", ""]) + "\n" + body(r)
    k = r.random()
    if k < 0.1:
        text = text.replace("\n", "\r\n")
    elif k < 0.13:
        text = text[: r.randint(0, len(text))]
    elif k < 0.15:
        text = "\ufeff" + text
    elif k < 0.17:
        text = ""
    return text


def damage(r, ids):
    slug = r.choice((ids or ["x"]) + ["tidy-readme", "hand-made", "été"])
    k = r.random()
    if k < 0.45:
        return {"op": "fs", "do": "write", "path": f".marvin/backlog/{slug}.md", "text": item_text(r, slug)}
    if k < 0.55:
        return {"op": "fs", "do": "remove", "path": f".marvin/backlog/{slug}.md"}
    if k < 0.6:
        return {"op": "fs", "do": "bytes", "path": f".marvin/backlog/{slug}.md", "hex": bytes(r.randrange(256) for _ in range(r.randint(1, 60))).hex()}
    if k < 0.63:
        return {"op": "fs", "do": "mkdir", "path": f".marvin/backlog/dir-{r.randrange(3)}.md"}
    if k < 0.66:
        return {"op": "fs", "do": "link", "path": f".marvin/backlog/link-{r.randrange(3)}.md", "to": "../../docs/outside.md"}
    if k < 0.76:
        return {"op": "fs", "do": "write", "path": ".marvin/backlog-closed.idx", "text": r.choice(["", "{}\n", "junk\n", "[]", "\r\n", json.dumps({"id": slug}) + "\n", "x\ty\tz\n"])}
    if k < 0.8:
        return {"op": "fs", "do": "write", "path": ".marvin/backlog.md", "text": r.choice(["", "# mine\n", "junk"])}
    if k < 0.88:
        return {"op": "fs", "do": "write", "path": f"docs/decisions/{r.choice(['0007-a-b', '0001-été', '12-x'])}.md", "text": "# ADR\n"}
    if k < 0.92:
        return {"op": "fs", "do": "write", "path": f".marvin/memory/{r.choice(['a', 'port-is-shared', 'broken'])}.md", "text": r.choice(["", "no front matter", "---\nname: A\ndescription: d\ntype: project\n---\n\nbody\n", "---\r\nname: B\r\ndescription: é\r\n---\r\n", "---\nname:\n---\n", "m" * 20000])}
    if k < 0.95:
        return {"op": "fs", "do": "write", "path": "src/app.ts", "text": "x\n"}
    return {"op": "fs", "do": "write", "path": f".marvin/backlog/{slug}.md", "text": "---\ntitle: big\nstatus: open\n---\n" + "z" * 20_000}


def git(root, *args):
    env = {"PATH": os.environ["PATH"], "HOME": os.path.dirname(root), "GIT_CONFIG_NOSYSTEM": "1", "GIT_AUTHOR_NAME": "f", "GIT_AUTHOR_EMAIL": "f@example.invalid", "GIT_COMMITTER_NAME": "f", "GIT_COMMITTER_EMAIL": "f@example.invalid", "GIT_AUTHOR_DATE": "2027-06-01T10:00:00Z", "GIT_COMMITTER_DATE": "2027-06-01T10:00:00Z"}
    subprocess.run(["git", "-C", root, "-c", "commit.gpgsign=false", *args], env=env, check=True, capture_output=True)


def apply_fs(root, op):
    if op["do"] == "git":
        git(root, *op["args"])
        return
    path = os.path.join(root, op["path"])
    try:
        os.makedirs(os.path.dirname(path), exist_ok=True)
        if op["do"] in ("write", "bytes"):
            if os.path.islink(path):
                os.remove(path)
            data = bytes.fromhex(op["hex"]) if op["do"] == "bytes" else op["text"].encode("utf-8", "replace")
            with open(path, "wb") as f:
                f.write(data)
        elif op["do"] == "remove":
            os.remove(path)
        elif op["do"] == "mkdir":
            os.mkdir(path)
        elif op["do"] == "link":
            os.symlink(op["to"], path)
    except OSError:
        pass


# ---- comparison ---------------------------------------------------------------
NOW = re.compile(r"2026-12-(2[6-9])T\d\d:\d\d:\d\d(\.\d+)?Z")
DAY = re.compile(r"2026-12-(2[6-9])")


def mask(text):
    return DAY.sub("<day>", NOW.sub("<now>", text))


def snapshot(root, data):
    out = {}
    for base in (root, data):
        for folder, dirs, files in os.walk(base):
            dirs[:] = sorted(d for d in dirs if d != ".git")
            for name in sorted(files) + [d for d in dirs]:
                path = os.path.join(folder, name)
                rel = os.path.relpath(path, os.path.dirname(base))
                if os.path.islink(path):
                    out[rel] = "-> " + os.readlink(path)
                elif os.path.isdir(path):
                    out[rel] = "<dir>"
                else:
                    with open(path, "rb") as f:
                        text = mask(f.read().decode("utf-8", "surrogateescape"))
                    if name.endswith(".idx"):
                        text = re.sub(r"\b1[78]\d{11}(\.\d+)?", "<mtime>", text)
                    out[rel] = text
        exclude = os.path.join(base, ".git", "info", "exclude")
        if os.path.exists(exclude):
            with open(exclude, "rb") as f:
                out["exclude"] = f.read().decode("utf-8", "surrogateescape")
    return out


def numbers(value):
    """1e+20 and 100000000000000000000 are one JSON number."""
    if isinstance(value, float) and value.is_integer():
        return int(value)
    if isinstance(value, list):
        return [numbers(v) for v in value]
    if isinstance(value, dict):
        return {k: numbers(v) for k, v in value.items()}
    return value


def same(a, b):
    return mask(json.dumps(numbers(a), sort_keys=True)) == mask(json.dumps(numbers(b), sort_keys=True))


def refused_shape(request, a, b):
    """Known: arguments that are not an object (no model can send them: the CLI
    always sends one). The original's SDK refuses the JSON-RPC request; the port
    answers a tool error."""
    args = request.get("args")
    error = (a.get("ok") or {}) if isinstance(a.get("ok"), dict) else {}
    return request.get("op") == "tool" and not isinstance(args, dict) and "expected record" in str(error.get("error")) and "expected an object" in json.dumps(b)


class Tally:
    def __init__(self):
        self.asked = 0
        self.unread = 0
        self.known = 0
        self.unfinished = []
        self.diffs = []

    def compare(self, what, request, a, b):
        self.asked += 1
        if "unfinished" in b:
            self.diffs.append({"where": what, "request": request, "original": a, "port": b})
        elif "unfinished" in a:
            # The port answered; there is nothing to compare it with.
            self.unfinished.append({"where": what, "request": request, "original": a, "port": b})
        elif "unread" in b:
            self.unread += 1
        elif refused_shape(request, a, b):
            self.known += 1
        elif not same(a, b) and not ("threw" in a and "threw" in b):
            self.diffs.append({"where": what, "request": request, "original": a, "port": b})

    def summary(self):
        return (f"{self.known} known (non-object arguments), "
                f"{len(self.unfinished)} the original did not finish (port did), {len(self.diffs)} differences")


# ---- sequences ----------------------------------------------------------------
TOOLS = ["backlog_add"] * 8 + ["backlog_list"] * 2 + ["backlog_resolve"] * 3 + ["backlog_update"] * 3 + ["backlog_groom", "backlog_claim", "backlog_claim"] + ["remember"] * 3 + ["recall"] * 2


def next_op(r, root, ids, mode):
    pick = lambda: r.choice(ids) if ids and r.random() < 0.85 else r.choice(["no-such", "", "../x", "tidy-readme"])
    if mode == "plans":
        return plan_disk_op(r, root)
    k = r.random()
    if k < 0.55:
        name = r.choice(TOOLS)
        server = "memory" if name in ("remember", "recall") else "backlog"
        return {"op": "tool", "root": root, "server": server, "name": name, "args": tool_args(r, name, ids), "session": maybe(r, 0.8, r.choice(SESSIONS)), "branch": maybe(r, 0.3, r.choice(["marvin/tab/x", "main", ""]))}
    if k < 0.70:
        return damage(r, ids)
    choice = r.choice(["add", "update", "claim", "status", "overview", "resolved", "list", "get", "rewrite", "relink", "groom", "rewrite-memory"])
    q = {"op": choice, "root": root}
    if choice == "add":
        q["input"] = some(r, [("body", 0.6, lambda: body(r)), ("severity", 0.4, lambda: r.choice(["low", "medium", "high"])), ("kind", 0.2, lambda: r.choice(KIND)), ("release", 0.1, lambda: "v1"), ("waitsOn", 0.1, lambda: words(r)), ("relatesTo", 0.2, pick), ("blocked", 0.2, lambda: True), ("blockedOn", 0.1, lambda: words(r)), ("sessionId", 0.5, lambda: r.choice(SESSIONS)), ("provisional", 0.4, lambda: True), ("force", 0.3, lambda: True)])
        q["input"]["title"] = title(r)
    elif choice == "update":
        q["id"] = pick()
        q["fields"] = some(r, [("severity", 0.4, lambda: r.choice(["low", "medium", "high"])), ("body", 0.4, lambda: body(r)), ("kind", 0.3, lambda: r.choice(KIND)), ("blocked", 0.2, lambda: r.choice([True, False])), ("blockedOn", 0.2, lambda: r.choice(["", words(r)])), ("release", 0.1, lambda: r.choice(["", "v2"])), ("note", 0.2, lambda: words(r))])
    elif choice == "claim":
        q.update(id=pick(), claim=some(r, [("branch", 0.5, lambda: "marvin/tab/y")]), now=r.choice(ATS))
        q["claim"]["sessionId"] = r.choice(SESSIONS)
    elif choice == "status":
        q.update(id=pick(), status=r.choice(STATUS))
        if r.random() < 0.5:
            q["note"] = r.choice([words(r), "", "a\nb"])
    elif choice == "resolved":
        q["opts"] = some(r, [("status", 0.5, lambda: r.choice(["done", "dismissed"])), ("limit", 0.5, lambda: r.choice([1, 2, 0, -1, 1.7, 100, 10**9])), ("offset", 0.5, lambda: r.choice([0, 1, 2, -5, 0.5, 10**9]))])
    elif choice == "list":
        if r.random() < 0.7:
            q["status"] = r.choice(STATUS + ["x"])
    elif choice == "get":
        q["id"] = pick()
    elif choice == "groom":
        q["now"] = r.choice([1767225600000, 1798000000000, 1830000000000])
        q["opts"] = some(r, [("staleDays", 0.5, lambda: r.choice([1, 14, 1000])), ("maxFindings", 0.4, lambda: r.choice([1, 2, 50]))])
    return q


def checklist_message(r):
    head = r.choice(["## Steps", "Definition of Done:", "**Done when**", "### Scope of Done", "Steps", "", "## Plan", "Do this:"])
    marks = lambda i: r.choice([f"{i}. ", f"{i}) ", "- ", "* ", "- [ ] ", "- [x] ", f"**{i}. ", f"  {i}. ", "+ ", f"[{i}] ", f"{i}.", "• "])
    lines = [words(r, 0, 4), head]
    for i in range(1, r.randint(0, 9)):
        lines.append(marks(i) + r.choice([words(r, 1, 6), words(r) + "**", "see ADR-0001", "", "s" * 400, "Run `npm test`", "[2] tagged", "Commit and push"]))
        r.random() < 0.15 and lines.append(r.choice(["", "   continuation", "```", "## Notes", "> quote", "  - nested"]))
    text = r.choice(["\n", "\n", "\r\n", "\n\n"]).join(lines)
    if r.random() < 0.02:
        text = text * 200
    return text


def tag_text(r):
    n = lambda: r.choice(["1", "2", "3", "0", "12", "99999999999999999999", "999", "1000", "1001", "9007199254740992", "١", "-1", "1.5", "007", " "])
    tag = r.choice([f"[{n()}]", f"[{n()}.{n()}]", f"[{n()}-{n()}]", f"[{n()}–{n()}]", f"[{n()},{n()}]", "[x]", "[]", f"[ {n()} ]", f"[{n()}.a]", f"[{n()}", f"- [ ] [{n()}]", f"**[{n()}]**"])
    return r.choice(["", " ", "\t", "\n", "x "]) + tag + r.choice(["", " ", ": ", " — ", "\n"]) + words(r, 0, 5)


def todos(r):
    out = []
    for _ in range(r.randint(0, 7)):
        row = some(r, [("content", 0.95, lambda: tag_text(r) if r.random() < 0.3 else f"[{r.randint(1, 6)}{r.choice(['', '', '.1', '.2', '.a', '-7'])}] {words(r, 1, 3)}"), ("status", 0.95, lambda: r.choice(["pending", "in_progress", "completed", "superseded", "x"])), ("activeForm", 0.3, lambda: words(r))])
        out.append(row if r.random() > 0.04 else junk(r))
    return out if r.random() > 0.05 else junk(r)


def step(r):
    out = some(r, [("content", 0.95, lambda: r.choice([words(r, 1, 4), "Run the tests", "Playwright e2e passes", "Merge the branch", "fast-band green", "[1] x", ""])), ("status", 0.9, lambda: r.choice(["pending", "in_progress", "completed", "superseded"])), ("id", 0.5, lambda: words(r, 1, 1)), ("subtasks", 0.25, lambda: [some(r, [("key", 0.9, lambda: r.choice(["1", "2", "a"])), ("content", 0.9, lambda: words(r, 1, 2)), ("status", 0.9, lambda: r.choice(["pending", "completed", "superseded"]))]) for _ in range(r.randint(0, 3))])])
    return out if r.random() > 0.04 else junk(r)


def plan_state(r):
    if r.random() < 0.06:
        return junk(r)
    plans = []
    for _ in range(r.randint(0, 3)):
        plans.append(some(r, [("id", 0.95, lambda: r.choice(["p1", "p2", "p3"])), ("title", 0.6, lambda: words(r)), ("steps", 0.9, lambda: [step(r) for _ in range(r.randint(0, 7))]), ("seeded", 0.5, lambda: r.choice([True, True, False, "true"])), ("source", 0.3, lambda: words(r, 1, 1)), ("updatedAt", 0.4, lambda: r.choice(ATS)), ("dismissed", 0.1, lambda: True)]))
    out = some(r, [("activePlanId", 0.85, lambda: r.choice(["p1", "p1", "p2", "zz", None])), ("lastTodoAt", 0.4, lambda: r.choice(ATS)), ("extra", 0.1, lambda: junk(r))])
    out["plans"] = plans if r.random() > 0.04 else junk(r)
    return out


def command(r):
    return r.choice(["npm test", "npx vitest run", "npx playwright test", "mvn -q verify", "make test-fast", "cargo test -p x", "pytest -q", "go test ./...", "git merge marvin/tab/x", "echo npm test", "pnpm run test:e2e", "yarn test", "./gradlew test", "make fast", "ls", "swift test", words(r), "npm run test && git push", "vitest", "bun test", "npx jest", "tsc --noEmit", "npm run fast-band", "CI=1 npm test", "test"])


def plan_disk_op(r, root):
    project, session = r.choice(["proj", "proj", "p2", "../x", ""]), r.choice(["s1", "s1", "s2", "a b", "x" * 200])
    q = {"root": root, "project": project + os.path.basename(root) if project in ("proj", "p2") else project, "session": session}
    k = r.random()
    if k < 0.2:
        q.update(op="planWrite", state=plan_state(r) if r.random() > 0.02 else {"big": "é" * 140_000})
    elif k < 0.4:
        q.update(op="planRead")
    elif k < 0.55:
        q.update(op="seed", text=checklist_message(r), at=r.choice(ATS))
    elif k < 0.7:
        q.update(op="tick", event={"kind": "merge"} if r.random() < 0.3 else {"kind": "job", "command": command(r)}, at=r.choice(ATS))
    elif k < 0.8:
        name = r.choice(["2026-01-02-a", "b-plan", "été", "c"])
        text = r.choice(["# Plan: ", "# ", "", "## x\n# Plan — ", "\ufeff# "]) + words(r, 0, 4) + "\n" + checklist_message(r)
        return {"op": "fs", "do": r.choice(["write", "write", "write", "remove"]), "path": f".marvin/plans/{name}.md", "text": text}
    else:
        q.update(op="rewrite-plans")
    return q


def reset(root, data, git_repo):
    for folder in (root, data):
        shutil.rmtree(folder, ignore_errors=True)
        os.makedirs(folder)
    if git_repo:
        git(root, "init", "-q", "-b", "main")
        git(root, "commit", "-q", "--allow-empty", "-m", "first")


def sequences(work, count, seed, mode="backlog"):
    tally = Tally()
    sides = [Side("original", work), Side("port", work)]
    data = os.path.join(work, "data")
    files = 0
    for n in range(count):
        r = random.Random(f"{seed}-{mode}-{n}")
        root = os.path.join(work, f"{mode[0]}{seed}-{n}")
        git_repo = mode == "backlog" and r.random() < 0.08
        reset(root, data, git_repo)
        ops, first, ids = [], [], []
        for _ in range(r.randint(4, 24)):
            if git_repo and ids and r.random() < 0.2:
                trailer = r.choice(["Fixes-Backlog: ", "fixes-backlog: ", "Fixes-Backlog:"]) + r.choice([r.choice(ids), f"{r.choice(ids)}, {r.choice(ids)}", "no-such", f"{r.choice(ids)} nope", ""])
                batch = [{"op": "fs", "do": "git", "args": ["commit", "-q", "--allow-empty", "-m", words(r, 1, 4) + "\n\n" + trailer]}, {"op": "derive", "root": root}]
            else:
                batch = [next_op(r, root, ids, mode)]
            for op in batch:
                if op["op"] == "fs":
                    apply_fs(root, op)
                    ops.append(op)
                    first.append(None)
                    continue
                time.sleep(0.002)
                reply = sides[0].ask(op)
                ops.append(op)
                first.append(reply)
                found = reply.get("ok")
                made = found.get("item") if isinstance(found, dict) else None
                if isinstance(made, dict) and made.get("id") not in ids:
                    ids.append(made["id"])
                if op.get("name") == "backlog_add":
                    ids.extend(i for i in re.findall(r"`([^`\n]+)`", json.dumps(reply, ensure_ascii=False))[:1] if i not in ids)
        before = snapshot(root, data)
        reset(root, data, git_repo)
        for op, reply in zip(ops, first):
            if op["op"] == "fs":
                apply_fs(root, op)
                continue
            time.sleep(0.002)
            tally.compare(f"{mode} seq {n}", op, reply, sides[1].ask(op))
        after = snapshot(root, data)
        files += len(before)
        if before != after:
            for path in sorted(set(before) | set(after)):
                if before.get(path) != after.get(path):
                    tally.diffs.append({"where": f"{mode} seq {n} file {path}", "original": before.get(path), "port": after.get(path)})
                    break
        shutil.rmtree(root, ignore_errors=True)
    for side in sides:
        side.close()
    print(f"{mode}: {count} sequences, {tally.asked} operations compared, {files} files compared, {tally.unread} unread by the port, {tally.summary()}")
    return tally


def parsers(work, count, seed):
    tally = Tally()
    sides = [Side("original", work), Side("port", work)]
    r = random.Random(f"{seed}-parsers")
    makers = {
        "checklist": lambda: {"text": checklist_message(r)},
        "stepText": lambda: {"text": r.choice([tag_text(r), "- [ ] " + words(r), "**" + words(r) + "**", "`" + words(r) + "`", "  " + words(r) + " .  "])},
        "tag": lambda: {"text": tag_text(r)},
        "summarise": lambda: {"slug": r.choice(["a-b-c", "été", "x"]), "text": r.choice(["# Plan: ", "# ", "#", "", "intro\n# PLAN — "]) + words(r, 0, 4) + "\n" + checklist_message(r)},
        "closedSteps": lambda: {"todos": todos(r)},
        "apply": lambda: {"state": plan_state(r), "todos": todos(r), "at": r.choice(ATS)},
        "merge": lambda: {"existing": plan_state(r), "incoming": plan_state(r)},
        "tickKind": lambda: {"text": command(r)},
        "spineReminder": lambda: {"state": plan_state(r), "just": r.random() < 0.5},
        "pathRefs": lambda: {"text": " ".join(r.choice([words(r), "src/a/b.ts", "a.rs:10", "./x.md", "docs/decisions/0001-x.md", "http://a/b.ts", "`lib/é.swift`", "a/b", "..", "x.verylongextension"]) for _ in range(r.randint(0, 8)))},
        "classify": lambda: {"title": title(r), "body": body(r)},
        "remember": lambda: {"input": some(r, [("hook", 1, lambda: r.choice([words(r, 0, 14), title(r), body(r)])), ("body", 0.6, lambda: body(r)), ("type", 0.5, lambda: r.choice(["practice", "project", "x"]))])},
        "reminder": lambda: {"key": f"k{r.randrange(4)}", "resume": maybe(r, 0.7, f"r{r.randrange(3)}"), "slot": r.choice(["plan", "tree"]), "text": maybe(r, 0.85, r.choice(["a", "b", "é"])), "now": r.choice([0, 1, 1_799_999, 1_800_000, 1_800_001, 9_000_000])},
    }
    per = max(1, count // len(makers))
    names = list(makers)
    for i in range(per * len(names)):
        op = names[i % len(names)]
        q = {"op": op, **makers[op]()}
        tally.compare(f"parser {op} seed {seed} index {i}", q, sides[0].ask(q), sides[1].ask(q))
    for side in sides:
        side.close()
    plan = per * 9
    print(f"parsers: {per * len(names)} inputs ({per} per function, {plan} to the plan parsers), {tally.unread} unread by the port, {tally.summary()}")
    return tally


def damaged_items(root):
    """Item files that are not one whole item, and temporary files left behind."""
    folder = os.path.join(root, ".marvin", "backlog")
    bad = 0
    for name in os.listdir(folder) if os.path.isdir(folder) else []:
        if not name.endswith(".md"):
            bad += 1
            continue
        with open(os.path.join(folder, name), "rb") as f:
            text = f.read()
        bad += not (text.startswith(b"---\nid: ") and b"\n---\n" in text and text.endswith(b"\n"))
    return bad


def writers(work, count, seed):
    """Both write one folder at once; afterwards both must read it alike."""
    tally = Tally()
    sides = [Side("original", work), Side("port", work)]
    data = os.path.join(work, "data")
    broken = 0
    damaged = 0
    for n in range(count):
        root = os.path.join(work, f"w{seed}-{n}")
        reset(root, data, False)
        replies = [[], []]

        def run(k):
            r = random.Random(f"{seed}-writers-{n}-{k}")
            ids = []
            for _ in range(20):
                op = next_op(r, root, ids, "backlog")
                if op["op"] == "fs":
                    continue
                reply = sides[k].ask(op)
                replies[k].append(reply)
                found = reply.get("ok")
                if isinstance(found, dict) and isinstance(found.get("item"), dict):
                    ids.append(found["item"]["id"])

        threads = [threading.Thread(target=run, args=(k,)) for k in (0, 1)]
        for t in threads:
            t.start()
        for t in threads:
            t.join()
        broken += sum("panic" in reply for reply in replies[1])
        damaged += damaged_items(root)
        for q in [{"op": "overview"}, {"op": "resolved", "opts": {"limit": 500}}, {"op": "list"}, {"op": "rewrite"}, {"op": "rewrite-memory"}]:
            q["root"] = root
            tally.compare(f"writers {n}", q, sides[0].ask(q), sides[1].ask(q))
        shutil.rmtree(root, ignore_errors=True)
    for side in sides:
        side.close()
    print(f"writers: {count} folders written by both at once, {tally.asked} reads compared, {broken} panics, {damaged} damaged or left-over files, {tally.summary()}")
    return tally


def main():
    work = os.path.realpath(sys.argv[1])
    what = sys.argv[2] if len(sys.argv) > 2 else "all"
    count = int(sys.argv[3]) if len(sys.argv) > 3 else 0
    seed = int(sys.argv[4]) if len(sys.argv) > 4 else 1
    os.makedirs(os.path.join(work, "home"), exist_ok=True)
    runs = []
    if what in ("sequences", "all"):
        runs.append(sequences(work, count or 5000, seed))
    if what in ("plans", "all"):
        runs.append(sequences(work, count or 2000, seed, "plans"))
    if what in ("parsers", "all"):
        runs.append(parsers(work, count or 40000, seed))
    if what in ("writers", "all"):
        runs.append(writers(work, count or 300, seed))
    diffs = [d for t in runs for d in t.diffs]
    with open(os.path.join(work, "unfinished.jsonl"), "w") as f:
        for d in (d for t in runs for d in t.unfinished):
            f.write(json.dumps(d) + "\n")
    with open(os.path.join(work, "differences.jsonl"), "w") as f:
        for d in diffs:
            f.write(json.dumps(d) + "\n")
    for d in diffs[:12]:
        print(json.dumps(d)[:1500])
    sys.exit(1 if diffs else 0)


if __name__ == "__main__":
    main()

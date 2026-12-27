#!/usr/bin/env python3
"""Differential run of marvin-trees against the TypeScript original, only in
repositories it makes under the work folder.

    cargo build -p marvin-trees --example difftest
    MODULES=<a sidecar with node_modules> python3 drive.py <work folder> [seeds] [steps] [first seed] [side by side]

Histories also reach what both sides refuse to destroy (a `git` that stands in
and fails, deleted folders, detached HEADs, records that point outside, a
linked .marvin, drops of dirty trees); "reached:" counts the texts seen.

Each sequence runs on the original, then from an empty folder at the same path
on the port; after every step the answer and the whole state (registry,
manifests, refs, working trees, info/exclude, records) are compared. Only clock
values and random ids are masked.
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
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
SIDE = os.environ.get("MARVIN_SIDECAR", os.path.join(REPO, "sidecar"))
MODULES = os.environ.get("MODULES", SIDE)
PORT_BIN = os.environ.get("DIFFTEST_BIN", os.path.join(REPO, "rust", "target", "debug", "examples", "difftest"))
DATE = "2026-01-01T00:00:00Z"

NAMES = ["a.ts", "b.ts", "src/c.ts", "src/deep/d.ts", "né q.txt", "șt 'u'.md", 'qu"o.txt', "-dash", "sp ace/x y", "README.md", "bin/run.sh"]
TITLES = ["fix the parser", "Fix: the (weird) thing!!", "ștergere rapidă", "", "a" * 70, "docs", "docs", "///", "add login page"]
BODIES = ["x\n", "one\ntwo\nthree\n", "one\nTWO\nthree\nfour\n", "", "no newline", "crlf\r\nline\r\n", "été 日本\n", "".join(f"l{i}\n" for i in range(30)), "".join(f"l{i}\n" if i % 9 else f"L{i}\n" for i in range(30))]


# Fails `status`, or `rev-list --count`, while the flag file is there.
STAND_IN = """#!/bin/sh
for a in "$@"; do
  if [ "$a" = status ] && [ -e "{root}/status-fails" ]; then echo "fatal: timed out" >&2; exit 128; fi
  if [ "$a" = --count ] && [ -e "{root}/count-fails" ]; then echo "fatal: timed out" >&2; exit 128; fi
done
exec "{git}" "$@"
"""

# Texts a history should reach; counted on the original's answers.
REACHED = {
    "tab folder gone": "this tab's worktree is missing",
    "refused outside": "is outside .marvin/worktrees, so MARVIN does not delete it",
    "kept outside": "its checkout is outside .marvin/worktrees",
    "kept behind a link": "is a link, so MARVIN does not delete folders",
    "kept dirty or unknown": "uncommitted or untracked work, or git could not say",
    "kept detached": "its HEAD holds commits that no branch has",
    "drop dirty": "uncommitted or untracked work in its checkout",
    "drop detached": "commits on a detached HEAD that no branch has",
    "miscount": "git could not count",
    "setup left alone": "a link there leaves the worktree",
}


class Side:
    def __init__(self, kind, root):
        self.env = {
            "HOME": os.path.join(root, "home"), "PATH": os.environ["PATH"], "TMPDIR": os.path.join(root, "tmp"),
            "MARVIN_DATA_DIR": os.path.join(root, "data"), "TZ": "UTC", "LANG": "en_US.UTF-8",
            "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": "/dev/null",
            "GIT_AUTHOR_DATE": DATE, "GIT_COMMITTER_DATE": DATE,
            "SIDE": SIDE, "MODULES": MODULES, "NODE_OPTIONS": "--max-old-space-size=3072", "MARVIN_WORKTREE_MIN_FREE_GB": "1",
        }
        argv = ["node", "--import", os.path.join(HERE, "loader.mjs"), os.path.join(HERE, "original.mjs")] if kind == "original" else [PORT_BIN]
        self.kind = kind
        # Only the side under test sees the stand-in; the harness asks the real git.
        shim = os.path.join(root, "shim")
        os.makedirs(shim, exist_ok=True)
        with open(os.path.join(shim, "git"), "w") as f:
            f.write(STAND_IN.format(root=root, git=shutil.which("git")))
        os.chmod(os.path.join(shim, "git"), 0o755)
        child_env = {**self.env, "PATH": shim + os.pathsep + self.env["PATH"]}
        self.child = subprocess.Popen(argv, env=child_env, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.lines = queue.Queue()

        def read():
            for line in iter(self.child.stdout.readline, b""):
                self.lines.put(line)
            self.lines.put(b"")

        threading.Thread(target=read, daemon=True).start()

    def ask(self, request):
        self.child.stdin.write((json.dumps(request) + "\n").encode())
        self.child.stdin.flush()
        deadline = time.monotonic() + 120
        while True:
            try:
                line = self.lines.get(timeout=max(0, deadline - time.monotonic()))
            except queue.Empty:
                self.child.kill()
                return {"unfinished": "no answer"}
            if not line:
                return {"unfinished": "the process ended"}
            if self.kind == "original":
                return json.loads(line)
            if b"\x01" in line:
                return json.loads(line[line.index(b"\x01") + 1:])

    def close(self):
        try:
            self.child.stdin.close()
            self.child.wait(timeout=30)
        except Exception:
            self.child.kill()
            self.child.wait()


class Run:
    """One side of one sequence."""

    def __init__(self, kind, root, seed, steps, now):
        self.root, self.now = root, now
        shutil.rmtree(root, ignore_errors=True)
        self.work = os.path.join(root, "work")
        self.data = os.path.join(root, "data")
        for d in (self.work, self.data, os.path.join(root, "home"), os.path.join(root, "tmp")):
            os.makedirs(d)
        self.r = random.Random(seed)
        self.side = Side(kind, root)
        self.trace = []
        self.sessions = []
        self.tasks = []
        self.turns = []
        self.conversations = {}
        self.turn_no = 0
        self.lines_at = {}
        self.outside = os.path.join(root, "outside")
        os.makedirs(self.outside)
        self.made = 0
        try:
            self.setup()
            self.ask({"op": "register", "dir": self.work})
            for _ in range(steps):
                self.step()
        finally:
            self.side.close()

    # -- the user's side ------------------------------------------------------
    def git(self, *args, cwd=None):
        out = subprocess.run(["git", *args], cwd=cwd or self.work, env=self.side.env, capture_output=True)
        return out.stdout.decode("utf-8", "replace").strip()

    def write(self, base, rel, body):
        path = os.path.join(base, rel)
        try:
            os.makedirs(os.path.dirname(path), exist_ok=True)
            if os.path.islink(path):
                os.unlink(path)
            with open(path, "w", newline="") as f:
                f.write(body)
        except OSError:
            pass

    def setup(self):
        r = self.r
        self.git("init", "-q", "-b", "main")
        self.git("config", "user.email", "t@x")
        self.git("config", "user.name", "t")
        self.write(self.work, ".gitignore", "node_modules/\n.env\n*.local\nbuild/\n")
        for name in r.sample(NAMES, 7) + ["README.md"]:
            self.write(self.work, name, r.choice(BODIES))
        self.git("add", "-A")
        self.git("commit", "-qm", "init")
        if r.random() < 0.6:
            self.write(self.work, "node_modules/p/i.js", "dep\n")
            self.write(self.work, ".env", "S=1\n")
            self.write(self.work, "app.local", "l\n")
        if r.random() < 0.35:
            config = {"symlinkDirectories": r.sample(["node_modules", "missing", "../x", "src"], 2),
                      "copyIgnored": r.sample([".env", "*.local", "README.md", "/build/"], 2),
                      "env": {"PORT": "${MARVIN_PORT_BASE+1}", "PATH": "/x", "N": 5},
                      "sparseExclude": r.choice([[], ["src/deep"], ["../x", "bin"]])}
            self.write(self.work, ".marvin/worktree.json", json.dumps(config))
        if r.random() < 0.2:
            self.write(self.work, ".worktreeinclude", ".env\nbuild/\n")
        if r.random() < 0.3:
            bare = os.path.join(self.root, "remote.git")
            self.git("init", "-q", "--bare", bare)
            self.git("remote", "add", "gitlab", bare)
            self.git("push", "-q", "-u", "gitlab", "main")

    # -- what there is --------------------------------------------------------
    def registry(self):
        try:
            with open(os.path.join(self.work, ".marvin", "worktrees.json")) as f:
                return json.load(f)["worktrees"]
        except (OSError, ValueError, KeyError):
            return []

    def record(self):
        found = self.registry()
        return self.r.choice(found) if found else None

    def meta(self, session, tree):
        path = os.path.join(self.data, "sessions", "p", f"{session}.meta.json")
        os.makedirs(os.path.dirname(path), exist_ok=True)
        if not os.path.exists(path):
            meta = {"version": 1, "marvinSessionId": session, "projectId": "p", "workDir": self.work, "createdAt": DATE, "updatedAt": DATE,
                    "tree": tree, "posture": {"model": "m", "advisorModel": None, "personality": "neutral", "permissionStrategy": "auto", "thinkingMode": "high"}}
            with open(path, "w") as f:
                f.write(json.dumps(meta, separators=(",", ":")) + "\n")

    def line(self, session, value):
        path = os.path.join(self.data, "sessions", "p", f"{session}.jsonl")
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "a") as f:
            f.write(json.dumps({**value, "at": DATE}, separators=(",", ":")) + "\n")

    # -- steps ----------------------------------------------------------------
    def ask(self, request, label=None):
        answer = self.side.ask(request)
        self.trace.append((label or json.loads(json.dumps(request)), answer, self.state()))
        return answer

    def did(self, label):
        self.trace.append((label, None, self.state()))

    def edit(self, base):
        r = self.r
        rel = r.choice(NAMES + ["new/n.txt", ".env", "node_modules/z", "build/o"])
        kind = r.randrange(10)
        path = os.path.join(base, rel)
        try:
            if kind == 0 and os.path.isfile(path):
                os.unlink(path)
            elif kind == 1 and os.path.isfile(path):
                os.makedirs(os.path.join(base, "moved"), exist_ok=True)
                os.rename(path, os.path.join(base, "moved", os.path.basename(rel)))
            elif kind == 2 and os.path.isfile(path):
                os.chmod(path, 0o755)
            else:
                self.write(base, rel, r.choice(BODIES))
        except OSError:
            pass
        return rel

    def work_in(self, base, label):
        r = self.r
        for _ in range(r.randint(1, 3)):
            self.edit(base)
        kind = r.randrange(5)
        if kind < 3:
            self.git("add", "-A", "--", ".", ":!.marvin", cwd=base)
        if kind < 2:
            self.git("commit", "-qm", r.choice(["feat: one", "fix(x): two", "work", "docs: ștergere \"q\"", "chore: " + "long " * 20]) , cwd=base)
        self.did(f"{label} {kind}")

    def user(self):
        r = self.r
        w = self.record()
        kind = r.randrange(9)
        if kind == 0:
            self.work_in(self.work, "main")
        elif kind == 1 and w and w.get("branch"):
            how = r.choice([["merge", "-q", "--no-edit"], ["merge", "-q", "--squash"], ["merge", "-q", "--ff-only"], ["cherry-pick"]])
            self.git(*how, w["branch"])
            if "--squash" in how:
                self.git("commit", "-qm", "squash")
            self.git("merge", "--abort")
            self.git("cherry-pick", "--abort")
            self.did(f"main takes {how[-1]}")
        elif kind == 2 and w and w.get("path", "").startswith(self.work + "/.marvin/worktrees/") and r.random() < 0.4:
            shutil.rmtree(w["path"], ignore_errors=True)
            self.did("a tree folder is deleted")
        elif kind == 3 and w and r.random() < 0.3:
            self.git("branch", "-D", w.get("branch", "none"))
            self.did("a branch is deleted")
        elif kind == 4 and w and os.path.isdir(w.get("path", "")):
            self.git("checkout", "-q", "-b", f"own/{r.randrange(9)}", cwd=w["path"])
            self.did("a tree switches branch")
        elif kind == 5:
            self.git("checkout", "-q", r.choice(["main", "-b", "other"]), *([f"side-{r.randrange(5)}"] if r.random() < 0.3 else []))
            self.did("main switches")
        elif w and os.path.isdir(w.get("path", "")):
            self.work_in(w["path"], "tree")

    def lifecycle(self):
        r = self.r
        w = self.record()
        d = self.work
        kind = r.choice(["tab", "tab", "tab", "task", "close", "close", "reopen", "find", "bind", "finished", "reconcile", "reconcile", "sweep", "merge", "mergeAll",
                         "remove", "discard", "name", "preview", "list", "post", "post", "port", "wip", "own"])
        if kind == "tab":
            session = f"s{r.randrange(5)}"
            self.sessions.append(session)
            title, replace = r.choice(TITLES), r.random() < 0.15
            self.ask({"op": "tab", "dir": d, "session": session, "title": title, "replace": replace})
        elif kind == "task":
            self.ask({"op": "task", "dir": d, "task": r.choice(TITLES)})
        elif kind in ("close", "reopen", "find", "name"):
            self.ask({"op": kind, "dir": d, "session": r.choice(self.sessions or ["s0"])})
        elif kind == "bind" and w:
            task = f"job-{r.randrange(9)}"
            self.tasks.append(task)
            self.ask({"op": "bind", "dir": d, "path": w["path"], "task": task})
        elif kind == "finished":
            self.ask({"op": "finished", "dir": d, "task": r.choice(self.tasks or ["job-0"])})
        elif kind in ("reconcile", "sweep"):
            self.ask({"op": kind, "dir": d, "now": self.now + r.choice([0, 48 * 3600000])})
        elif kind in ("merge", "discard") and w:
            self.ask({"op": kind, "dir": d, "slug": w["slug"]})
        elif kind == "remove" and w:
            self.ask({"op": "remove", "dir": d, "slug": w["slug"], "force": r.random() < 0.3})
        elif kind == "mergeAll":
            self.ask({"op": "mergeAll", "dir": d})
        elif kind == "preview":
            slugs = [x["slug"] for x in self.registry()]
            self.ask({"op": "preview", "dir": d, "slugs": r.choice([None, slugs[:2]]), "includeOpen": r.random() < 0.5})
        elif kind == "list":
            self.ask({"op": "list", "dir": d})
        elif kind == "post":
            slugs = [x["slug"] for x in self.registry()]
            body = {"cwd": d, "action": r.choice(["preview", "sweep", "drop", "merge", "merge-all", "prepare-mr", "prepare-mr", "nothing", None])}
            if w and r.random() < 0.8:
                body["slug"] = w["slug"]
            if body["action"] == "prepare-mr":
                body["slugs"] = r.sample(slugs, min(len(slugs), r.randint(1, 3))) + (["nope"] if r.random() < 0.2 else [])
                body.update(r.choice([{}, {"name": "My MR"}, {"message": "feat: mine"}, {"push": True}, {"push": True, "openMergeRequest": True}, {"target": "main"}, {"target": "-x y"}]))
            self.ask({"op": "post", "body": body})
        elif kind == "port" and w:
            self.ask({"op": "port", "dir": d, "path": w["path"]})
        elif kind == "wip" and w and os.path.isdir(w.get("path", "")):
            self.ask({"op": "wip", "path": w["path"], "slug": w["slug"]})
        elif kind == "own" and w and os.path.isdir(w.get("path", "")):
            self.ask({"op": "own", "path": w["path"], "base": w.get("base", ""), "baseRef": w.get("baseRef", "")})

    def checkpoints(self):
        r = self.r
        session = f"c{r.randrange(2)}"
        query = {"cwd": self.work, "marvinSessionId": session, "projectId": "p"}
        kind = r.choice(["write", "write", "write", "changes", "diff", "resolve", "resolve", "pending", "pending", "turn-ends", "restart"])
        if kind == "pending":
            return self.pending(session, query)
        if kind == "turn-ends":
            self.ask({"op": "live", "session": session, "on": False})
            return self.ask({"op": "turnover", "project": "p", "session": session})
        if kind == "restart":
            if r.random() < 0.5:
                self.side.close()
                self.side = Side(self.side.kind, self.root)
                self.did("the engine restarts")
            return
        if kind == "write":
            rel = r.choice(NAMES + ["new/n.txt"])
            self.ask({"op": "record", "project": "p", "session": session, "cwd": self.work, "turn": "t", "path": os.path.join(self.work, rel)})
            if r.random() < 0.12:
                try:
                    os.unlink(os.path.join(self.work, rel))
                except OSError:
                    pass
            else:
                self.write(self.work, rel, r.choice(BODIES))
            self.did("agent writes")
        elif kind == "changes":
            self.ask({"op": "changes", "query": query})
        else:
            try:
                with open(os.path.join(self.data, "checkpoints", "p", session, "manifest.json")) as f:
                    names = sorted(json.load(f)["files"])
            except (OSError, ValueError, KeyError):
                names = []
            path = r.choice(names + ["nope"])
            if kind == "diff":
                self.ask({"op": "diff", "query": {**query, "path": path}})
            else:
                body = {**query, "action": r.choice(["accept", "reject", "reject", "x"])}
                if r.random() < 0.8:
                    body["path"] = path
                if r.random() < 0.5:
                    body["hunkIndex"] = r.choice([0, 0, 1, 2, -1, 1.5])
                self.ask({"op": "resolve", "body": body})

    def pending(self, session, query):
        """Listings, commits and resolves between a record and its write."""
        r = self.r
        self.made += 1
        rel = r.choice(NAMES + [f"p{self.made}.txt"])
        record = {"op": "record", "project": "p", "session": session, "cwd": self.work, "turn": "t", "path": os.path.join(self.work, rel)}
        live = r.random() < 0.7
        if live:
            self.ask({"op": "live", "session": session, "on": True})
        if r.random() < 0.5:
            self.git("add", "-A", "--", ".", ":!.marvin")
            self.git("commit", "-qm", "before a record")
        self.ask(record)
        for _ in range(r.randint(1, 2)):
            self.ask({"op": "changes", "query": query})
        if r.random() < 0.3:
            body = {**query, "action": r.choice(["accept", "reject"])}
            if r.random() < 0.5:
                body["path"] = rel
            self.ask({"op": "resolve", "body": body})
        if r.random() < 0.7:
            self.write(self.work, rel, r.choice(BODIES))
            self.did("the write arrives")
            if r.random() < 0.4:
                self.git("add", "-A", "--", ".", ":!.marvin")
                self.git("commit", "-qm", "while the turn runs")
                self.ask(record)
                self.ask({"op": "changes", "query": query})
                self.write(self.work, rel, r.choice(BODIES))
                self.did("a second write arrives")
        self.ask({"op": "changes", "query": query})
        if live and r.random() < 0.7:
            self.ask({"op": "live", "session": session, "on": False})
            self.ask({"op": "turnover", "project": "p", "session": session})
            if r.random() < 0.5:
                self.write(self.work, rel, "the user's own\n")
                self.did("the user edits")
                self.ask({"op": "changes", "query": query})

    def resumes(self, session):
        """The conversation a next turn would resume, as a rewind left it."""
        current, before = f"sdk-{session}", {}
        try:
            with open(os.path.join(self.data, "sessions", "p", f"{session}.jsonl")) as f:
                for n, line in enumerate(f):
                    value = json.loads(line)
                    if value["type"] == "turn.rewound":
                        before[value["rewindId"]] = value.get("sdkSessionBefore")
                        current = value.get("sdkSessionId") or f"new-{session}-{n}"
                    elif value["type"].startswith("turn.rewind"):
                        current = before.get(value.get("rewindId")) or current
                    elif value["type"] == "turn.completed":
                        current = value.get("sessionId") or current
        except OSError:
            pass
        return current

    def rewinds(self):
        r = self.r
        session = r.choice(["r0", "r0", "r1"])
        kind = r.choice(["turn", "turn", "turn", "look", "apply", "apply", "undo", "drop"])
        ref = {"project": "p", "session": session, "conversations": self.conversations}
        mine = [t for s, t in self.turns if s == session]
        if kind == "turn":
            self.meta(session, {"mode": "shared"})
            self.turn_no += 1
            turn = f"t{self.turn_no}"
            sdk = self.resumes(session)
            self.line(session, {"type": "turn.user", "message": f"message {turn}"})
            self.line(session, {"type": "turn.started", "marvinSessionId": session, "projectId": "p", "turnId": turn})
            self.ask({"op": "begin", "project": "p", "session": session, "turn": turn, "cwd": self.work})
            for _ in range(r.randint(0, 3)):
                self.edit(self.work)
            self.conversations.setdefault(sdk, []).append(f"uuid-{turn}")
            self.line(session, {"type": "cli.event", "event": {"type": "assistant", "uuid": f"uuid-{turn}", "session_id": sdk, "parent_tool_use_id": None}})
            self.ask({"op": "end", "turn": turn})
            self.line(session, {"type": "turn.completed", "sessionId": sdk})
            self.turns.append((session, turn))
        elif kind in ("look", "apply") and mine:
            turn = r.choice(mine[-4:])
            shown = self.ask({"op": "look", "turn": turn, **ref})
            if kind == "apply":
                token = ((shown.get("ok") or {}).get("files") or {}).get("token", "")
                if r.random() < 0.25:
                    self.edit(self.work)
                self.ask({"op": "apply", "turn": turn, "scope": r.choice(["both", "files", "conversation"]), "expect": token, **ref})
        elif kind == "undo":
            self.ask({"op": "undo", **ref})
        elif kind == "drop" and r.random() < 0.3:
            self.ask({"op": "drop", "project": "p", "session": session})

    # -- what must not be destroyed ---------------------------------------------
    def inside(self):
        base = os.path.join(self.work, ".marvin", "worktrees") + "/"
        found = [x for x in self.registry() if x.get("path", "").startswith(base) and os.path.isdir(x["path"])]
        return self.r.choice(found) if found else None

    def probe(self, w, ops):
        """Asks for the things that remove, about one record."""
        d, r = self.work, self.r
        for op in ops:
            if op in ("reconcile", "sweep"):
                self.ask({"op": op, "dir": d, "now": self.now + 48 * 3600000})
            elif op == "remove":
                self.ask({"op": "remove", "dir": d, "slug": w["slug"], "force": False})
            elif op == "force":
                self.ask({"op": "remove", "dir": d, "slug": w["slug"], "force": True})
            elif op == "drop":
                self.ask({"op": "post", "body": {"cwd": d, "action": "drop", "slug": w["slug"]}})
            elif op in ("discard", "merge"):
                self.ask({"op": op, "dir": d, "slug": w["slug"]})
            elif op == "close" and w.get("sessionId"):
                self.ask({"op": "close", "dir": d, "session": w["sessionId"]})
            elif op == "tab" and w.get("sessionId"):
                self.ask({"op": "tab", "dir": d, "session": w["sessionId"], "title": "again", "replace": r.random() < 0.1})

    def a_tree(self):
        w = self.inside()
        if w is None:
            if self.r.random() < 0.5:
                self.ask({"op": "task", "dir": self.work, "task": self.r.choice(TITLES)})
            else:
                session = f"s{self.r.randrange(5)}"
                self.sessions.append(session)
                self.ask({"op": "tab", "dir": self.work, "session": session, "title": self.r.choice(TITLES), "replace": False})
            w = self.inside()
        return w

    def hazard(self):
        r = self.r
        kind = r.choice(["blind", "miscount", "gone", "detach", "outside", "outside", "link", "dirty", "dirty", "leftover", "setup-link", "tamper", "tamper"])
        if kind == "outside":
            return self.outside_record()
        if kind == "setup-link":
            return self.setup_link()
        if kind == "tamper":
            return self.tamper()
        if kind == "leftover":
            self.made += 1
            self.write(self.work, f".marvin/worktrees/junk{self.made}/file", "x\n")
            self.did("a leftover folder")
            return self.probe({"slug": f"junk{self.made}"}, ["sweep"])
        if kind == "link":
            return self.link()
        w = self.a_tree()
        if w is None:
            return
        if kind in ("blind", "miscount"):
            flag = os.path.join(self.root, "status-fails" if kind == "blind" else "count-fails")
            if kind == "blind" and r.random() < 0.6:
                self.write(w["path"], "unsaved.txt", "u\n")
                self.did("work in a tree")
            if r.random() < 0.6:
                self.probe(w, ["close"])
            open(flag, "w").close()
            self.probe(w, r.sample(["reconcile", "sweep", "remove", "drop", "merge", "tab", "sweep"], 3))
            os.unlink(flag)
        elif kind == "gone":
            shutil.rmtree(w["path"], ignore_errors=True)
            self.did("a tree folder is deleted")
            self.probe(w, r.sample(["tab", "tab", "close", "sweep", "remove", "discard", "reconcile"], 3))
        elif kind == "detach":
            self.git("checkout", "-q", "--detach", cwd=w["path"])
            self.git("commit", "-q", "--allow-empty", "-m", "only on HEAD", cwd=w["path"])
            self.did("a commit on a detached HEAD")
            if r.random() < 0.6:
                self.probe(w, ["close"])
            self.probe(w, r.sample(["remove", "drop", "sweep", "reconcile", "discard"], 2) + ["sweep"])
        else:
            self.write(w["path"], r.choice(["unsaved.txt", "README.md", "a.ts"]), "unsaved\n")
            self.did("work in a tree")
            if r.random() < 0.4:
                self.probe(w, ["close"])
            self.probe(w, [r.choice(["remove", "drop"]), "sweep"] + (["force"] if r.random() < 0.3 else []))

    def outside_record(self):
        r = self.r
        self.made += 1
        name = f"mine{self.made}"
        path = os.path.join(self.outside, name)
        self.git("worktree", "add", "-q", "-b", f"marvin/{name}", path)
        if not os.path.isdir(path):
            return
        if r.random() < 0.3:
            self.write(path, "unsaved.txt", "u\n")
        finished = DATE if r.random() < 0.8 else None
        record = {"slug": name, "path": path, "branch": f"marvin/{name}", "base": self.git("rev-parse", "HEAD"),
                  "createdAt": "1970-01-01T00:00:00.000Z" if r.random() < 0.5 else DATE, "task": "t"}
        if r.random() < 0.6:
            record["kind"] = "session"
        if finished:
            record["finishedAt"] = finished
        self.write(self.work, ".marvin/worktrees.json", json.dumps({"worktrees": self.registry() + [record]}, indent=2) + "\n")
        self.did("a record that points outside")
        self.probe(record, r.sample(["remove", "force", "discard", "sweep", "drop", "reconcile"], 3))

    def link(self):
        marvin = os.path.join(self.work, ".marvin")
        which = self.r.choice([marvin, os.path.join(marvin, "worktrees")])
        away = os.path.join(self.outside, "linked")
        if os.path.exists(away) or os.path.islink(marvin) or not os.path.isdir(which):
            return
        # With no config of its own the port does not write one through a link.
        config = os.path.join(marvin, "worktree.json")
        if not os.path.exists(config):
            self.write(self.work, ".marvin/worktree.json", "{}")
        shutil.move(which, away)
        os.symlink(away, which)
        self.made += 1
        self.write(self.work, f".marvin/worktrees/junk{self.made}/file", "x\n")
        self.did("a linked .marvin")
        w = self.record() or {"slug": "none"}
        self.probe(w, ["sweep"] + self.r.sample(["reconcile", "remove", "drop", "discard", "tab"], 2))

    def setup_link(self):
        link = os.path.join(self.work, "cfg")
        if os.path.lexists(link):
            return
        os.symlink(self.outside, link)
        self.git("add", "cfg")
        self.git("commit", "-qm", "a link")
        os.unlink(link)
        self.write(self.work, "cfg/local.env", "S=1\n")
        self.write(self.work, "cfg/dep/i.js", "dep\n")
        with open(os.path.join(self.work, ".gitignore"), "a") as f:
            f.write("cfg/local.env\ncfg/dep/\n")
        if not os.path.islink(os.path.join(self.work, ".marvin")):
            self.write(self.work, ".marvin/worktree.json", json.dumps({"symlinkDirectories": ["cfg/dep"], "copyIgnored": ["local.env"]}))
        self.did("a committed link where setup would write")
        self.made += 1
        self.ask({"op": "tab", "dir": self.work, "session": f"l{self.made}", "title": "linked cfg", "replace": False})

    def tamper(self):
        r = self.r
        session = f"c{r.randrange(2)}"
        query = {"cwd": self.work, "marvinSessionId": session, "projectId": "p"}
        self.made += 1
        rel = r.choice([f"t{self.made}.txt", f"tamper{self.made}/n.txt"])
        there = r.random() < 0.7
        if there:
            self.write(self.work, rel, "one\ntwo\n")
        self.ask({"op": "record", "project": "p", "session": session, "cwd": self.work, "turn": "t", "path": os.path.join(self.work, rel)})
        path = os.path.join(self.work, rel)
        how = r.choice(["link-out", "dangling", "link-in", "folder-out", "directory", "no-blob", "bytes"])
        # A folder where an added file was: the original claims the reject and
        # forgets the entry, the port refuses (MAP.md).
        how = "bytes" if how == "directory" and not there else how
        try:
            os.makedirs(os.path.dirname(path), exist_ok=True)
            if os.path.lexists(path):
                os.unlink(path)
            if how == "link-out":
                self.write(self.outside, f"theirs{self.made}", "theirs\n")
                os.symlink(os.path.join(self.outside, f"theirs{self.made}"), path)
            elif how == "dangling":
                os.symlink(os.path.join(self.outside, f"nothing{self.made}"), path)
            elif how == "link-in":
                os.symlink(os.path.join(self.work, "README.md"), path)
            elif how == "folder-out" and "/" in rel:
                shutil.rmtree(os.path.dirname(path))
                self.write(self.outside, f"f{self.made}/n.txt", "theirs\n")
                os.symlink(os.path.join(self.outside, f"f{self.made}"), os.path.dirname(path))
            elif how == "directory":
                os.makedirs(path)
            elif how == "bytes":
                with open(path, "wb") as f:
                    f.write(b"caf\xe9\ntwo\n")
            else:
                self.write(self.work, rel, "agent\n")
                if how == "no-blob":
                    shutil.rmtree(os.path.join(self.data, "checkpoints", "p", session, "blobs"), ignore_errors=True)
        except OSError:
            pass
        self.did(f"tampered: {how}")
        self.ask({"op": "changes", "query": query})
        self.ask({"op": "diff", "query": {**query, "path": rel}})
        for action in r.sample(["reject", "reject", "accept"], 2):
            body = {**query, "action": action, "path": rel}
            if r.random() < 0.5:
                body["hunkIndex"] = 0
            self.ask({"op": "resolve", "body": body})

    def step(self):
        part = self.r.random()
        if part < 0.28:
            self.lifecycle()
        elif part < 0.46:
            self.user()
        elif part < 0.60:
            self.checkpoints()
        elif part < 0.76:
            self.rewinds()
        else:
            self.hazard()

    # -- the state ------------------------------------------------------------
    def files(self, top, skip_git=True):
        out = {}
        for base, dirs, names in os.walk(top):
            rel = os.path.relpath(base, top)
            for name in list(dirs):
                if os.path.islink(os.path.join(base, name)):
                    names.append(name)
                    dirs.remove(name)
                elif (skip_git and name == ".git") or name.startswith(".trash-"):
                    dirs.remove(name)
            dirs.sort()
            out[rel + "/"] = "dir"
            for name in sorted(names):
                path = os.path.join(base, name)
                key = os.path.normpath(os.path.join(rel, name))
                if "telemetry" in name or name.startswith("marvin-rewind-index"):
                    continue
                try:
                    if os.path.islink(path):
                        out[key] = "-> " + os.readlink(path)
                    else:
                        with open(path, "rb") as f:
                            out[key] = [oct(os.stat(path).st_mode & 0o777), f.read().decode("utf-8", "replace")]
                except OSError as error:
                    out[key] = f"unreadable {error.errno}"
        return out

    def state(self):
        state = {
            "work": self.files(self.work),
            "data": self.files(self.data),
            "refs": self.git("for-each-ref", "--format=%(refname) %(objectname)"),
            "head": self.git("symbolic-ref", "-q", "HEAD"),
            "worktrees": self.git("worktree", "list", "--porcelain"),
            "exclude": "",
        }
        try:
            with open(os.path.join(self.work, ".git", "info", "exclude")) as f:
                state["exclude"] = f.read()
        except OSError:
            pass
        state["outside"] = self.files(self.outside)
        remote = os.path.join(self.root, "remote.git")
        if os.path.isdir(remote):
            state["remote"] = self.git("for-each-ref", "--format=%(refname) %(objectname)", cwd=remote)
        for w in self.registry():
            if os.path.isdir(w.get("path", "")):
                state["status " + w["slug"]] = self.git("status", "--porcelain", "--untracked-files=all", cwd=w["path"])
        return state


MASKS = [
    (re.compile(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?(Z|[+-]\d{2}:\d{2})"), "<at>"),
    (re.compile(r"\d{8}T\d{6}Z"), "<stamp>"),
    (re.compile(r"(?<![0-9a-f])1[789]\d{11}(?![0-9a-f])"), "<ms>"),
    (re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}"), "<uuid>"),
]


def masked(value):
    text = json.dumps(value, ensure_ascii=False)
    for pattern, name in MASKS:
        text = pattern.sub(name, text)
    return text


# Rejecting onto a folder: the original throws EISDIR (the server's bare 500),
# the port answers that the change was not rejected. Neither writes anything.
def both_refuse_a_folder(a, b):
    return isinstance(a, dict) and str(a.get("error", "")).startswith("EISDIR") and (b or {}).get("ok", {}).get("status", 0) >= 400


def differs(a, b, path=""):
    if path.endswith("state.refs"):
        # Refs named by random ids sort differently on the two sides.
        a, b = sorted(masked(a)[1:-1].split("\\n")), sorted(masked(b)[1:-1].split("\\n"))
    if isinstance(a, dict) and isinstance(b, dict):
        for key in list(a) + [k for k in b if k not in a]:
            found = differs(a.get(key, "<absent>"), b.get(key, "<absent>"), f"{path}.{key}")
            if found:
                return found
        return None
    x, y = masked(a), masked(b)
    if x != y:
        at = next((i for i, (p, q) in enumerate(zip(x, y)) if p != q), min(len(x), len(y)))
        start = max(0, at - 300)
        return f"{path} at {at}\n    original: {x[start:at + 400]}\n    port:     {y[start:at + 400]}"
    return None


def sequence(work, seed, steps):
    root = os.path.join(work, f"seed-{seed}")
    now = int(time.time() * 1000)
    original = Run("original", root, seed, steps, now).trace
    port = Run("port", root, seed, steps, now).trace
    shutil.rmtree(root, ignore_errors=True)
    reached = {}
    for _, answer, _ in original:
        said = json.dumps(answer, ensure_ascii=False)
        for name, part in REACHED.items():
            if part in said:
                reached[name] = reached.get(name, 0) + 1
    ops = {}
    for i, ((label, answer, state), (label2, answer2, state2)) in enumerate(zip(original, port)):
        name = label["op"] if isinstance(label, dict) else "user"
        ops[name] = ops.get(name, 0) + 1
        if both_refuse_a_folder(answer, answer2):
            reached["folder in the way (known)"] = reached.get("folder in the way (known)", 0) + 1
            answer2 = answer
        found = differs(label, label2, "request") or differs(answer, answer2, "answer") or differs(state, state2, "state")
        if not found and isinstance(answer, dict) and "unfinished" in answer:
            found = "unfinished"
        if found:
            return ops, reached, f"seed {seed} step {i}: {json.dumps(label, ensure_ascii=False)[:400]}\n  {found}"
    if len(original) != len(port):
        return ops, reached, f"seed {seed}: {len(original)} steps against {len(port)}"
    return ops, reached, None


def main():
    work = os.path.abspath(sys.argv[1])
    seeds, steps, first, side = [int(sys.argv[i]) if len(sys.argv) > i else d for i, d in ((2, 10), (3, 60), (4, 0), (5, 2))]
    total, seen, failed = {}, {}, []
    with ThreadPoolExecutor(side) as pool:
        for ops, reached, found in pool.map(lambda s: sequence(work, s, steps), range(first, first + seeds)):
            for name, count in ops.items():
                total[name] = total.get(name, 0) + count
            for name, count in reached.items():
                seen[name] = seen.get(name, 0) + count
            if found:
                failed.append(found)
                print(found, flush=True)
    print("compared:", ", ".join(f"{k} {v}" for k, v in sorted(total.items())))
    print("reached:", ", ".join(f"{k} {seen.get(k, 0)}" for k in [*REACHED, "folder in the way (known)"]))
    print(f"sequences {seeds}, differing {len(failed)}, steps compared {sum(total.values())}")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()

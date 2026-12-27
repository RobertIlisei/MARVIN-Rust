#!/usr/bin/env python3
"""Drives the original and the port with the same generated ops and compares
answers, started turns and the files left behind.

usage: drive.py <sidecar> <port binary> <work folder> [seeds] [steps]

The sidecar needs its node_modules installed. Every run gets a new folder
under <work folder>; nothing is deleted. Neither side gates a job's command
(the runner does that), so a command listed here really runs: keep each one
harmless anywhere.

sessions/resume and sessions/sync are never called: the original starts a
real turn from them."""

import json
import os
import random
import re
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
SIDE, PORT, WORK = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2]), os.path.realpath(sys.argv[3])
SEEDS = int(sys.argv[4]) if len(sys.argv) > 4 else 6
STEPS = int(sys.argv[5]) if len(sys.argv) > 5 else 60
PROJECT = "proj"
SESSIONS = ["sa", "sb", "sc"]

# Output, exit codes and waiting; nothing that changes anything.
COMMANDS = [
    "echo out",
    "printf 'a\\nb'; exit 3",
    "sleep 0.2; echo done",
    "echo err >&2",
    "sleep 5",
    "printf '\\360\\237\\230\\200%.0s' $(seq 1 3000)",
]


def git(cwd, *args):
    subprocess.run(["git", "-c", "user.email=t@x", "-c", "user.name=t", *args], cwd=cwd, check=True, capture_output=True)


def prepare(root):
    repo = f"{root}/repo"
    os.makedirs(repo)
    os.makedirs(f"{root}/home")
    os.makedirs(f"{root}/data/sessions/{PROJECT}")
    with open(f"{repo}/README.md", "w") as f:
        f.write("hi\n")
    git(repo, "init", "-q", "-b", "main")
    git(repo, "config", "user.email", "t@x")
    git(repo, "config", "user.name", "t")
    git(repo, "add", ".")
    git(repo, "commit", "-qm", "init")
    with open(f"{root}/data/projects.json", "w") as f:
        json.dump({"projects": [{"id": PROJECT, "name": "p", "workDir": repo}]}, f)


def meta(session):
    record = {
        "version": 1, "marvinSessionId": session, "projectId": PROJECT, "workDir": "<ROOT>/repo",
        "tree": {"mode": "shared"},
        "posture": {"model": "claude-sonnet-5", "advisorModel": None, "personality": "ultron",
                    "permissionStrategy": "auto", "thinkingMode": "high"},
        "createdAt": "2027-01-01T00:00:00.000Z", "updatedAt": "2027-01-01T00:00:00.000Z",
    }
    return {"op": "write", "path": f"data/sessions/{PROJECT}/{session}.meta.json", "content": json.dumps(record)}


def ctx(rng, session):
    return {
        "marvinSessionId": session, "projectId": PROJECT, "cwd": "<ROOT>/repo", "workDir": "<ROOT>/repo",
        "model": "claude-sonnet-5", "advisorModel": None, "personality": "ultron",
        "permissionStrategy": rng.choice(["auto", "gated"]), "thinkingMode": "high",
        "depth": rng.choice([0, 0, 0, 1, 23, 24, 100]),
    }


def http(method, route, query=None, body=None, token=None):
    op = {"op": "http", "method": method, "route": route}
    if query is not None:
        op["query"] = query
    if body is not None:
        op["body"] = body if isinstance(body, str) else json.dumps(body)
    if token is not None:
        op["token"] = token
    return op


def tool(rng, session, name, args):
    return {"op": "tool", "ctx": ctx(rng, session), "name": name, "args": args}


def project_query(rng, session):
    return rng.choice([{"projectId": PROJECT}, {"projectId": PROJECT, "sessionId": session},
                       {}, {"projectId": "other"}, {"projectId": "../x"}])


def wakeup_op(rng):
    s = rng.choice(SESSIONS)
    kind = rng.randrange(12)
    if kind < 3:
        args = {"delaySeconds": rng.choice([59, 60, 60, 90, 300, 3600, 86400, 86401, 60.5, "90"]),
                "reason": rng.choice(["check CI", "", "r" * 300, "na\u00efve \U0001F600"]),
                "prompt": rng.choice(["look again", "", "p\nq", "x" * 9000])}
        if rng.random() < 0.3:
            args["effort"] = rng.choice(["low", "max", "none"])
        if rng.random() < 0.1:
            del args[rng.choice(["delaySeconds", "reason", "prompt"])]
        return tool(rng, s, "schedule_wakeup", args)
    if kind == 3:
        return tool(rng, s, "list_wakeups", {})
    if kind == 4:
        return tool(rng, s, "cancel_wakeup", {"id": rng.choice(["$ID", "$ID", "nope", ""])})
    if kind == 5:
        return {"op": "busy", "session": s, "project": PROJECT, "on": rng.random() < 0.5}
    if kind < 9:
        return {"op": "advance", "ms": rng.choice([1000, 30_000, 60_000, 120_000, 600_000, 3_600_000, 90_000_000])}
    if kind == 9:
        return http("GET", "wakeups", project_query(rng, s))
    if kind == 10:
        q = project_query(rng, s)
        q["id"] = rng.choice(["$ID", "$ID", "nope"])
        return http("DELETE", "wakeups", q)
    text = rng.choice(["main moved", "", "a" * 3000, "key sk-ant-api03-" + "A" * 40, "x\u0007y", 7])
    body = {"projectId": rng.choice([PROJECT, PROJECT, "other"]), "text": text}
    if rng.random() < 0.3:
        body["ttlHours"] = rng.choice([1, 0, 169, "2", -1])
    if rng.random() < 0.8:
        return http("POST", "notices", body=rng.choice([body, body, "{", "[]"]), token=rng.choice([True, True, "bad", None]))
    return http("DELETE", "notices", {"projectId": PROJECT, "id": rng.choice(["$ID", "nope"])}, token=True)


def tab_op(rng):
    s = rng.choice(SESSIONS + ["ghost"])
    kind = rng.randrange(17)
    if kind == 0:
        posture = {}
        for key, values in [("permissionStrategy", ["auto", "gated", "full", "nope"]), ("mode", ["agent", "plan", "ask", 1]),
                            ("thinkingMode", ["low", "high", "max", ""]), ("model", ["claude-sonnet-5", "claude-opus-4-8", ""])]:
            if rng.random() < 0.4:
                posture[key] = rng.choice(values)
        body = {"projectId": PROJECT, "marvinSessionId": s, "posture": rng.choice([posture, posture, posture, {}, "x"])}
        if rng.random() < 0.4:
            body["actor"] = rng.choice(["user", "supervisor", "supervisor", "other"])
        return http("PUT", "sessions/posture", body=rng.choice([body, body, body, body, "x"]), token=rng.choice([True, True, "bad", None]))
    if kind == 1:
        return http("POST", "sessions/attention", body=rng.choice([{"projectId": PROJECT, "marvinSessionId": s}] * 4 + [{}, "{"]))
    if kind == 2:
        body = {"projectId": PROJECT, "sessionId": s}
        if rng.random() < 0.6:
            body["title"] = rng.choice(["a title", "", "  spaced  ", "t" * 500, 3])
        if rng.random() < 0.3:
            body["reopen"] = True
        if rng.random() < 0.4:
            body["tree"] = rng.choice(["worktree", "worktree", "shared", "shared", "", None, "bogus", {"mode": "x"}])
        if rng.random() < 0.3:
            body["worktreeAction"] = rng.choice(["keep", "merge", "discard", "nope"])
        if rng.random() < 0.3:
            body["lane"] = rng.choice(["docs/**", ["a/**", "b"], [], None, "/abs", "../up"])
        return http("PUT", "sessions/meta", body=body)
    if kind == 3:
        body = {"projectId": PROJECT, "marvinSessionId": s,
                "worktree": rng.choice(["keep", "merge", "discard", "discard", None, "nope"])}
        if rng.random() < 0.5:
            body["commitFirst"] = True
        return http("POST", "sessions/close", body=body)
    if kind == 4:
        return http("GET", "sessions/interrupted", project_query(rng, s))
    if kind == 5:
        return http("GET", "session/stop-all", {"projectId": PROJECT, "marvinSessionId": s})
    if kind == 6:
        return http("POST", "session/stop-all", body={"projectId": PROJECT, "marvinSessionId": s})
    if kind in (7, 8):
        ids = ",".join(rng.sample(SESSIONS + ["ghost"], 2))
        return http("GET", "sessions/watch", {"projectId": PROJECT, "ids": ids, "fresh": "1"})
    if kind == 9:
        steps = [{"text": "one", "status": rng.choice(["pending", "completed"])}]
        return http("PUT", "sessions/plans", {"projectId": PROJECT, "sessionId": s},
                    body=rng.choice([{"plans": [{"id": "p", "steps": steps}], "activePlanId": "p"}, {"plans": 1}, "{"]))
    if kind == 10:
        if rng.random() < 0.5:
            return http("GET", "audit/auto", rng.choice([{}, {"cwd": "<ROOT>/repo"}, {"cwd": "<ROOT>/repo", "limit": "2"}, {"cwd": "relative"}]))
        return http("GET", "backlog/counts", rng.choice([{}, {"workDir": "<ROOT>/repo"}, {"workDir": "<ROOT>"}, {"workDir": "x"}]))
    if kind == 11:
        return tool(rng, s, "schedule_wakeup", {"delaySeconds": 3600, "reason": "later", "prompt": "look"})
    if kind == 12:
        # Work in a tab's tree, committed or not.
        return {"op": "work", "session": s, "commit": rng.random() < 0.5}
    if kind == 13:
        return tool(rng, s, "run_background_job", {"command": rng.choice(COMMANDS), "reason": rng.choice(["why", ""])})
    if kind == 14:
        return rng.choice([tool(rng, s, "list_background_jobs", {}), tool(rng, s, "cancel_background_job", {"id": "$JOB"}),
                           http("GET", "background-jobs", project_query(rng, s)),
                           http("DELETE", "background-jobs", {"projectId": PROJECT, "id": "$JOB"})])
    if kind == 15:
        return tool(rng, s, rng.choice(["worktree_list", "worktree_status"]), {})
    return {"op": "advance", "ms": rng.choice([100, 400])}


class Side:
    def __init__(self, name, root, fake):
        self.root, self.fake = root, fake
        env = {k: v for k, v in os.environ.items() if not k.startswith(("MARVIN_", "CLAUDE", "ANTHROPIC_"))}
        env.update(ROOT=root, CLOCK="fake" if fake else "real", SIDE=SIDE, MODULES=SIDE, HOME=f"{root}/home",
                   MARVIN_DATA_DIR=f"{root}/data", MARVIN_PORT="3999", PORT="3999",
                   NODE_OPTIONS="--max-old-space-size=3072", TZ="UTC", GIT_CONFIG_GLOBAL="/dev/null")
        command = ([PORT] if name == "port" else ["node", "--import", f"{HERE}/loader.mjs", f"{HERE}/original.mjs"])
        self.log = open(f"{root}.log", "w")
        self.p = subprocess.Popen(command, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.log,
                                  text=True, cwd=f"{root}/repo")
        self.names = {}
        self.wakeups, self.jobs, self.fired = [], [], []

    def clean(self, text):
        text = text.replace(self.root, "<ROOT>")
        text = re.sub(r"\bn-[0-9a-f]{12}\b", "<notice>", text)
        text = re.sub(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}",
                      lambda m: self.names.setdefault(m[0], f"<id{len(self.names)}>"), text)
        if not self.fake:
            text = re.sub(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?Z", "<time>", text)
            text = re.sub(r"\b1[78]\d{11}\b", "<ms>", text)
            text = re.sub(r"\b[0-9a-f]{40}\b", "<sha>", text)
            text = re.sub(r"\bpid \d+", "pid <n>", text)
            text = re.sub(r"\bvs [0-9a-f]{7}\b", "vs <sha>", text)
            text = re.sub(r'((?:pid|durationMs|ageMs)\\*"?:\s*)\d+', r"\1<n>", text)
        return text

    def send(self, op):
        op = json.loads(json.dumps(op))
        pick = {"$ID": self.wakeups, "$JOB": self.jobs}
        for where in (op.get("args"), op.get("query")):
            if isinstance(where, dict) and where.get("id") in pick:
                known = pick[where["id"]]
                where["id"] = known[op["pick"] % len(known)] if known else "nope"
        if op["op"] == "work":
            tree = self.tree(op["session"])
            if not tree:
                return "no tree"
            with open(f"{tree}/w-{op['session']}.txt", "a") as f:
                f.write("x\n")
            if op["commit"]:
                git(tree, "add", "-A")
                git(tree, "commit", "-qm", "work")
            return "worked"
        self.p.stdin.write(json.dumps(op) + "\n")
        self.p.stdin.flush()
        # Telemetry goes to the same pipe.
        line = " "
        while not line.startswith("{"):
            line = self.p.stdout.readline()
            if not line:
                raise RuntimeError(f"{self.root} ended; see {self.root}.log")
        answer = json.loads(line)["result"]
        said = answer.get("text", "") if isinstance(answer, dict) else ""
        if op.get("name") == "schedule_wakeup":
            self.wakeups += re.findall(r"\(id ([0-9a-f-]{36})", said)
        if op.get("name") == "run_background_job":
            self.jobs += re.findall(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}", said)[:1]
        out = json.loads(line)
        if not self.fake:
            self.fired += [self.clean(json.dumps(r, sort_keys=True)) for r in out.pop("fired")]
        return self.clean(json.dumps(out))

    def tree(self, session):
        try:
            with open(f"{self.root}/data/sessions/{PROJECT}/{session}.meta.json") as f:
                tree = json.load(f)["tree"]
        except (OSError, ValueError, KeyError):
            return None
        path = tree.get("path", "")
        inside = os.path.realpath(path).startswith(f"{self.root}/repo/")
        return path if tree.get("mode") == "worktree" and inside and os.path.isdir(path) else None

    def files(self):
        out = {}
        for folder, _, names in os.walk(f"{self.root}/data"):
            for name in names:
                path = os.path.join(folder, name)
                rel = os.path.relpath(path, self.root)
                if rel.endswith(("/token", ".log")):
                    continue
                with open(path, errors="replace") as f:
                    out[self.clean(rel)] = self.clean(f.read())
        repo = f"{self.root}/repo"
        for name in ["worktrees.json", "backlog.md"]:
            if os.path.isfile(f"{repo}/.marvin/{name}"):
                with open(f"{repo}/.marvin/{name}") as f:
                    out[f"repo {name}"] = self.clean(f.read())
        for label, args in [("branches", ["branch", "--format=%(refname:short)"]),
                            ("log", ["log", "--all", "--format=%s"]),
                            ("worktrees", ["worktree", "list", "--porcelain"]),
                            ("status", ["status", "--porcelain"])]:
            done = subprocess.run(["git", *args], cwd=repo, capture_output=True, text=True)
            out[f"git {label}"] = re.sub(r"\b[0-9a-f]{40}\b", "<sha>", self.clean(done.stdout))
        out["git log"] = "\n".join(sorted(out["git log"].split("\n")))
        return out

    def close(self):
        try:
            self.p.stdin.close()
            self.p.wait(timeout=30)
        except subprocess.TimeoutExpired:
            self.p.kill()
        self.log.close()


def run(kind, seed):
    rng = random.Random(f"{kind}{seed}")
    fake = kind == "wakeups"
    sides = []
    for name in ("original", "port"):
        root = tempfile.mkdtemp(prefix=f"{kind}-{seed}-{name}-", dir=WORK)
        prepare(root)
        sides.append(Side(name, root, fake))
    ops = [meta(s) for s in SESSIONS] + [{"op": "boot"}]
    if not fake:
        ops.append(http("PUT", "sessions/meta", body={"projectId": PROJECT, "sessionId": "sb", "tree": "worktree"}))
    ops += [(wakeup_op if fake else tab_op)(rng) for _ in range(STEPS)]
    if not fake:
        ops += [http("POST", "session/stop-all", body={"projectId": PROJECT, "marvinSessionId": s}) for s in SESSIONS]
        ops.append({"op": "jobs-done"})
    for op in ops:
        op["pick"] = rng.randrange(1000)
    differences = []
    try:
        for i, op in enumerate(ops):
            a, b = (side.send(op) for side in sides)
            if op.get("route") == "sessions/close":
                # The sweep runs behind the answer, on both sides.
                time.sleep(1.5)
            if a != b:
                differences.append((i, op, a, b))
                if len(differences) >= 5:
                    break
        a, b = (sorted(side.fired) for side in sides)
        if a != b:
            only = [x for x in a if x not in b], [x for x in b if x not in a]
            differences.append(("fired", len(a), only[0][:2], only[1][:2]))
        a, b = (side.files() for side in sides)
        for key in sorted(set(a) | set(b)):
            if a.get(key) != b.get(key):
                differences.append(("file", key, a.get(key), b.get(key)))
    finally:
        for side in sides:
            side.close()
    return len(ops), differences


total = failed = 0
for kind in ("wakeups", "tabs"):
    for seed in range(SEEDS):
        count, differences = run(kind, seed)
        total += count
        failed += bool(differences)
        print(f"{kind} seed {seed}: {count} ops, {len(differences)} differences", flush=True)
        for where, op, a, b in differences[:4]:
            print(f"  at {where}: {json.dumps(op)[:300]}\n    original: {str(a)[:600]}\n    port:     {str(b)[:600]}")
print(f"{total} ops, {failed} of {2 * SEEDS} runs differ")

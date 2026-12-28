#!/usr/bin/env python3
"""A data folder made by one engine, opened by the other, and back.

    python3 rust/bench/takeover.py make|take|boot|back|fields [all]

`make` has the original (the fixture `marvin-bench prepare` leaves under
`MARVIN_BENCH_ROOT`) build an invented data folder: two projects, open, closed
and worktree tabs, a plan, a waiting and a due wakeup, a running job, an open
card, a turn cut off, a queued message, a practice rule and a supervisor.
The other steps each start from a copy of that state: `take` compares what both
engines answer about it, `boot` names what each starts on its own, `back` hands
it over Rust then original, `fields` shows which unknown fields each keeps.
"""

import hashlib, json, os, re, shutil, subprocess, sys, threading, time, urllib.parse, http.client

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import load

FIXTURE = load.FIXTURE
ROOT = f"{os.path.realpath(FIXTURE)}/takeover"
SAVED = f"{ROOT}.saved"
PROJECTS = ("alpha", "beta")
VERDICT = """## Verdict
go-with-caveats

```marvin-verdict
verdict: go-with-caveats
caveats:
- Cover the invented parser with a test before it lands.
```
"""
SID = {n: f"aaaaaaaa-0000-4000-8000-{n:012d}" for n in range(1, 16)}


def say(*steps):
    return list(steps)


def script(name, match, *steps):
    return {"name": name, "match": match, "steps": list(steps)}


def done(text):
    return [{"say": text}, {"result": {}}]


def tool(_tool, _id, /, **input):
    return {"tool": _tool, "id": _id, "input": input}


def supervise(verb, _id, /, **input):
    """One of the supervisor's verbs, said to come from the in-process server."""
    return {**tool(f"mcp__marvin-supervise__{verb}", _id, **input), "mcp_server": {"name": "marvin-supervise", "source": "sdk"}}


def control(_tool, _id, /, **input):
    return tool(f"mcp__marvin-control__{_tool}", _id, **input)


SCRIPTS = [
    # First: the stand-in takes the last script that matches.
    script("any", "", *done("Invented answer.")),
    script("remember", "Keep these notes",
           tool("mcp__marvin-memory__remember", "m1", name="invented-fact", hook="An invented fact", body="The invented service listens on a socket."),
           tool("mcp__marvin-backlog__backlog_add", "b1", title="Invented follow-up", body="Tidy the invented module.", severity="low"),
           *done("Kept.")),
    script("plan", "Plan this",
           tool("TodoWrite", "t1", todos=[{"content": "[1] one", "status": "completed", "activeForm": "one"},
                                           {"content": "[2] two", "status": "pending", "activeForm": "two"}]),
           *done("One done.")),
    script("later", "Remind yourself",
           control("schedule_wakeup", "w1", delaySeconds=3600, reason="invented", prompt="look again later"), *done("Scheduled.")),
    script("soon", "Remind me soon",
           control("schedule_wakeup", "w2", delaySeconds=60, reason="invented soon", prompt="look again soon"), *done("Scheduled.")),
    script("job", "Start the long job",
           control("run_background_job", "j1", command="sleep 297", label="invented job", reason="invented"), *done("Started.")),
    script("write", "Write a file", tool("Write", "f1", file_path="$CWD/made.txt", content="made\n"), *done("Written.")),
    script("advise", "Ask the advisor",
           {**tool("Agent", "a1", subagent_type="advisor", description="advisor: invented", prompt="Is it sound?", run_in_background=False), "output": VERDICT},
           *done("Advised.")),
    script("loud", "Print a lot", tool("Bash", "l1", command="seq 1 3000"), *done("Printed.")),
    script("card", "Ask before writing", tool("Write", "f2", file_path="$CWD/card.txt", content="x\n"), *done("Asked.")),
    script("cut", "Take your time", {"say": "Working."}, {"hang": True}),
    script("wake", "The user wrote to you",
           supervise("follow", "s1", marvinSessionId="aaaaaaaa-0000-4000-8000-000000000007", until="scope-met", grounds=[{"kind": "message", "ref": "$MESSAGE#An invented question"}]),
           supervise("send", "s2", marvinSessionId="aaaaaaaa-0000-4000-8000-000000000007", message="Invented nudge: carry on.", kind="nudge",
                     grounds=[{"kind": "message", "ref": "$MESSAGE#An invented question"}]),
           *done("Seen.")),
    script("machine", "look again soon", tool("Write", "f3", file_path="$CWD/woke.txt", content="x\n"), {"say": "Woke."}, {"hang": True}),
]


class Engine:
    def __init__(self, kind):
        self.kind = kind
        self.child, self.port = load.start(kind, ROOT)
        self.threads = []

    def request(self, method, path, body=None, timeout=60):
        c = http.client.HTTPConnection("127.0.0.1", self.port, timeout=timeout)
        headers = {"x-marvin-client": "1", "content-type": "application/json"}
        if self.token():
            headers["x-marvin-supervisor-token"] = self.token()
        c.request(method, path, None if body is None else json.dumps(body), headers)
        r = c.getresponse()
        text = r.read().decode("utf-8", "replace")
        c.close()
        try:
            return r.status, json.loads(text)
        except ValueError:
            return r.status, text

    def token(self):
        try:
            with open(f"{ROOT}/data/supervisor/token") as f:
                return f.read().strip()
        except OSError:
            return ""

    def chat(self, sid, message, project="alpha", wait=True, **extra):
        body = {"message": message, "cwd": f"{ROOT}/{project}", "projectId": project, "marvinSessionId": sid,
                "model": "claude-opus-5", "permissionStrategy": "auto", "tree": "shared", **extra}
        out = []

        def run():
            try:
                out.append(self.request("POST", "/api/chat", body, timeout=200))
            except (OSError, http.client.HTTPException) as error:
                out.append(("broken", type(error).__name__))

        t = threading.Thread(target=run, daemon=True)
        t.start()
        self.threads.append(t)
        if wait:
            t.join(90)
            assert not t.is_alive(), f"{self.kind}: the turn for {message!r} does not end"
            status, text = out[0]
            assert status == 200 and "turn.error" not in str(text), f"{self.kind}: {message!r}: {status} {str(text)[-600:]}"
        return out

    def transcript_holds(self, sid, needle, project="alpha", seconds=90):
        path = f"{ROOT}/data/sessions/{project}/{sid}.jsonl"
        until = time.time() + seconds
        while time.time() < until:
            if os.path.exists(path) and needle in open(path).read():
                return
            time.sleep(0.2)
        raise AssertionError(f"{self.kind}: {sid[-2:]} never held {needle!r}")

    def stop(self):
        load.stop(self.child)
        end_jobs()


def end_jobs():
    """Ends what a test job or stand-in left running, by PID."""
    rows = subprocess.run(["ps", "-axo", "pid=,command="], capture_output=True, text=True).stdout.splitlines()
    for row in rows:
        pid, _, command = row.strip().partition(" ")
        if command.strip() == "sleep 297":
            try:
                os.kill(int(pid), 9)
            except OSError:
                pass


def git(cwd, *args):
    env = {"PATH": "/usr/bin:/bin", "HOME": f"{ROOT}/home", "GIT_CONFIG_NOSYSTEM": "1"}
    subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@example.invalid", *args],
                   cwd=cwd, env=env, check=True, stdout=subprocess.DEVNULL)


def world():
    shutil.rmtree(ROOT, ignore_errors=True)
    for d in ("home", "data", "log"):
        os.makedirs(f"{ROOT}/{d}")
    projects = []
    for name in PROJECTS:
        os.makedirs(f"{ROOT}/{name}/src")
        with open(f"{ROOT}/{name}/src/one.ts", "w") as f:
            f.write("export const one = 1;\n")
        with open(f"{ROOT}/{name}/.gitignore", "w") as f:
            f.write(".marvin/\n")
        git(f"{ROOT}/{name}", "init", "-q", "-b", "main")
        git(f"{ROOT}/{name}", "add", "-A")
        git(f"{ROOT}/{name}", "commit", "-qm", "first")
        projects.append({"id": name, "name": name, "workDir": f"{ROOT}/{name}",
                         "createdAt": "2026-01-05T10:00:00.000Z", "lastUsedAt": None})
    with open(f"{ROOT}/home/.gitconfig", "w") as f:
        f.write("[user]\n\tname = t\n\temail = t@example.invalid\n")
    with open(f"{ROOT}/data/projects.json", "w") as f:
        json.dump({"projects": projects}, f)
    with open(f"{ROOT}/script.json", "w") as f:
        json.dump({"scripts": SCRIPTS}, f)


def expect(answer, what):
    status, body = answer
    assert status == 200, f"{what}: {status} {str(body)[:300]}"
    return body


def make():
    world()
    e = Engine("original")
    try:
        e.chat(SID[1], "First message of an open tab")
        e.chat(SID[1], "Second message, resumed by the program's session id")
        e.chat(SID[2], "Write a file in your own tree", tree="worktree")
        e.chat(SID[3], "A tab that will be closed")
        expect(e.request("POST", "/api/sessions/close", {"projectId": "alpha", "marvinSessionId": SID[3], "worktree": "keep"}), "close")
        e.chat(SID[4], "Plan this.\n\nSteps:\n1. one\n2. two\n")
        e.chat(SID[5], "Keep these notes")
        e.chat(SID[6], "Remind yourself")
        e.chat(SID[7], "A tab in the second project", project="beta")
        e.chat(SID[8], "Write a file with a worktree in the second project", project="beta", tree="worktree")
        expect(e.request("POST", "/api/practice/rules", {"projectId": "alpha", "create": {"skills": ["invented-skill"], "tier": "nudge"}}), "rule")
        expect(e.request("POST", "/api/supervisor", {"projectId": "beta", "action": "start", "charter": "Watch the invented project.",
                                                     "capUsd": 2, "delegations": [{"sessionId": SID[7], "level": "answer-questions"}]}), "supervisor")
        e.chat(SID[14], "Print a lot of lines")
        e.request("POST", "/api/practice/run", {"projectId": "alpha", "force": True})
        e.request("POST", "/api/audit", {"projectId": "alpha", "workDir": f"{ROOT}/alpha", "sessionId": SID[1]})
        status, answer = e.request("POST", "/api/supervisor/merge", {"projectId": "beta", "action": "propose", "target": "main", "gate": "true"})
        print("merge propose", status, str(answer)[:120])
        status, answer = e.request("POST", "/api/supervisor/inbox", {"projectId": "beta", "id": answer.get("itemId"), "actionId": "approve"})
        print("merge approve", status, str(answer)[:120])
        # A plugin from a local repository, so that where it came from is kept.
        plugin = f"{ROOT}/pluginrepo"
        os.makedirs(f"{plugin}/.claude-plugin")
        with open(f"{plugin}/.claude-plugin/plugin.json", "w") as f:
            json.dump({"name": "invented-plugin", "version": "1.0.0", "description": "Invented."}, f)
        for command in (["init", "-q"], ["add", "-A"], ["-c", "user.name=a", "-c", "user.email=a@example.invalid", "commit", "-qm", "one"]):
            subprocess.run(["git", "-C", plugin, *command], check=True)
        status, answer = e.request("POST", "/api/plugins/install", {"url": plugin})
        print("plugin install", status, str(answer)[:200])
        # The backlog refuses the advisor's caveat, which then goes to its own file.
        os.makedirs(f"{ROOT}/beta/.marvin", exist_ok=True)
        open(f"{ROOT}/beta/.marvin/backlog", "w").close()
        e.chat(SID[15], "Ask the advisor about the parser", project="beta")
        time.sleep(1)
        print("advisor caveats written:", os.path.exists(f"{ROOT}/beta/.marvin/advisor-caveats.md"))
        e.request("PATCH", "/api/models/roles", {"role": "scout", "model": "claude-haiku-5"})
        e.request("PATCH", "/api/models/roles", {"role": "supervisor", "effort": "low"})
        e.chat(SID[9], "Start the long job")
        e.chat(SID[10], "Remind me soon")
        print("waiting for the wakeup that fires in 60 s", flush=True)
        e.transcript_holds(SID[10], "Woke.")
        e.chat(SID[10], "A message that has to queue behind the machine turn", wait=False)
        e.chat(SID[11], "Ask before writing", permissionStrategy="gated", wait=False)
        e.transcript_holds(SID[11], "confirm.request")
        e.chat(SID[12], "Take your time", wait=False)
        e.transcript_holds(SID[12], "Working.")
        expect(e.request("POST", "/api/supervisor/message", {"projectId": "beta", "text": "An invented question for the supervisor."}), "message")
        until = time.time() + 60
        while time.time() < until and not os.path.exists(f"{ROOT}/data/supervisor/beta/follows.jsonl"):
            time.sleep(0.5)
        print("follows written:", os.path.exists(f"{ROOT}/data/supervisor/beta/follows.jsonl"))
        time.sleep(3)
    finally:
        e.stop()
    for root, _, files in os.walk(f"{ROOT}/data"):
        for name in files:
            if name.endswith(".pending.json"):
                print("queued:", name)
    shutil.rmtree(SAVED, ignore_errors=True)
    subprocess.run(["cp", "-Rcp", ROOT, SAVED], check=True)
    print("made", len(tree()), "files")


def restore():
    end_jobs()
    shutil.rmtree(ROOT, ignore_errors=True)
    subprocess.run(["cp", "-Rcp", SAVED, ROOT], check=True)


def tree():
    """Every file of the data folder and of the projects' `.marvin`, checkouts aside."""
    out = {}
    for top in ["data", *(f"{p}/.marvin" for p in PROJECTS)]:
        for base, dirs, files in os.walk(f"{ROOT}/{top}"):
            dirs[:] = [d for d in dirs if d not in ("worktrees", "plugins-stage", "node_modules")]
            for name in files:
                path = os.path.join(base, name)
                with open(path, "rb") as f:
                    out[os.path.relpath(path, ROOT)] = (hashlib.sha1(f.read()).hexdigest(), os.stat(path).st_mtime_ns)
    return out


def changed(before, after):
    rows = []
    for path in sorted(set(before) | set(after)):
        if path not in after:
            rows.append(f"removed {path}")
        elif path not in before:
            rows.append(f"new     {path}")
        elif before[path][0] != after[path][0]:
            rows.append(f"changed {path}")
        elif before[path][1] != after[path][1]:
            rows.append(f"same bytes, written again {path}")
    return rows


def reads():
    q = urllib.parse.quote
    paths = ["/api/projects", "/api/wakeups", "/api/background-jobs", "/api/cost", "/api/projects/active", "/api/models/roles", "/api/auth/config"]
    for p in PROJECTS:
        work = q(f"{ROOT}/{p}")
        paths += [f"/api/sessions?projectId={p}", f"/api/sessions/watch?projectId={p}", f"/api/sessions/interrupted?projectId={p}",
                  f"/api/sessions/attention?projectId={p}", f"/api/practice?projectId={p}", f"/api/practice/findings?projectId={p}",
                  f"/api/supervisor?projectId={p}", f"/api/supervisor/inbox?projectId={p}", f"/api/supervisor/ledger?projectId={p}",
                  f"/api/supervisor/queue?projectId={p}", f"/api/supervisor/message?projectId={p}", f"/api/supervisor/merge?projectId={p}", f"/api/supervisor/follows?projectId={p}",
                  f"/api/worktrees?cwd={work}", f"/api/backlog?workDir={work}", f"/api/notices?cwd={work}&projectId={p}&workDir={work}", f"/api/plugins?workDir={work}",
                  f"/api/skills?workDir={work}"]
    for n in range(1, 13):
        p = "beta" if n in (7, 8) else "alpha"
        paths += [f"/api/sessions/{SID[n]}?projectId={p}", f"/api/sessions/meta?projectId={p}&sessionId={SID[n]}",
                  f"/api/sessions/plans?projectId={p}&sessionId={SID[n]}", f"/api/changes?projectId={p}&marvinSessionId={SID[n]}&cwd={q(f'{ROOT}/{p}')}"]
    return paths


# What differs by when the question was asked, not by what is on disk.
CLOCK = {"now", "serverTime", "generatedAt", "ageMs", "idleMs", "waitingMs", "inMs", "dueInMs", "elapsedMs", "uptimeMs"}


def diff(a, b, at="", out=None):
    out = [] if out is None else out
    if isinstance(a, dict) and isinstance(b, dict):
        for k in sorted(set(a) | set(b)):
            if k in CLOCK:
                continue
            if k not in a or k not in b:
                out.append(f"{at}.{k}: only the {'first' if k in a else 'second'} ({json.dumps(a.get(k, b.get(k)))[:120]})")
            else:
                diff(a[k], b[k], f"{at}.{k}", out)
    elif isinstance(a, list) and isinstance(b, list) and len(a) == len(b):
        for i, (x, y) in enumerate(zip(a, b)):
            diff(x, y, f"{at}[{i}]", out)
    elif a != b:
        out.append(f"{at}: {json.dumps(a)[:160]} | {json.dumps(b)[:160]}")
    return out


STAMP = re.compile(r"\d{4}-\d\d-\d\dT[\d:.]+Z|\b1[78]\d{11}(\.\d+)?\b|\b[0-9a-f]{64}\b")


def steady(text):
    """A written file with its times and tokens blanked."""
    text = STAMP.sub("T", text)
    try:
        return json.loads(text)
    except ValueError:
        return text


def answers(kind):
    restore()
    before = tree()
    e = Engine(kind)
    try:
        time.sleep(3)
        booted = tree()
        got = {path: e.request("GET", path) for path in reads()}
        read = tree()
        written = {p: open(f"{ROOT}/{p}", "rb").read().decode("utf-8", "replace")
                   for p in read if p not in before or before[p][0] != read[p][0]}
    finally:
        e.stop()
    return got, changed(before, booted), changed(booted, read), written


def take():
    first, second = answers("original"), answers("rust")
    same, different = 0, 0
    for path, a in first[0].items():
        rows = diff([a[0], a[1]], [second[0][path][0], second[0][path][1]])
        if rows:
            different += 1
            print(f"DIFF {path.replace(ROOT, '$ROOT')}")
            for row in rows[:8]:
                print("    ", row.replace(ROOT, "$ROOT"))
        else:
            same += 1
    print(f"{same} answers equal, {different} different; original first, Rust second")
    for path, (status, body) in first[0].items():
        if status != 200:
            print(f"   {status} {path.replace(ROOT, '$ROOT')} {str(body)[:90]}")
    for path in sorted(set(first[3]) | set(second[3])):
        a, b = steady(first[3].get(path, "")), steady(second[3].get(path, ""))
        print(f"written {path}: {'equal' if a == b else 'DIFFERENT ' + str(diff(a, b)[:5])[:400]}")
    for name, result in (("original", first), ("rust", second)):
        print(f"-- {name}: files at start\n  " + "\n  ".join(result[1] or ["none"]))
        print(f"-- {name}: files by reading\n  " + "\n  ".join(result[2] or ["none"]))


def programs():
    """What each program started after the copy was told first."""
    out = {}
    for name in sorted(os.listdir(f"{ROOT}/log")):
        if not os.path.exists(f"{SAVED}/log/{name}"):
            said = []
            for line in open(f"{ROOT}/log/{name}"):
                entry = json.loads(line)
                message = (entry.get("line") or {})
                if entry.get("ev") == "start":
                    continue
                if message.get("type") == "user":
                    said.append(json.dumps(message["message"]["content"])[:220])
                    break
            out[name] = said[0] if said else "(started, told nothing)"
    return out


def due(edit):
    for name in os.listdir(f"{ROOT}/data/wakeups"):
        path = f"{ROOT}/data/wakeups/{name}"
        with open(path) as f:
            data = json.load(f)
        edit(data)
        with open(path, "w") as f:
            json.dump(data, f)


def make_due(data):
    for record in data.get("wakeups", data if isinstance(data, list) else []):
        record["fireAt"] = int(time.time() * 1000) - 1000


def start_now():
    for base, _, files in os.walk(f"{ROOT}/data/sessions"):
        for name in files:
            if name.endswith(".pending.json"):
                path = f"{base}/{name}"
                with open(path) as f:
                    data = json.load(f)
                for message in data["messages"]:
                    message["startNow"] = True
                with open(path, "w") as f:
                    json.dump(data, f)


def due_in_the_watched_project():
    with open(f"{ROOT}/data/wakeups/alpha.json") as f:
        data = json.load(f)
    record = next(r for r in data["wakeups"] if r["prompt"] == "look again later")
    record.update(id="invented-beta", projectId="beta", marvinSessionId=SID[7], cwd=f"{ROOT}/beta", workDir=f"{ROOT}/beta",
                  fireAt=int(time.time() * 1000) - 1000)
    with open(f"{ROOT}/data/wakeups/beta.json", "w") as f:
        json.dump({**data, "wakeups": [record]}, f)


def boot():
    for label, prepare in (("as left", lambda: None), ("with the waiting wakeups due", lambda: due(make_due)),
                           ("with a message marked to start", start_now),
                           ("with a due wakeup in the supervised project", due_in_the_watched_project)):
        for kind in ("original", "rust"):
            restore()
            prepare()
            e = Engine(kind)
            try:
                time.sleep(75 if "supervised" in label else 30)
                quiet = programs()
                # A window that opens asks for these; nothing is sent.
                for path in reads():
                    e.request("GET", path)
                time.sleep(10)
                opened = programs()
            finally:
                e.stop()
            print(f"== {kind}, {label}: {len(quiet)} program(s) on its own, {len(opened) - len(quiet)} more after the window's reads")
            for name, said in opened.items():
                print(f"   {name}: {said.replace(ROOT, '$ROOT')}")


PIXEL = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="


def act(e, round):
    """Turns and changes that make an engine write its files again."""
    log = []
    e.chat(SID[14] if round == "original" else SID[13], f"Print a lot of lines, {round}")
    e.request("POST", "/api/practice/run", {"projectId": "alpha", "force": True})

    def call(method, path, body=None):
        status, answer = e.request(method, path, body)
        log.append(f"{method} {path.split('?')[0]} {status}" + ("" if status == 200 else f" {str(answer)[:100]}"))

    e.chat(SID[1], f"{round}: one more message")
    e.chat(SID[2], f"{round}: more in the worktree tab", tree="worktree")
    e.chat(SID[4], f"Plan this again, {round}")
    e.chat(SID[7], f"{round}: in the second project", project="beta")
    e.chat(SID[13] if round == "rust" else SID[14], f"Keep these notes, {round}")
    e.chat(SID[13] if round == "rust" else SID[14], f"Remind yourself, {round}")
    call("PUT", "/api/sessions/meta", {"projectId": "alpha", "sessionId": SID[1], "title": f"named by {round}"})
    call("PUT", "/api/sessions/meta", {"projectId": "alpha", "sessionId": SID[3], "reopen": True})
    call("PUT", "/api/sessions/posture", {"projectId": "alpha", "marvinSessionId": SID[1], "posture": {"permissionStrategy": "gated"}})
    call("POST", "/api/projects", {"name": f"gamma-{round}", "workDir": f"{ROOT}/alpha/src"})
    call("PATCH", "/api/models/roles", {"role": "backgroundModel", "model": "claude-haiku-5"})
    call("PATCH", "/api/models/roles", {"role": "supervisor", "effort": "medium"})
    call("POST", "/api/auth/config", {"mode": "api-key", "apiKey": "invented-not-a-key"})
    call("POST", "/api/practice", {"projectId": "alpha", "config": {"hour": 4}})
    call("POST", "/api/supervisor", {"projectId": "beta", "action": "delegate", "marvinSessionId": SID[7], "level": "answer-questions"})
    call("POST", "/api/supervisor", {"projectId": "beta", "action": "charter", "text": f"Charter by {round}."})
    for wakeup in e.request("GET", "/api/wakeups")[1].get("wakeups", [])[:1]:
        call("DELETE", f"/api/wakeups?id={wakeup['id']}&projectId={wakeup.get('projectId', 'alpha')}")
    call("POST", "/api/sessions/close", {"projectId": "alpha", "marvinSessionId": SID[5], "worktree": "keep"})
    e.chat(SID[15] if round == "rust" else SID[8], f"A new worktree tab, {round}", tree="worktree",
           project="alpha" if round == "rust" else "beta")
    work = f"{ROOT}/alpha"
    call("POST", "/api/practice/rules", {"projectId": "alpha", "create": {"skills": [f"skill-{round}"], "tier": "nudge"}})
    call("POST", "/api/supervisor/queue", {"projectId": "beta", "action": "cap", "cap": 2 if round == "rust" else 3})
    call("POST", "/api/notices", {"projectId": "alpha", "text": f"An invented notice by {round}."})
    call("POST", "/api/plugins", {"workDir": work, "enabled": []})
    call("POST", "/api/skills/enable", {"workDir": work, "enabled": []})
    call("PUT", "/api/projects/active", {"id": "beta" if round == "rust" else "alpha"})
    call("POST", "/api/supervisor/message", {"projectId": "beta", "text": f"An invented word from {round}.",
                                             "images": [{"mediaType": "image/png", "data": PIXEL}]})
    time.sleep(5)
    return log


TIMES = ("computedAt", "asOf", "sidecarStartedAt", "healthSince", "detectedAt", ".state.updatedAt")


def back():
    restore()
    held = {}
    for kind in ("rust", "original"):
        e = Engine(kind)
        try:
            time.sleep(3)
            if kind == "original":
                got = {path: e.request("GET", path) for path in reads()}
                differences = [f"{p.replace(ROOT, '$ROOT')}: {row}" for p, a in got.items()
                               for row in diff([a[0], a[1]], [held["rust"][p][0], held["rust"][p][1]])
                               if a[0] != 405 and not row.split(":")[0].endswith(TIMES)]
                print(f"the original reads what Rust left: {len(got)} lists, {len(differences)} differences (original | Rust)")
                for row in differences[:25]:
                    print("    ", row.replace(ROOT, "$ROOT"))
            for line in act(e, kind):
                print(f"  {kind}: {line}")
            held[kind] = {path: e.request("GET", path) for path in reads()}
        finally:
            e.stop()
    for n, p in ((1, "alpha"), (13, "alpha")):
        lines = [json.loads(l) for l in open(f"{ROOT}/data/sessions/{p}/{SID[n]}.jsonl")]
        ids = [l["event"].get("session_id") for l in lines if l.get("type") == "cli.event" and l["event"].get("subtype") == "init"]
        print(f"tab {n}: {sum(l.get('type') == 'turn.completed' for l in lines)} completed turns, program session ids at each start: {ids}")


MARK = "zzUnknown"


def plant(value, depth=0):
    """A field nobody knows, in every object down to the records."""
    n = 0
    if isinstance(value, dict):
        children = list(value.values())
        value[f"{MARK}{depth}"] = {"kept": depth}
        n += 1
    elif isinstance(value, list):
        children = value[:2]
    else:
        return 0
    if depth < 3:
        for child in children:
            n += plant(child, depth + 1)
    return n


def marks(value, at="", out=None):
    out = set() if out is None else out
    if isinstance(value, dict):
        for k, v in value.items():
            if k.startswith(MARK):
                out.add(at or ".")
            else:
                marks(v, f"{at}.{k}", out)
    elif isinstance(value, list):
        for i, v in enumerate(value):
            marks(v, f"{at}[{i}]", out)
    return out


def fields():
    results = {}
    for kind in ("original", "rust"):
        restore()
        planted = {}
        for path in tree():
            if path.endswith(".json") and "core-skills" not in path and "code-nav" not in path:
                with open(f"{ROOT}/{path}") as f:
                    value = json.load(f)
                if plant(value):
                    planted[path] = marks(value)
                    with open(f"{ROOT}/{path}", "w") as f:
                        json.dump(value, f, indent=2)
        before = tree()
        e = Engine(kind)
        try:
            time.sleep(3)
            act(e, "rust")
        finally:
            e.stop()
        after = tree()
        rows = {}
        for path, had in planted.items():
            if path not in after:
                rows[path] = ("removed", sorted(had))
            elif before[path][0] == after[path][0]:
                rows[path] = ("untouched", [])
            else:
                try:
                    with open(f"{ROOT}/{path}") as f:
                        lost = had - marks(json.load(f))
                except ValueError:
                    lost = had
                rows[path] = ("rewritten", sorted(lost))
        results[kind] = rows
    for path in sorted(set(results["original"]) | set(results["rust"])):
        a, b = results["original"].get(path), results["rust"].get(path)
        flag = "same " if a == b else "DIFF "
        print(f"{flag}{path}\n      original: {a[0]}, loses {a[1][:6]}\n      rust:     {b[0]}, loses {b[1][:6]}")


if __name__ == "__main__":
    steps = sys.argv[1:] or ["all"]
    for step in ["make", "take", "boot", "back", "fields"] if steps == ["all"] else steps:
        print(f"######## {step}", flush=True)
        {"make": make, "take": take, "boot": boot, "back": back, "fields": fields}[step]()
    end_jobs()

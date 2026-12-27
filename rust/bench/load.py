#!/usr/bin/env python3
"""Seven tabs at once with the stand-in program, one engine after the other.

Needs `marvin-bench prepare` (its copy of the original) and debug builds of
marvin-engine and fake-claude. Its own HOME, data folders and free ports; no
network but the loopback. Waits while less than 40 % of memory is free.

    python3 rust/bench/load.py [seconds] [tabs]

`MARVIN_BENCH_ENGINE` names another build of marvin-engine.
"""

import http.client, json, os, re, shutil, signal, socket, statistics, subprocess, sys, tempfile, threading, time, uuid

RUST = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
FIXTURE = os.environ.get("MARVIN_BENCH_ROOT", "/private/tmp/marvin-bench")
SECONDS = int(sys.argv[1]) if len(sys.argv) > 1 else 120
TABS = int(sys.argv[2]) if len(sys.argv) > 2 else 7
SANDBOX = ('(version 1)(allow default)(deny network-outbound (remote ip))'
           '(allow network-outbound (remote ip "localhost:*"))'
           '(allow process-exec (literal "/bin/ps") (with no-sandbox))')
SAID = ["first part", "second part", "third part"]
SCRIPT = {"scripts": [{"name": "turn", "match": "load", "steps": [
    {"say": SAID[0]},
    {"tool": "Read", "id": "r1", "input": {"file_path": "$CWD/src/f1.ts"}},
    {"sleep_ms": 300},
    {"say": SAID[1]},
    {"tool": "Bash", "id": "b1", "input": {"command": "echo ok", "description": "load"}},
    {"sleep_ms": 300},
    {"say": SAID[2]},
    {"result": {}},
]}]}


def free_percent():
    out = subprocess.run(["memory_pressure"], capture_output=True, text=True).stdout
    return int(re.findall(r"(\d+)%", out.strip().splitlines()[-1])[0])


def wait_for_memory():
    while free_percent() < 40:
        time.sleep(10)


def free_port():
    while True:
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            port = s.getsockname()[1]
        if not 3000 <= port <= 3200:
            return port


def world(root):
    for d in ("home", "data", "log", "proj/src"):
        os.makedirs(f"{root}/{d}")
    for i in range(1, 201):
        with open(f"{root}/proj/src/f{i}.ts", "w") as f:
            f.write(f"export const v{i} = {i};\n" * 40)
    with open(f"{root}/proj/.gitignore", "w") as f:
        f.write(".marvin/\n")
    env = {"PATH": "/usr/bin:/bin", "HOME": f"{root}/home", "GIT_CONFIG_NOSYSTEM": "1"}
    for args in (["init", "-q"], ["add", "-A"], ["commit", "-qm", "first"]):
        subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@example.invalid", *args],
                       cwd=f"{root}/proj", env=env, check=True, stdout=subprocess.DEVNULL)
    # Every git any program runs from here on leaves a file of its own, however
    # short it lives: a `ps` sample would miss most of them.
    os.makedirs(f"{root}/trace2")
    with open(f"{root}/home/.gitconfig", "w") as f:
        f.write(f"[trace2]\n\teventTarget = {root}/trace2\n")
    with open(f"{root}/data/projects.json", "w") as f:
        json.dump({"projects": [{"id": "load", "name": "load", "workDir": f"{root}/proj",
                                 "createdAt": "2026-01-05T10:00:00.000Z", "lastUsedAt": None}]}, f)
    with open(f"{root}/script.json", "w") as f:
        json.dump(SCRIPT, f)


def start(kind, root):
    port = free_port()
    node = os.path.dirname(shutil.which("node"))
    env = {
        "HOME": f"{root}/home", "PATH": f"{node}:/usr/bin:/bin:/usr/sbin:/sbin", "TZ": "UTC",
        "LANG": "en_US.UTF-8", "GIT_CONFIG_NOSYSTEM": "1", "PORT": str(port), "HOSTNAME": "127.0.0.1",
        "MARVIN_DATA_DIR": f"{root}/data", "MARVIN_RUST_DATA_DIR": f"{root}/data",
        "MARVIN_USE_HOST_CREDENTIALS": "0", "ANTHROPIC_API_KEY": "invented-not-a-key",
        "FAKE_CLAUDE_SCRIPT": f"{root}/script.json", "FAKE_CLAUDE_LOG": f"{root}/log",
        "FAKE_CLAUDE_ROOT": root, "MARVIN_WORKTREE_MIN_FREE_GB": "1",
    }
    if kind == "original":
        command = ["node", "--max-old-space-size=2048", "server.js"]
        cwd = f"{FIXTURE}/engine/sidecar"
        env.update(NODE_ENV="production", NEXT_TELEMETRY_DISABLED="1")
    else:
        command = [os.environ.get("MARVIN_BENCH_ENGINE", f"{RUST}/target/debug/marvin-engine")]
        cwd = root
        env.update(MARVIN_PORT=str(port), MARVIN_ORIGINAL_PORT=str(free_port()), MARVIN_RUST_TURNS="rust",
                   MARVIN_RUST_ALLOW_TURNS="1", MARVIN_RUST_CLAUDE=f"{RUST}/target/debug/fake-claude")
    log = open(f"{root}/engine.log", "ab")
    child = subprocess.Popen(["sandbox-exec", "-p", SANDBOX, *command], cwd=cwd, env=env, stdout=log,
                             stderr=log, start_new_session=True)
    deadline = time.time() + 90
    while True:
        try:
            c = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
            c.request("GET", "/api/health")
            if c.getresponse().status == 200:
                return child, port
        except OSError:
            pass
        assert child.poll() is None and time.time() < deadline, f"{kind} did not start"
        time.sleep(0.1)


def stop(child):
    if child.poll() is None:
        child.send_signal(signal.SIGTERM)
        try:
            child.wait(20)
        except subprocess.TimeoutExpired:
            os.killpg(child.pid, signal.SIGKILL)
            child.wait()


def turn(port, root, session, message):
    body = {"message": message, "cwd": f"{root}/proj", "projectId": "load", "marvinSessionId": session,
            "model": "claude-opus-5", "permissionStrategy": "auto"}
    c = http.client.HTTPConnection("127.0.0.1", port, timeout=120)
    sent = time.perf_counter()
    c.request("POST", "/api/chat", json.dumps(body), {"x-marvin-client": "1", "content-type": "application/json"})
    answer = c.getresponse()
    if answer.status != 200:
        return {"error": f"{answer.status} {answer.read()[:200]!r}"}
    first = text = None
    events, texts = [], ""
    while True:
        line = answer.readline()
        if not line:
            break
        line = line.decode().rstrip("\r\n")
        if line.startswith("event: "):
            first = first or (time.perf_counter() - sent) * 1000
            events.append(line[7:])
        elif line.startswith("data: "):
            if text is None and SAID[0] in line:
                text = (time.perf_counter() - sent) * 1000
            texts += line
        if events and events[-1] in ("turn.completed", "turn.error") and line == "":
            break
    c.close()
    places = [texts.find(s) for s in SAID]
    return {"at": time.time() - (time.perf_counter() - sent), "first": first, "text": text, "events": events, "ordered": -1 not in places and places == sorted(places),
            "total": (time.perf_counter() - sent) * 1000}


def tab(number, port, root, until, out):
    session = str(uuid.uuid4())
    out[number] = (session, sent := [])
    n = 0
    while time.time() < until:
        wait_for_memory()
        n += 1
        message = f"load: tab {number} message {n}"
        try:
            sent.append((message, turn(port, root, session, message)))
        except OSError as error:
            sent.append((message, {"error": str(error)}))
            break


def tree_memory(pid):
    rows = subprocess.run(["ps", "-axo", "pid=,ppid=,rss="], capture_output=True, text=True).stdout.split("\n")
    table = {int(p): (int(pp), int(rss)) for p, pp, rss in (r.split() for r in rows if r.strip())}
    below = {pid}
    while True:
        more = {p for p, (pp, _) in table.items() if pp in below} - below
        if not more:
            break
        below |= more
    return table.get(pid, (0, 0))[1] / 1024, sum(table[p][1] for p in below if p in table) / 1024


def transcript(root, session):
    for base, _, files in os.walk(f"{root}/data/sessions"):
        if f"{session}.jsonl" in files:
            with open(os.path.join(base, f"{session}.jsonl")) as f:
                return [json.loads(line) for line in f if line.strip()]
    return []


def git_runs(root):
    """git runs by subcommand, from the trace2 files."""
    runs = {}
    for name in os.listdir(f"{root}/trace2"):
        with open(f"{root}/trace2/{name}") as f:
            for line in f:
                event = json.loads(line)
                if event.get("event") == "start":
                    words = iter(event["argv"][1:])
                    verb = "?"
                    for word in words:
                        if word in ("-c", "-C"):
                            next(words, None)
                        elif not word.startswith("-"):
                            verb = word
                            break
                    runs[verb] = runs.get(verb, 0) + 1
                    break
    return runs


def measure(kind):
    wait_for_memory()
    root = os.path.realpath(tempfile.mkdtemp(prefix=f"marvin-load-{kind}-", dir="/private/tmp"))
    child = None
    try:
        world(root)
        child, port = start(kind, root)
        idle = tree_memory(child.pid)[0]
        began = time.time()
        out, until = {}, began + SECONDS
        tabs = [threading.Thread(target=tab, args=(i, port, root, until, out), daemon=True) for i in range(1, TABS + 1)]
        for t in tabs:
            t.start()
        peak_engine = peak_all = 0.0
        while any(t.is_alive() for t in tabs):
            engine, everything = tree_memory(child.pid)
            peak_engine, peak_all = max(peak_engine, engine), max(peak_all, everything)
            assert everything < 4096, f"{kind}: {everything:.0f} MB, stopped"
            assert time.time() < until + 180, f"{kind}: a tab does not come back"
            time.sleep(0.5)
        time.sleep(1)
        turns = [t for _, sent in out.values() for _, t in sent]
        errors = [t["error"] for t in turns if "error" in t]
        good = [t for t in turns if "error" not in t]
        lost, failed = [], {}
        for number, (session, sent) in sorted(out.items()):
            records = transcript(root, session)
            for r in records:
                if r.get("type") == "turn.error":
                    failed[str(r.get("error"))[:400]] = failed.get(str(r.get("error"))[:400], 0) + 1
            said = [r.get("message") or r.get("text") for r in records if r.get("type") == "turn.user"]
            done = sum(r.get("type") == "turn.completed" for r in records)
            if said != [m for m, _ in sent] or done != len(sent):
                lost.append(f"tab {number}: sent {len(sent)}, kept {len(said)}, completed {done}")

        def spread(key):
            values = sorted(t[key] for t in good if t.get(key) is not None)
            if not values:
                return "-"
            return (f"median {statistics.median(values):.0f}, p95 {values[int(len(values) * 0.95) - 1]:.0f}, "
                    f"worst {values[-1]:.0f}")

        shapes = {}
        for t in good:
            shape = " ".join(e for i, e in enumerate(t["events"]) if i == 0 or e != t["events"][i - 1])
            shapes[shape] = shapes.get(shape, 0) + 1
        print(f"== {kind}: {TABS} tabs, {SECONDS} s, {len(turns)} turns, {len(errors)} errors")
        print(f"memory MB: engine idle {idle:.0f}, engine peak {peak_engine:.0f}, with its programs {peak_all:.0f}")
        print(f"ms to first event: {spread('first')}")
        print(f"ms to the program's first words: {spread('text')}")
        print(f"ms for a whole turn: {spread('total')}")
        print(f"streams with the three parts in order: {sum(t['ordered'] for t in good)} of {len(good)}")
        print(f"not in the transcript: {lost or 'nothing'}")
        runs, per = git_runs(root), max(len(turns), 1)
        programs = len(os.listdir(f"{root}/log"))
        print(f"started per turn: {programs / per:.2f} stand-in programs, {sum(runs.values()) / per:.1f} git "
              f"({', '.join(f'{v} {n / per:.1f}' for v, n in sorted(runs.items(), key=lambda r: -r[1])[:8])})")
        for shape, count in sorted(shapes.items(), key=lambda s: -s[1])[:6]:
            print(f"  {count} x {shape}")
        for number, (_, sent) in sorted(out.items()):
            for n, (_, t) in enumerate(sent, 1):
                if (t.get("first") or 0) > 1000:
                    print(f"  slow: tab {number} turn {n} at {t['at'] - began:.1f} s, "
                          f"first event {t['first']:.0f} ms, whole {t['total']:.0f} ms")
        with open(f"{root}/engine.log", errors="replace") as f:
            captures = [line.strip() for line in f if "rewind.capture" in line]
        print(f"snapshots given up: {len(captures)}")
        for line in captures[:5]:
            print(f"  {line[:700]}")
        for error, count in sorted(failed.items(), key=lambda f: -f[1])[:5]:
            print(f"  {count} x turn.error: {error}")
        for error in errors[:5]:
            print(f"  error: {error}")
    finally:
        if child:
            stop(child)
        shutil.rmtree(root, ignore_errors=True)


for kind in os.environ.get("MARVIN_BENCH_KINDS", "original rust").split():
    measure(kind)
    time.sleep(10)

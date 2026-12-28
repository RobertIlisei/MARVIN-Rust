#!/usr/bin/env python3
"""Seven tabs at once with the stand-in program: the original against the Rust engine.

    MARVIN_BENCH_ORIGINAL=<built source> python3 rust/bench/load.py [seconds] [tabs]

Builds the release marvin-engine (and what `prepare` needs), prepares the
original's copy if there is none, then measures start time and idle memory
of both and loads them in turns, `seconds` for each side in four slices
(original, rust, rust, original, ...), so that both meet the same background
load. One stand-in binary serves both. Its own HOME, data folders and free
ports; no network but the loopback. Waits while less than 40 % of memory is
free. Everything it made stays under `MARVIN_BENCH_ROOT/load`.

`MARVIN_BENCH_ENGINE` names another build of marvin-engine.
"""

import glob, http.client, json, os, re, shutil, signal, socket, statistics, subprocess, sys, threading, time, uuid

RUST = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
FIXTURE = os.environ.get("MARVIN_BENCH_ROOT", "/private/tmp/marvin-bench")
ARGS = sys.argv[1:] if __name__ == "__main__" else []
SECONDS = int(ARGS[0]) if ARGS else 120
TABS = int(ARGS[1]) if len(ARGS) > 1 else 7
SANDBOX = ('(version 1)(allow default)(deny network-outbound (remote ip))'
           '(allow network-outbound (remote ip "localhost:*"))'
           '(allow process-exec (literal "/bin/ps") (with no-sandbox))')
SIDES = ("original", "rust")
STARTS = 3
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


def stand_in():
    """The stand-in `prepare` put into the original, so both run the same file."""
    found = glob.glob(f"{FIXTURE}/engine/node_modules/.pnpm/@anthropic-ai+claude-agent-sdk-darwin-arm64@*"
                      "/node_modules/@anthropic-ai/claude-agent-sdk-darwin-arm64/claude")
    assert len(found) == 1, f"no stand-in in {FIXTURE}/engine: {found}"
    return found[0]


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
        command = [os.environ.get("MARVIN_BENCH_ENGINE", f"{RUST}/target/release/marvin-engine")]
        cwd = root
        env.update(MARVIN_PORT=str(port), MARVIN_ORIGINAL_PORT=str(free_port()), MARVIN_RUST_TURNS="rust",
                   MARVIN_RUST_ALLOW_TURNS="1", MARVIN_RUST_CLAUDE=stand_in())
    # MARVIN_BENCH_REPLACES=1: the engine in the normal MARVIN's place, which
    # finds the data folder at ~/.marvin of the invented home. It takes a test
    # port only from a debug build.
    if kind != "original" and os.environ.get("MARVIN_BENCH_REPLACES") == "1":
        command = [os.environ.get("MARVIN_BENCH_ENGINE", f"{RUST}/target/debug/marvin-engine")]
        del env["MARVIN_DATA_DIR"], env["MARVIN_RUST_DATA_DIR"]
        env.update(MARVIN_RUST_REPLACES="1", MARVIN_RUST_APP="1", MARVIN_RUST_TEST_PORT=str(port),
                   MARVIN_TEST_STANDINS_ONLY="1",
                   # Where that guard accepts a stand-in from.
                   TMPDIR=os.path.realpath(FIXTURE))
        if not os.path.lexists(f"{root}/home/.marvin"):
            os.symlink(f"{root}/data", f"{root}/home/.marvin")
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
        time.sleep(0.02)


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
    first = text = turn_id = None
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
            if events and events[-1] == "turn.started":
                turn_id = json.loads(line[6:]).get("turnId")
        if events and events[-1] in ("turn.completed", "turn.error") and line == "":
            break
    c.close()
    places = [texts.find(s) for s in SAID]
    return {"turn": turn_id, "first": first, "text": text, "events": events, "ordered": -1 not in places and places == sorted(places),
            "total": (time.perf_counter() - sent) * 1000}


def tab(number, port, root, until, session, sent):
    while time.time() < until:
        wait_for_memory()
        message = f"load: tab {number} message {len(sent) + 1}"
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


def build():
    cargo = shutil.which("cargo") or os.path.expanduser("~/.cargo/bin/cargo")
    for args in (["--release", "-p", "marvin-engine"], ["-p", "marvin-claude", "-p", "marvin-bench"]):
        subprocess.run(["nice", "-n", "19", cargo, "build", "-j", "2", *args], cwd=RUST, check=True)
    if not os.path.exists(f"{FIXTURE}/engine/sidecar/server.js"):
        subprocess.run([f"{RUST}/target/debug/marvin-bench", "prepare"], check=True,
                       env=dict(os.environ, MARVIN_BENCH_ROOT=FIXTURE))


def load_average():
    return os.getloadavg()[0]


def starts(roots):
    """Seconds to the first healthy answer and idle MB, each side in turns."""
    seen = {kind: [] for kind in SIDES}
    for n in range(STARTS):
        for kind in SIDES if n % 2 == 0 else SIDES[::-1]:
            wait_for_memory()
            began = time.perf_counter()
            child, _ = start(kind, roots[kind])
            took = time.perf_counter() - began
            try:
                time.sleep(5)
                own, everything = tree_memory(child.pid)
            finally:
                stop(child)
            seen[kind].append((took, own, everything, load_average()))
    for kind, rows in seen.items():
        took, own, everything, load = (statistics.median(column) for column in zip(*rows))
        print(f"== {kind}: start {took:.2f} s (of {', '.join(f'{r[0]:.2f}' for r in rows)}), "
              f"idle {own:.0f} MB, with its programs {everything:.0f} MB, load {load:.0f}")


def slice_of(kind, child, port, root, seconds, side):
    wait_for_memory()
    load, began = load_average(), time.time()
    before = {number: len(sent) for number, (_, sent) in side["tabs"].items()}
    until = began + seconds
    tabs = [threading.Thread(target=tab, args=(number, port, root, until, session, sent), daemon=True)
            for number, (session, sent) in side["tabs"].items()]
    for t in tabs:
        t.start()
    while any(t.is_alive() for t in tabs):
        engine, everything = tree_memory(child.pid)
        side["engine"], side["all"] = max(side["engine"], engine), max(side["all"], everything)
        assert everything < 4096, f"{kind}: {everything:.0f} MB, stopped"
        assert time.time() < until + 180, f"{kind}: a tab does not come back"
        time.sleep(0.5)
    took = time.time() - began
    side["seconds"] += took
    turns = 0
    for number, (_, sent) in side["tabs"].items():
        turns += len(sent) - before[number]
        for message, t in sent[before[number]:]:
            if (t.get("first") or 0) > 1000:
                side["slow"].append((message, t, load))
    print(f"  {kind}: {turns} turns in {took:.0f} s, load {load:.0f} to {load_average():.0f}", flush=True)


def report(kind, root, side):
    turns = [t for _, sent in side["tabs"].values() for _, t in sent]
    errors = [t["error"] for t in turns if "error" in t]
    good = [t for t in turns if "error" not in t]
    lost, failed = [], {}
    for number, (session, sent) in sorted(side["tabs"].items()):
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
    print(f"== {kind}: {len(side['tabs'])} tabs, {side['seconds']:.0f} s under load, {len(turns)} turns "
          f"({len(turns) / max(side['seconds'], 1):.2f} a second), {len(errors)} errors")
    print(f"memory MB: engine peak {side['engine']:.0f}, with its programs {side['all']:.0f}")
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
    with open(f"{root}/engine.log", errors="replace") as f:
        lines = [line.strip() for line in f]
    # What the engine says it waited for; the original says nothing.
    causes = {}
    for line in lines:
        if '"chat.slow_start"' in line:
            said = json.loads(line[line.index("{"):])
            causes[said["turnId"]] = said
    slow = sorted(side["slow"], key=lambda s: -s[1]["first"])
    print(f"first events over 1 s: {len(slow)}")
    for message, t, load in slow[:5]:
        cause = causes.get(t["turn"])
        why = (f"engine {cause['ms']} ms: " + ", ".join(f"{k} {v}" for k, v in cause["waited"].items())
               if cause else "no cause logged" + (" (outside the engine's handler)" if kind == "rust" else ""))
        print(f"  {message}: {t['first']:.0f} ms at load {load:.0f}; {why}")
    captures = [line for line in lines if "rewind.capture" in line]
    print(f"snapshots given up: {len(captures)}")
    for line in captures[:5]:
        print(f"  {line[:700]}")
    for error, count in sorted(failed.items(), key=lambda f: -f[1])[:5]:
        print(f"  {count} x turn.error: {error}")
    for error in errors[:5]:
        print(f"  error: {error}")


def main():
    build()
    base = f"{os.path.realpath(FIXTURE)}/load"
    shutil.rmtree(base, ignore_errors=True)
    roots = {kind: f"{base}/{kind}" for kind in SIDES}
    for root in roots.values():
        world(root)
    print(f"load {load_average():.0f} before; {TABS} tabs, {SECONDS} s a side", flush=True)
    starts(roots)
    running = {}
    sides = {kind: {"tabs": {n: (str(uuid.uuid4()), []) for n in range(1, TABS + 1)},
                    "engine": 0.0, "all": 0.0, "seconds": 0.0, "slow": []} for kind in SIDES}
    try:
        for kind in SIDES:
            running[kind] = start(kind, roots[kind])
        for n in range(4):
            for kind in SIDES if n % 2 == 0 else SIDES[::-1]:
                slice_of(kind, *running[kind], roots[kind], SECONDS / 4, sides[kind])
        time.sleep(1)
    finally:
        for child, _ in running.values():
            stop(child)
    for kind in SIDES:
        report(kind, roots[kind], sides[kind])
    print(f"kept: {base}")


if __name__ == "__main__":
    main()

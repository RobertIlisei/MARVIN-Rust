#!/usr/bin/env python3
"""A large invented data folder, and what each engine needs to open and use it.

    python3 rust/bench/bigfolder.py [gigabytes] [turns]

2,800 transcripts, 4,000 metas and a 41 MB cost-tracker.json (all invented),
under `MARVIN_BENCH_ROOT/big`, deleted at the end. Needs what `load.py` needs:
the release marvin-engine and a prepared original.
"""

import http.client, json, os, random, re, shutil, statistics, subprocess, sys, threading, time, urllib.parse, uuid

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import load
import takeover

ARGS = sys.argv[1:] if __name__ == "__main__" else []
GIGABYTES = float(ARGS[0]) if ARGS else 2.6
TURNS = int(ARGS[1]) if len(ARGS) > 1 else 3
ROOT = f"{os.path.realpath(load.FIXTURE)}/big"
TRANSCRIPTS, METAS, COST_BYTES = 2800, 4000, 41_000_000
# One project holds half, as one long-lived project does.
PROJECTS = {"load": 0.5, "second": 0.25, "third": 0.15, "fourth": 0.1}
WORDS = "invented module service listens queue worker adds field index report parcel".split()


def text(n, rnd):
    return " ".join(rnd.choice(WORDS) for _ in range(n // 7))


def lines(session, project, size, rnd):
    at = "2026-01-05T10:00:00.000Z"
    written, turn = 0, 0
    while written < size:
        turn += 1
        rows = [{"type": "turn.user", "at": at, "message": f"Invented request {turn}: {text(200, rnd)}"},
                {"type": "turn.started", "at": at, "marvinSessionId": session, "projectId": project,
                 "model": "claude-opus-5", "permissionStrategy": "auto", "turnId": str(uuid.UUID(int=rnd.getrandbits(128)))}]
        for step in range(rnd.randint(3, 12)):
            call = f"toolu_{turn}_{step}"
            rows.append({"type": "cli.event", "at": at, "event": {"type": "assistant", "session_id": f"sdk-{session}", "message": {
                "role": "assistant", "content": [{"type": "text", "text": text(400, rnd)},
                                                 {"type": "tool_use", "id": call, "name": "Read", "input": {"file_path": "/invented/file.ts"}}]}}})
            rows.append({"type": "cli.event", "at": at, "event": {"type": "user", "session_id": f"sdk-{session}", "message": {
                "role": "user", "content": [{"type": "tool_result", "tool_use_id": call, "content": text(rnd.choice([600, 2000, 9000]), rnd)}]}}})
        rows.append({"type": "turn.completed", "at": at, "sessionId": f"sdk-{session}", "durationMs": 9000, "costUsd": 0.1})
        chunk = "".join(json.dumps(r, separators=(",", ":")) + "\n" for r in rows)
        written += len(chunk)
        yield chunk


def generate():
    rnd = random.Random(7)
    shutil.rmtree(ROOT, ignore_errors=True)
    load.world(ROOT)
    projects = []
    for name in PROJECTS:
        work = f"{ROOT}/proj" if name == "load" else f"{ROOT}/{name}"
        os.makedirs(work, exist_ok=True)
        projects.append({"id": name, "name": name, "workDir": work, "createdAt": "2026-01-05T10:00:00.000Z", "lastUsedAt": None})
    with open(f"{ROOT}/data/projects.json", "w") as f:
        json.dump({"projects": projects}, f)
    # Nine in ten small, one in ten large, a few very large.
    weights = [rnd.choice([1] * 890 + [8] * 100 + [40] * 10) * rnd.uniform(0.5, 1.5) for _ in range(TRANSCRIPTS)]
    unit = GIGABYTES * 1e9 / sum(weights)
    sessions = {p: [] for p in PROJECTS}
    for i in range(METAS):
        project = rnd.choices(list(PROJECTS), weights=list(PROJECTS.values()))[0]
        session = str(uuid.UUID(int=rnd.getrandbits(128), version=4))
        folder = f"{ROOT}/data/sessions/{project}"
        os.makedirs(folder, exist_ok=True)
        meta = {"sessionId": session, "projectId": project, "workDir": f"{ROOT}/proj", "tree": {"mode": "shared"},
                "posture": {"model": "claude-opus-5", "permissionStrategy": "auto", "mode": "agent"},
                "lastTurn": {"at": "2026-01-05T10:00:00.000Z", "kind": "human"}, "createdAt": "2026-01-05T10:00:00.000Z"}
        if i % 10:
            meta["closedAt"] = "2026-01-06T10:00:00.000Z"
        with open(f"{folder}/{session}.meta.json", "w") as f:
            json.dump(meta, f, indent=2)
        if i < TRANSCRIPTS:
            sessions[project].append(session)
            with open(f"{folder}/{session}.jsonl", "w") as f:
                for chunk in lines(session, project, weights[i] * unit, rnd):
                    f.write(chunk)
    entries, size = [], 0
    while size < COST_BYTES:
        project = rnd.choice(list(PROJECTS))
        model = {"model": "claude-opus-5", "costUsd": 0.2, "inputTokens": 40, "outputTokens": 900,
                 "cacheReadTokens": 50000, "cacheCreationTokens": 3000}
        entry = {"id": str(uuid.UUID(int=rnd.getrandbits(128))), "v": 2, "at": "2026-01-05T10:00:00.000Z", "projectId": project,
                 "marvinSessionId": rnd.choice(sessions[project]), "costUsd": 0.2, "costKind": "api-equivalent",
                 "inputTokens": 40, "outputTokens": 900, "cacheCreationTokens": 3000, "cacheReadTokens": 50000,
                 "model": "claude-opus-5", "authMode": "subscription", "sdkSessionId": str(uuid.UUID(int=rnd.getrandbits(128))),
                 "models": [model], "sdkCumulative": {"costUsd": 0.2, "models": {"claude-opus-5": {
                     "costUSD": 0.2, "inputTokens": 40, "outputTokens": 900, "cacheReadInputTokens": 50000, "cacheCreationInputTokens": 3000}}}}
        entries.append(entry)
        size += len(json.dumps(entry, indent=2)) * 1.09
    with open(f"{ROOT}/data/cost-tracker.json", "w") as f:
        json.dump({"entries": entries}, f, indent=2)
    with open(f"{ROOT}/script.json", "w") as f:
        json.dump(load.SCRIPT, f)
    total = sum(os.path.getsize(os.path.join(b, n)) for b, _, names in os.walk(f"{ROOT}/data") for n in names)
    print(f"made {len(entries)} cost entries, cost file {os.path.getsize(f'{ROOT}/data/cost-tracker.json') / 1e6:.1f} MB, "
          f"data folder {total / 1e9:.2f} GB, {len(sessions["load"])} transcripts in the largest project", flush=True)
    return max(sessions["load"], key=lambda s: os.path.getsize(f"{ROOT}/data/sessions/load/{s}.jsonl"))


def get(port, path, timeout=300):
    c = http.client.HTTPConnection("127.0.0.1", port, timeout=timeout)
    began = time.perf_counter()
    c.request("GET", path, headers={"x-marvin-client": "1"})
    r = c.getresponse()
    body = r.read()
    c.close()
    assert r.status < 500, f"{path}: {r.status} {body[:200]!r}"
    return (time.perf_counter() - began) * 1000, len(body)


def memory(pid):
    """(now, peak) of the engine's own physical footprint, in MB."""
    out = subprocess.run(["footprint", "-f", "bytes", str(pid)], capture_output=True, text=True).stdout
    found = dict(re.findall(r"(phys_footprint(?:_peak)?): (\d+) B", out))
    return tuple(int(found.get(k, 0)) / 1e6 for k in ("phys_footprint", "phys_footprint_peak"))


def show(pid):
    now, peak = memory(pid)
    return f"memory {now:.0f} MB, peak {peak:.0f}"


def body(port, path):
    c = http.client.HTTPConnection("127.0.0.1", port, timeout=300)
    c.request("GET", path, headers={"x-marvin-client": "1"})
    answer = json.loads(c.getresponse().read())
    c.close()
    return answer


def routes(largest):
    """Every GET the window makes, for the project that holds half the folder."""
    work = urllib.parse.quote(f"{ROOT}/proj")
    session = f"projectId=load&sessionId={largest}"
    return [*(f"/api/sessions?projectId={p}" for p in PROJECTS), *(f"/api/sessions/watch?projectId={p}" for p in PROJECTS),
            "/api/cost", "/api/cost?projectId=load", f"/api/sessions/{largest}?projectId=load", f"/api/sessions/meta?{session}",
            f"/api/sessions/plans?{session}", f"/api/changes?projectId=load&marvinSessionId={largest}&cwd={work}",
            "/api/sessions/interrupted?projectId=load", "/api/practice?projectId=load", "/api/supervisor?projectId=load",
            "/api/supervisor/inbox?projectId=load", "/api/supervisor/ledger?projectId=load", "/api/supervisor/queue?projectId=load",
            "/api/supervisor/merge?projectId=load", "/api/supervisor/follows?projectId=load", "/api/supervisor/message?projectId=load",
            "/api/supervisor/stats?projectId=load", "/api/projects", "/api/projects/active", "/api/wakeups", "/api/background-jobs",
            "/api/models", "/api/models/roles", "/api/auth/config", "/api/health", "/api/honeycomb/config",
            f"/api/worktrees?cwd={work}", f"/api/backlog?workDir={work}", f"/api/backlog/counts?workDir={work}",
            f"/api/notices?projectId=load&workDir={work}", f"/api/plugins?workDir={work}", f"/api/skills?workDir={work}",
            f"/api/commands?cwd={work}", f"/api/context?workDir={work}", f"/api/git/status?cwd={work}", f"/api/git/log?cwd={work}",
            f"/api/git/branch?cwd={work}", f"/api/files/tree?cwd={work}", f"/api/files/status?cwd={work}",
            f"/api/files/search?cwd={work}&q=f1", f"/api/audit?cwd={work}", f"/api/graph/query?cwd={work}"]


def short(path, largest):
    return path.split("&cwd=")[0].split("?cwd=")[0].split("?workDir=")[0].split("&workDir=")[0].replace(largest, "<largest>")


def fresh(folder_kind):
    for project in PROJECTS:
        cache = f"{ROOT}/data/sessions/{project}/.summaries.json"
        if os.path.exists(cache):
            os.remove(cache)


def measure(kind, largest):
    fresh(kind)
    began = time.perf_counter()
    child, port = load.start(kind, ROOT)
    times, answers = {}, {}
    try:
        print(f"== {kind}")
        print(f"start {time.perf_counter() - began:.2f} s, {show(child.pid)}", flush=True)
        # The window's first two, then everything else.
        first = ["/api/sessions?projectId=load", "/api/sessions/watch?projectId=load"]
        for path in first + [p for p in routes(largest) if p not in first]:
            cold = get(port, path)
            times[path] = (cold[0], get(port, path)[0])
        print(f"first session list {times[first[0]][0]:.0f} ms, first watch {times[first[1]][0]:.0f} ms, {show(child.pid)}", flush=True)
        for path in routes(largest):
            if path.startswith(("/api/sessions?", "/api/sessions/watch", "/api/cost")):
                answers[path] = body(port, path)
        for n in range(1, TURNS + 1):
            waits, stop = [], threading.Event()

            def probe():
                while not stop.is_set():
                    waits.append(get(port, "/api/health")[0])
                    time.sleep(0.02)

            t = threading.Thread(target=probe, daemon=True)
            t.start()
            out = load.turn(port, ROOT, str(uuid.uuid4()), f"load: turn {n} over the large folder")
            time.sleep(0.5)
            # What the window asks for after a turn.
            get(port, "/api/sessions/watch?projectId=load")
            get(port, "/api/cost")
            stop.set()
            t.join(30)
            assert "error" not in out, out
            waits.sort()
            print(f"turn {n}: whole {out['total']:.0f} ms; health median {statistics.median(waits):.0f} ms, worst {waits[-1]:.0f} ms; "
                  f"{show(child.pid)}", flush=True)
    finally:
        load.stop(child)
    return answers, times


def main():
    free = shutil.disk_usage("/private/tmp").free
    assert free - GIGABYTES * 1e9 > 18e9, f"only {free / 1e9:.0f} GB free"
    try:
        largest = generate()
        # The stand-in turns run in the big project's folder.
        got = {}
        for kind in ("original", "rust"):
            load.wait_for_memory()
            # Both measure the folder as generated, not the other's turns.
            shutil.rmtree(f"{ROOT}.saved", ignore_errors=True)
            subprocess.run(["cp", "-Rcp", ROOT, f"{ROOT}.saved"], check=True)
            got[kind] = measure(kind, largest)
            shutil.rmtree(ROOT)
            os.rename(f"{ROOT}.saved", ROOT)
        print("== answers, original against rust")
        for path, a in got["original"][0].items():
            rows = [r for r in takeover.diff(a, got["rust"][0][path]) if not r.startswith(".sidecarStartedAt") and ".computedAt" not in r]
            print(f"{short(path, largest)}: {len(rows)} differences", *rows[:12], sep="\n    ")
        for kind, other in (("original", "rust"), ("rust", "original")):
            print(f"== ten slowest first calls, {kind} (ms first/second; the other engine beside it)")
            for path, (cold, warm) in sorted(got[kind][1].items(), key=lambda kv: -kv[1][0])[:10]:
                b = got[other][1][path]
                print(f"  {short(path, largest)}: {cold:.0f}/{warm:.0f} | {b[0]:.0f}/{b[1]:.0f}")
        print("== where rust is slower by more than 20 ms")
        for path, (cold, warm) in got["rust"][1].items():
            b = got["original"][1][path]
            if cold > b[0] + 20 or warm > b[1] + 20:
                print(f"  {short(path, largest)}: rust {cold:.0f}/{warm:.0f}, original {b[0]:.0f}/{b[1]:.0f}")
    finally:
        shutil.rmtree(ROOT, ignore_errors=True)
        shutil.rmtree(f"{ROOT}.saved", ignore_errors=True)


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Times `GET /api/sessions` of the original and of marvin-engine on invented
transcripts, and reports each server's memory.

    cargo build --release -p marvin-engine
    python3 measure.py <work folder> <original server.js>

350 sessions, a little over 1 GB, one transcript of 132 MB. Cold is without the
summary cache (the file system's own cache is not emptied), warm is with it.
The generated files are removed at the end.
"""

import json
import os
import random
import shutil
import subprocess
import sys
import time
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
ENGINE = os.path.join(os.path.dirname(os.path.dirname(HERE)), "target", "release", "marvin-engine")
ORIGINAL_PORT, ENGINE_PORT, CHILD_PORT = 3171, 3173, 3174
SIZES = [132] + [40] * 4 + [10] * 30 + [1.7] * 315
PROJECT = "proj"


def line(value):
    return json.dumps(value, ensure_ascii=False, separators=(",", ":")) + "\n"


def generate(data):
    r = random.Random(1)
    folder = os.path.join(data, "sessions", PROJECT)
    os.makedirs(folder)
    work = os.path.join(data, "work")
    os.makedirs(work)
    with open(os.path.join(data, "projects.json"), "w") as f:
        json.dump({"projects": [{"id": PROJECT, "name": PROJECT, "workDir": work, "createdAt": "2026-01-05T10:00:00.000Z"}]}, f)
    at = "2026-01-05T10:00:00.000Z"
    filler = "invented output line with some text ünïcode \"quoted\" \\ \n" * 20000
    total = 0
    for i, megabytes in enumerate(SIZES):
        target, written = int(megabytes * 1_000_000), 0
        with open(os.path.join(folder, f"session-{i:04d}.jsonl"), "w", encoding="utf-8") as f:
            turn = 0
            while written < target:
                rows = [line({"type": "turn.user", "at": at, "message": f"Invented request {turn} of session {i}"})]
                for n in range(8):
                    rows.append(line({"type": "cli.event", "at": at, "event": {"type": "assistant", "session_id": f"sdk-{i}", "message": {"content": [{"type": "tool_use", "id": f"u{turn}-{n}", "name": "Read", "input": {"file_path": "a.ts"}}]}}}))
                    size = r.choice([200, 2_000, 8_000, 30_000, 120_000]) if r.random() < 0.98 else 900_000
                    rows.append(line({"type": "cli.event", "at": at, "event": {"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": f"u{turn}-{n}", "content": filler[:size]}]}}}))
                rows.append(line({"type": "turn.completed", "at": at, "sessionId": f"sdk-{i}"}))
                for row in rows:
                    f.write(row)
                    written += len(row.encode())
                    if written >= target:
                        break
                turn += 1
        total += written
    return total


def rss_mb(pid):
    out = subprocess.run(["ps", "-o", "rss=", "-p", str(pid)], capture_output=True, text=True).stdout.strip()
    return int(out or 0) / 1024


class Peak:
    """The largest resident size seen while a block ran."""

    def __init__(self, pid):
        self.pid, self.most, self.done = pid, 0.0, False

    def __enter__(self):
        import threading

        def sample():
            while not self.done:
                self.most = max(self.most, rss_mb(self.pid))
                time.sleep(0.02)

        self.thread = threading.Thread(target=sample)
        self.thread.start()
        return self

    def __exit__(self, *_):
        self.done = True
        self.thread.join()


def get(port, path):
    started = time.monotonic()
    with urllib.request.urlopen(f"http://127.0.0.1:{port}{path}", timeout=600) as response:
        body = response.read()
    return (time.monotonic() - started) * 1000, body


def wait_for(port):
    for _ in range(600):
        try:
            get(port, "/api/health")
            return
        except OSError:
            time.sleep(0.1)
    raise SystemExit(f"nothing on port {port}")


def main():
    work, server = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2])
    data, home = os.path.join(work, "data"), os.path.join(work, "home")
    shutil.rmtree(work, ignore_errors=True)
    os.makedirs(home)
    try:
        total = generate(data)
        print(f"{len(SIZES)} sessions, {total / 1e9:.2f} GB")
        cache = os.path.join(data, "sessions", PROJECT, ".summaries.json")
        base = {"HOME": home, "PATH": os.environ["PATH"], "TZ": "UTC", "MARVIN_USE_HOST_CREDENTIALS": "0", "NEXT_TELEMETRY_DISABLED": "1"}
        sides = {
            "original": (ORIGINAL_PORT, ["node", "--max-old-space-size=8192", server], dict(base, PORT=str(ORIGINAL_PORT), HOSTNAME="127.0.0.1", NODE_ENV="production", MARVIN_DATA_DIR=data), os.path.dirname(server)),
            "marvin-engine": (ENGINE_PORT, [ENGINE], dict(base, MARVIN_PORT=str(ENGINE_PORT), MARVIN_ORIGINAL_PORT=str(CHILD_PORT), MARVIN_RUST_DATA_DIR=data, MARVIN_ORIGINAL_SERVER=server), work),
        }
        bodies = {}
        for name, (port, argv, env, cwd) in sides.items():
            for run in range(3):
                for kind in ("cold", "warm"):
                    if kind == "cold" and os.path.exists(cache):
                        os.remove(cache)
                    # A new process each time, so a peak belongs to one listing.
                    child = subprocess.Popen(argv, env=env, cwd=cwd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                    try:
                        wait_for(port)
                        before = rss_mb(child.pid)
                        with Peak(child.pid) as peak:
                            ms, body = get(port, f"/api/sessions?projectId={PROJECT}")
                        again, _ = get(port, f"/api/sessions?projectId={PROJECT}")
                        print(f"{name:14} run {run + 1} {kind}: {ms:8.0f} ms, again {again:6.0f} ms, resident {before:5.0f} MB before, {peak.most:5.0f} MB peak")
                        bodies[name] = json.loads(body)
                    finally:
                        child.terminate()
                        child.wait()
                        time.sleep(1)
        for what, query in (("whole 132 MB session", ""), ("its last 200 turns", "&tail=200")):
            answers = []
            for name, (port, argv, env, cwd) in sides.items():
                child = subprocess.Popen(argv, env=env, cwd=cwd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                try:
                    wait_for(port)
                    with Peak(child.pid) as peak:
                        ms, body = get(port, f"/api/sessions/session-0000?projectId={PROJECT}{query}")
                    print(f"{name:14} {what}: {ms:6.0f} ms, {peak.most:5.0f} MB peak, {len(body) / 1e6:.0f} MB answered")
                    answers.append(json.loads(body))
                finally:
                    child.terminate()
                    child.wait()
                    time.sleep(1)
            print("answers equal:", answers[0] == answers[1])
        print("answers equal:", bodies["original"] == bodies["marvin-engine"], "rows:", len(bodies["original"].get("sessions", [])))
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()

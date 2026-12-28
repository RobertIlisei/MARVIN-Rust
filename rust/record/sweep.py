#!/usr/bin/env python3
"""The recorded requests on the original, over a fresh fixture: which route and
method pairs only ever fail there. Their successes are the bench's scenarios 57
and 58 and the turn scenarios before them. prompts.py uses `Server`.

Needs the original built; MARVIN_ORIGINAL_SERVER names its server.js.
"""

import http.client
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
ROOT = "/private/tmp/marvin-rust-fixture"
DATA = ROOT + "/home/data"
SERVER = os.environ.get("MARVIN_ORIGINAL_SERVER", REPO + "/sidecar/.next/standalone/sidecar/server.js")
TARGET = REPO + "/rust/target/debug/"
SANDBOX = '(version 1)(allow default)(deny network-outbound)(allow network-outbound (remote ip "localhost:*"))'

sys.path.insert(0, HERE)


def free_port():
    while True:
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            port = s.getsockname()[1]
        if port != 3030:
            return port


class Server:
    def __init__(self, kind, extra=None, program=None):
        subprocess.run(["sh", HERE + "/fixture.sh"], check=True, capture_output=True)
        node = shutil.which("node")
        self.port = free_port()
        env = {
            "HOME": ROOT + "/home", "TZ": "UTC", "LANG": "en_US.UTF-8", "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_AUTHOR_DATE": "2026-01-05T09:30:00Z", "GIT_COMMITTER_DATE": "2026-01-05T09:30:00Z",
            "PATH": f"{ROOT}/bin:{os.path.dirname(node)}:/usr/bin:/bin:/usr/sbin:/sbin",
            "MARVIN_CLAUDE_BIN": ROOT + "/bin/claude", "MARVIN_USE_HOST_CREDENTIALS": "0",
            "NEXT_TELEMETRY_DISABLED": "1", "MARVIN_TEST_STANDINS_ONLY": "1",
        }
        if program:
            env["MARVIN_CLAUDE_BIN"] = program
        env.update(extra or {})
        if kind == "original":
            env.update(PORT=str(self.port), HOSTNAME="127.0.0.1", NODE_ENV="production", NEXT_SHARP_PATH="", MARVIN_DATA_DIR=DATA)
            argv, cwd = [node, SERVER], os.path.dirname(SERVER)
        else:
            env.update(MARVIN_PORT=str(self.port), MARVIN_RUST_DATA_DIR=DATA, MARVIN_RUST_TURNS="rust",
                       MARVIN_RUST_ALLOW_TURNS="1", MARVIN_RUST_CLAUDE=program or ROOT + "/bin/claude")
            argv, cwd = [TARGET + "marvin-engine"], REPO
        self.log = open(f"{ROOT}/{kind}.log", "wb")
        self.child = subprocess.Popen(["/usr/bin/sandbox-exec", "-p", SANDBOX, *argv], env=env, cwd=cwd,
                                      stdout=self.log, stderr=self.log, stdin=subprocess.DEVNULL)
        self.confirm = ""
        deadline = time.monotonic() + 90
        while True:
            try:
                self.send({"method": "GET", "path": "/api/health"})
                return
            except OSError:
                if self.child.poll() is not None or time.monotonic() > deadline:
                    self.stop()
                    sys.exit(f"{kind} did not start: " + open(f"{ROOT}/{kind}.log").read()[-2000:])
                time.sleep(0.2)

    def send(self, case):
        headers = dict(case.get("headers", {}))
        if headers.get("x-marvin-supervisor-token") == "{boot-token}":
            with open(DATA + "/supervisor/token") as f:
                headers["x-marvin-supervisor-token"] = f.read().strip()
        if headers.get("x-marvin-confirmed") == "{confirm-token}":
            headers["x-marvin-confirmed"] = self.confirm
        body = case.get("body")
        c = http.client.HTTPConnection("127.0.0.1", self.port, timeout=60)
        try:
            c.request(case["method"], case["path"], body=None if body is None else body.encode(), headers=headers)
            answer = c.getresponse()
            stream = "event-stream" in (answer.headers.get("content-type") or "")
            text = "<stream>" if stream else answer.read().decode("utf-8", "replace")
            found = re.search(r'"token":"([^"]+)"', text)
            if found and case["path"].split("?")[0].endswith("/confirm"):
                self.confirm = found.group(1)
            return answer.status, text
        finally:
            c.close()

    def stop(self):
        """Only this object's own child."""
        if self.child.poll() is None:
            self.child.terminate()
            try:
                self.child.wait(20)
            except subprocess.TimeoutExpired:
                self.child.kill()
                self.child.wait()
        self.log.close()


def route(case):
    path = case["path"].split("?")[0]
    path = re.sub(r"/api/sessions/(?!(attention|close|interrupted|meta|plans|posture|resume|rewind|sync|watch)$)[^/]+$", "/api/sessions/[sessionId]", path)
    path = re.sub(r"/api/proxy/openrouter/.*", "/api/proxy/openrouter/[...path]", path)
    return f"{case['method']} {path}"


def run(kind, cases):
    server = Server(kind)
    try:
        out = []
        for case in cases:
            try:
                out.append(server.send(case))
            except (OSError, http.client.HTTPException) as e:
                out.append((0, type(e).__name__))
        return out
    finally:
        server.stop()


def recorded():
    with open(HERE + "/cases.jsonl") as f:
        return [json.loads(line) for line in f]


def main():
    """Which route and method pairs of the recording only fail."""
    cases = recorded()
    statuses = {}
    for case, (status, _) in zip(cases, run("original", cases)):
        statuses.setdefault(route(case), []).append(status)
    failing = sorted(k for k, v in statuses.items() if all(s == 0 or s >= 400 for s in v))
    print(len(statuses), "route and method pairs,", len(failing), "with only errors")
    for key in failing:
        print("  ", key, sorted(set(statuses[key])))


if __name__ == "__main__":
    main()

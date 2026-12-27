"""Two clients and more at once. Only outcomes that do not depend on who came
first are compared."""

import json
import os
import threading

import harness
from common import JSON


def world(side):
    for i in range(400):
        os.makedirs(os.path.join(side.work, f"p{i:03}"))
    side.git(side.work + "/p000", "init", "-q")


def together(side, calls):
    """Every call on its own connection, started at once."""
    results = [None] * len(calls)
    gate = threading.Barrier(len(calls))

    def go(i, method, path, headers, body):
        client = harness.Side(os.path.dirname(side.root), side.name, side.port, side.node_dir)
        gate.wait()
        results[i] = client.send(method, path, headers, body)
        client.close()

    threads = [threading.Thread(target=go, args=(i, *call)) for i, call in enumerate(calls)]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    return results


def post(side, path, body, token=None, method="POST"):
    headers = dict(JSON)
    if token:
        headers["x-marvin-confirmed"] = token
    return (method, path, headers, side.fill(json.dumps(body)).encode())


def listed(side):
    body = side.send("GET", "/api/projects", {}, None)[2]
    return sorted(side.scrub(p["workDir"].encode()) for p in json.loads(body)["projects"])


def run(diff, rng, count):
    sides = (diff.a, diff.b)
    round_ = 0
    while diff.count < count:
        round_ += 1
        first = (round_ * 8) % 392
        # Eight clients add eight projects at once: none may be lost.
        kept = []
        for side in sides:
            answers = together(side, [post(side, "/api/projects", {"workDir": "{R}/work/p%03d" % (first + i)})
                                      for i in range(8)])
            kept.append((sorted(a[0] for a in answers), listed(side)))
        diff.count += 16
        diff.same(f"projects added at once, round {round_}", kept[0], kept[1])
        work = "{R}/work/p%03d" % first
        # One token, four uses at once: exactly one gets through.
        outcomes = []
        for side in sides:
            with open(side.fill(work) + "/doomed", "w") as f:
                f.write("x")
            ask = post(side, "/api/files/write/confirm",
                       {"cwd": work, "op": {"kind": "delete-permanent", "paths": ["doomed"]}})
            token = json.loads(side.send(*ask)[2])["token"]
            body = {"cwd": work, "paths": ["doomed"], "mode": "permanent"}
            answers = together(side, [post(side, "/api/files/write/delete", body, token) for _ in range(4)])
            through = sum(a[0] == 200 for a in answers)
            outcomes.append((through, os.path.exists(side.fill(work) + "/doomed")))
        diff.count += 8
        diff.same(f"one file token at once, round {round_}", outcomes[0], outcomes[1])
        # The same reads from many clients.
        reads = []
        for side in sides:
            query = "?cwd=" + side.fill(work)
            answers = together(side, [("GET", "/api/files/tree" + query, {}, None) for _ in range(6)])
            reads.append(sorted((a[0], side.scrub(a[2])) for a in answers))
        diff.count += 12
        diff.same(f"trees at once, round {round_}", reads[0], reads[1])

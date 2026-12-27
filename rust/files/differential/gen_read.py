import json
import os
import time

import harness
import world as W
from common import csrf_headers


def world(side):
    W.build(side)


def query(rng, pairs):
    """Sometimes leave one out, double one or add a stranger."""
    pairs = list(pairs)
    roll = rng.random()
    if roll < 0.03 and pairs:
        pairs.pop(rng.randrange(len(pairs)))
    elif roll < 0.05 and pairs:
        pairs.append(rng.choice(pairs))
    elif roll < 0.06:
        pairs.insert(0, ("zz", "1"))
    return pairs


QUERIES = ["needle", "Needle", "NEEDLE", "need", "needle ", "  ", "", "a.*b", "need(le", "[", "-x",
           "--help", "é", "caf", "windows", "needle$", "^needle", "\\n", "manyx", "名", "\u2028",
           "no such thing", "x" * 3000, "a\0b", "\n", "^$", "needle|deep"]
GLOBS = ["", "*.ts", "*.ts,*.txt", "src/**", "!src/**", " *.md , ", ",,,", "[", "*.{ts,md}",
         "**/.marvin/**", "node_modules/**", "-g", "{R}/**"]


def one(rng):
    cwd = rng.choice(W.CWDS)
    kind = rng.randrange(100)
    if kind < 12:
        pairs = [("cwd", cwd)]
        if rng.random() < 0.5:
            pairs.append(("depth", rng.choice(["0", "1", "2", "3", "100", "-1", "1.5", "abc", "",
                                               " 2 ", "0x2", "Infinity", "1e1", "NaN", "-0"])))
        return harness.Req("GET", "/api/files/tree", query(rng, pairs))
    if kind < 40:
        return harness.Req("GET", "/api/files/content",
                           query(rng, [("cwd", cwd), ("path", W.target(rng))]))
    if kind < 60:
        return harness.Req("GET", "/api/files/raw",
                           query(rng, [("cwd", cwd), ("path", W.target(rng))]))
    if kind < 76:
        pairs = [("cwd", cwd), ("q", rng.choice(QUERIES))]
        for flag in ("caseSensitive", "wholeWord", "useRegex"):
            if rng.random() < 0.3:
                pairs.append((flag, rng.choice(["1", "1", "0", "true"])))
        if rng.random() < 0.3:
            pairs.append(("include", rng.choice(GLOBS)))
        return harness.Req("GET", "/api/files/search", query(rng, pairs))
    if kind < 84:
        return harness.Req("GET", "/api/files/status", query(rng, [("cwd", cwd)]))
    if kind < 98:
        body = {"cwd": cwd, "path": W.target(rng)}
        roll = rng.random()
        if roll < 0.03:
            body = rng.choice(["", "{", "null", "[]", "1", '{"cwd":1,"path":2}', '{"cwd":"{R}/work/proj"}'])
        return harness.Req("POST", "/api/files/reveal", headers=csrf_headers(rng), body=body)
    return harness.Req(rng.choice(["POST", "PUT", "DELETE", "OPTIONS", "HEAD"]),
                       "/api/files/" + rng.choice(["tree", "content", "raw", "search", "status"]),
                       [("cwd", cwd), ("path", "src/main.ts")], headers=csrf_headers(rng))


def normal(view):
    """rg answers in whatever order its threads finish."""
    status, headers, body = view
    try:
        value = json.loads(body)
        value["results"].sort(key=lambda r: r["file"])
        if value["truncated"]:
            value["results"] = len(value["results"])
        body = json.dumps(value, ensure_ascii=False, separators=(",", ":")).encode("utf-8", "surrogatepass")
    except (ValueError, KeyError, TypeError):
        pass
    return status, headers, body


def run(diff, rng, count):
    for i in range(count):
        req = one(rng)
        diff.send(req, normal=normal if req.path == "/api/files/search" else None)
    time.sleep(1)

    def opened(side):
        try:
            with open(side.home + "/opened", "rb") as f:
                return sorted(side.scrub(f.read()).split(b"\n"))
        except FileNotFoundError:
            return []

    diff.same("what was revealed", opened(diff.a), opened(diff.b))
    print("   revealed:", len(opened(diff.a)))
    diff.same("the project afterwards", harness.snapshot(diff.a, diff.a.work + "/proj/src"),
              harness.snapshot(diff.b, diff.b.work + "/proj/src"))

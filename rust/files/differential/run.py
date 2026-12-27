#!/usr/bin/env python3
"""usage: run.py BASE [--count N] [--seed S] [--groups projects,read,write,git]

MARVIN_ORIGINAL_SERVER is the built original; MARVIN_ENGINE_BIN the front door.
BASE is an empty or missing folder, removed afterwards."""

import argparse
import importlib
import os
import random
import shutil
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import harness

parser = argparse.ArgumentParser()
parser.add_argument("base")
parser.add_argument("--count", type=int, default=5000)
parser.add_argument("--seed", type=int, default=1)
parser.add_argument("--groups", default="projects,read,write,git,race")
parser.add_argument("--port", type=int, default=3410)
parser.add_argument("--keep", action="store_true")
args = parser.parse_args()

server = os.environ["MARVIN_ORIGINAL_SERVER"]
engine = os.environ.get("MARVIN_ENGINE_BIN", os.path.join(harness.REPO, "rust/target/debug/marvin-engine"))
node = shutil.which("node")
base = os.path.realpath(args.base)
total, failed, explained = 0, 0, {}

for group in args.groups.split(","):
    harness.clean(base)
    a = harness.Side(base, "a", args.port, os.path.dirname(node))
    b = harness.Side(base, "b", args.port + 1, os.path.dirname(node))
    module = importlib.import_module("gen_" + group)
    diff = harness.Diff(a, b)
    try:
        for side in (a, b):
            side.build()
            module.world(side)
        a.start([node, "--max-old-space-size=4096", server], os.path.dirname(server),
                {"PORT": str(a.port), "HOSTNAME": "127.0.0.1", "NODE_ENV": "production",
                 "NEXT_SHARP_PATH": "", "MARVIN_DATA_DIR": a.data})
        b.start([engine], harness.REPO,
                {"MARVIN_PORT": str(b.port), "MARVIN_ORIGINAL_PORT": str(args.port + 2),
                 "MARVIN_RUST_DATA_DIR": b.data, "MARVIN_ORIGINAL_SERVER": server,
                 **getattr(module, "ENGINE_ENV", {})})
        module.run(diff, random.Random(args.seed), args.count)
        status = b.send("GET", "/api/_rust/status", {}, None)[2]
    finally:
        a.stop()
        b.stop()
    total += diff.count
    failed += len(diff.differences)
    for why, n in diff.explained.items():
        explained[why] = explained.get(why, 0) + n
    print(f"== {group}: {diff.count} requests, {len(diff.differences)} unexplained")
    for route, codes in sorted(diff.statuses.items()):
        print(f"   {route}: {dict(sorted(codes.items()))}")
    print("   engine:", status.decode()[:120])
    for what, one, two in diff.differences[:int(os.environ.get('SHOW', '8'))]:
        print("--", what[:600])
        x, y = repr(one), repr(two)
        at = next((i for i in range(min(len(x), len(y))) if x[i] != y[i]), min(len(x), len(y)))
        start = max(0, at - 250)
        print("   original:", x[start:at + 250])
        print("   rust    :", y[start:at + 250])
    if not args.keep:
        harness.clean(base)

print(f"TOTAL {total} requests, {failed} unexplained, explained: {explained}")
sys.exit(1 if failed else 0)

#!/usr/bin/env python3
"""A stand-in for the graphify program: what it prints follows from its arguments alone."""

import hashlib
import json
import random
import sys

args = sys.argv[1:]
if args == ["--version"]:
    print("graphify 0.9.131")
    sys.exit(0)
command = args[0] if args else ""
seed = int(hashlib.sha1("\0".join(args).encode("utf-8", "replace")).hexdigest()[:12], 16)
r = random.Random(seed)
FILES = ["src/api/upload.ts", "src/web/page.tsx", "src/core/cache.ts", "./src/core/retry.ts", "lib/x.py", "src/api/ünï.ts", "api/a.b/c"]
NAMES = ["retry", "upload", "Cache", "get", "parse", "été", "Queue", "drain"]


def label():
    n = r.choice(NAMES)
    return r.choice([f"{n}()", f".{n}()", n, n.title(), f".{n.title()}()", "", "a b", "x.y()"])


def rows():
    out = []
    for _ in range(r.choice([0, 1, 2, 5, 12, 50])):
        indent = r.choice(["", "", "  ", "    ", "\t"])
        tail = r.choice([f"  {label()}", f" {label()} ", "", f"  {label()}\r"])
        out.append(f"{indent}{r.choice(FILES)}:{r.randint(1, 400)}{tail}")
    return out


def fail():
    k = r.random()
    if k < 0.04:
        sys.stderr.write("error: unknown command '%s'\n" % command)
        sys.exit(2)
    if k < 0.09:
        sys.stderr.write("Traceback (most recent call last):\n  ModuleNotFoundError: No module named 'anyio'\n")
        sys.exit(1)
    if k < 0.13:
        print("partial answer on stdout")
        sys.stderr.write("warning: something é\n")
        sys.exit(r.choice([1, 3, 5]))


fail()
k = r.random()
if command == "callers":
    if k < 0.12:
        said = f"ambiguous: '{args[1]}' matches {r.randint(2, 30)} definitions; retry with:\n" + "".join(f"  {r.choice(FILES)}:{i}\n" for i in range(r.choice([2, 14])))
        (sys.stdout if r.random() < 0.5 else sys.stderr).write(said)
        sys.exit(3)
    if k < 0.2:
        (sys.stdout if r.random() < 0.5 else sys.stderr).write(f"no match for {args[1]}; try graphify query\n")
        sys.exit(4)
    out = rows()
    if r.random() < 0.3:
        out.append(r.choice(["rg agrees", "rg found 3 call line(s) the graph lacks", "rg\tother"]))
        out.append("src/api/upload.ts:9  not()")
    print("\n".join(out))
elif command == "outline":
    out = []
    for _ in range(r.choice([0, 3, 6, 20])):
        out.append(f"{args[1]}:{r.randint(1, 99)}  {label()}")
    print("\n".join(out))
elif command == "god-nodes" and "--json" in args:
    if k < 0.2:
        print("not json")
    else:
        stems = ["src_api_upload", "src_web_page", "src_core_cache", "lib_x"]
        print(json.dumps([{"id": f"{r.choice(stems)}_{r.choice(NAMES)}".lower(), "label": label()} for _ in range(12)] + [{"id": 1}]))
elif command == "cycles":
    if k < 0.15:
        print("")
    else:
        root = r.choice(["web/src/", "", "a/b/c/", "x/"])
        lines = [f"{r.randint(1, 90)} import cycle(s):"]
        for _ in range(r.choice([0, 1, 3, 40, 300])):
            lines.append("  " + " -> ".join(f"{root}{r.choice(FILES).strip('./')}" for _ in range(r.randint(2, 6))) + r.choice(["", "  ", " >"]))
        print("\n".join(lines))
else:
    if k < 0.1:
        sys.stderr.write("on stderr only\n")
    elif k < 0.15:
        pass
    else:
        cwd_free = [a for a in args]
        print("  " + " | ".join(cwd_free) + "  \n\nsecond line é 🚀")

#!/usr/bin/env python3
"""Time and memory of loading and searching one graph, the original beside the port.

    python3 perf.py <work folder>

`REAL_GRAPHIFY_OUT` names the graphify-out folder to copy and measure.
"""

import os
import shutil
import statistics
import subprocess
import sys
import time

import drive


def rss_mb(pid):
    return int(subprocess.check_output(["ps", "-o", "rss=", "-p", str(pid)]).split()[0]) / 1024


def measure(kind, env, root):
    side = drive.Side(kind, env)

    def tool(name, args):
        start = time.perf_counter()
        answer = side.ask({"op": "tool", "root": root, "cwd": root, "name": name, "args": args})
        assert "ok" in answer, answer
        return (time.perf_counter() - start) * 1000

    # Started and past its imports before anything is timed.
    side.ask({"op": "tokens", "text": "x"})
    time.sleep(1)
    out = {"idle MB": rss_mb(side.child.pid)}
    out["first search (load) ms"] = tool("graph_search", {"query": "session worktree"})
    out["held after load MB"] = rss_mb(side.child.pid)
    for label, name, args in [
        ("search", "graph_search", {"query": "plan spine step"}),
        ("neighbors", "graph_neighbors", {"node": "classifyToolCall"}),
        ("path", "graph_path", {"from": "classifyToolCall", "to": "runTurn"}),
        ("summary", "graph_summary", {}),
    ]:
        out[f"{label} ms (median of 20)"] = statistics.median(tool(name, args) for _ in range(20))
    out["first affected (index) ms"] = tool("graph_affected", {"symbol": "classifyToolCall", "depth": 2})
    out["affected ms (median of 20)"] = statistics.median(tool("graph_affected", {"symbol": "classifyToolCall", "depth": 2}) for _ in range(20))
    out["after all calls MB"] = rss_mb(side.child.pid)
    # The graph is held for 60 s, then let go.
    time.sleep(70)
    out["70 s later MB"] = rss_mb(side.child.pid)
    side.close()
    return out


def main():
    work = os.path.abspath(sys.argv[1])
    env = drive.environment(work)
    env["MARVIN_GRAPH_INPROC_MAX_MB"] = "240"
    root = os.path.realpath(work) + "/real"
    shutil.copytree(os.environ["REAL_GRAPHIFY_OUT"], os.path.join(root, "graphify-out"), ignore=shutil.ignore_patterns("*.html"), dirs_exist_ok=True)
    a, b = measure("original", env, root), measure("port", env, root)
    print(f"{'':32}{'original':>10}{'port':>10}")
    for key in a:
        print(f"{key:32}{a[key]:10.1f}{b[key]:10.1f}")


if __name__ == "__main__":
    main()

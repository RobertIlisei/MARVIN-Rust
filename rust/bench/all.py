#!/usr/bin/env python3
"""Every scenario, the original against the Rust engine, in one table.

    python3 rust/bench/all.py prepare | run [ids]

Needs debug builds of marvin-bench, marvin-engine and fake-claude;
`MARVIN_BENCH_ENGINE` names another build of marvin-engine. Each part has
its own fixture folder (`MARVIN_BENCH_ROOT` plus its number); ports are free
ones. `MARVIN_BENCH_ORIGINAL` names the built source of the original.
"""

import contextlib, json, os, re, subprocess, sys, threading, time

RUST = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ROOT = os.environ.get("MARVIN_BENCH_ROOT", "/private/tmp/marvin-bench")
PARTS = [
    [1, 2, 3, 4, 5, 6, 7, 8, 9, 11, 12, 13, 14, 15, 16, 17, 19, 21, 22, 23],
    [24, 26, 27, 28, 29, 30, 31, 32, 33, 35, 36, 38, 39, 40, 41, 42, 43, 51, 52, 53, 57, 58],
]
ALONE = [10, 18, 20, 25, 34, 37, 44, 45, 46, 47, 48, 49, 50, 54, 55, 56, 59]
PAUSE = 10


SHORT = threading.Lock()


def free_percent():
    out = subprocess.run(["memory_pressure"], capture_output=True, text=True).stdout
    return int(re.findall(r"(\d+)%", out.strip().splitlines()[-1])[0])


def memory_turn():
    """Below 40 % free, one scenario at a time."""
    return SHORT if free_percent() < 40 else contextlib.nullcontext()


def bench(root, *args):
    env = dict(os.environ, MARVIN_BENCH_ROOT=root)
    return subprocess.run([f"{RUST}/target/debug/marvin-bench", *args], env=env, capture_output=True, text=True)


def spec(root):
    engine = os.environ.get("MARVIN_BENCH_ENGINE", f"{RUST}/target/debug/marvin-engine")
    command = (f"MARVIN_PORT=$PORT MARVIN_RUST_TURNS=rust MARVIN_RUST_ALLOW_TURNS=1 "
               f"MARVIN_RUST_CLAUDE={RUST}/target/debug/fake-claude exec {engine}")
    path = f"{root}/rust.json"
    with open(path, "w") as f:
        json.dump({"name": "rust", "command": ["/bin/sh", "-c", command], "cwd": f"{root}/engine/sidecar"}, f)
    return path


def roots():
    return [f"{ROOT}-{n}" for n in range(1, len(PARTS) + 1)]


def scenarios(root, ids, against, rows):
    for number in ids:
        with memory_turn():
            done = bench(root, "run", str(number), "--against", against, "--show", f"{root}/show")
        lines = (done.stdout + done.stderr).splitlines()
        head = next((i for i, l in enumerate(lines) if re.match(rf"\s*{number}\s", l)), None)
        if head is None:
            rows[number] = ("?", "ERROR", " ".join(lines[-3:]))
        else:
            _, name, verdict = lines[head].split()[:3]
            detail = [l.strip() for l in lines[head + 1:] if l.startswith("     ")]
            rows[number] = (name, verdict, " | ".join(detail)[:300])
        print(f"{number:>3} {rows[number][1]}", flush=True)
        time.sleep(PAUSE)


def main():
    if sys.argv[1:2] == ["prepare"]:
        for root in roots():
            done = bench(root, "prepare")
            print(done.stdout.strip() or done.stderr.strip())
            if done.returncode:
                sys.exit(done.returncode)
        return
    assert sys.argv[1:2] == ["run"], __doc__
    only = {int(n) for n in sys.argv[2].split(",")} if sys.argv[2:] else None
    with open(f"{RUST}/bench/known.json") as f:
        known = json.load(f)
    if known.pop("agents", None):
        os.environ["MARVIN_BENCH_SEARCH_AGENTS"] = "1"
    known = {int(k): v for k, v in known.items()}
    rows, started = {}, time.time()
    chosen = lambda ids: [n for n in ids if only is None or n in only]
    parts = [threading.Thread(target=scenarios, args=(r, chosen(ids), spec(r), rows))
             for r, ids in zip(roots(), PARTS)]
    for part in parts:
        part.start()
    for part in parts:
        part.join()
    first = roots()[0]
    scenarios(first, chosen(ALONE), spec(first), rows)

    print("\n  # scenario                             result        reason")
    bad = 0
    for number, (name, verdict, detail) in sorted(rows.items()):
        reason = ""
        if verdict == "equal":
            result = "equal"
        elif verdict == "KNOWN":
            result, reason = "known failure", detail
        else:
            result = "skipped" if verdict == "SKIP" else "different"
            if number in known:
                reason = f"{known[number]} [seen: {detail[:200]}]"
            else:
                reason = detail if verdict == "SKIP" else ""
            if not reason:
                bad += 1
                reason = f"UNEXPLAINED: {detail}"
        print(f"{number:>3} {name:<36} {result:<13} {reason}")
    print(f"\n{len(rows)} scenarios, {bad} unexplained, {time.time() - started:.0f} s")
    sys.exit(1 if bad else 0)


main()

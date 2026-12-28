#!/usr/bin/env python3
"""What the stand-in program is given for skill discovery and for a commit
message, by the original and by the engine, on generated projects.

    prompts.py [projects] [seed]

The original is a copy of the build whose bundled program is the stand-in
(`MARVIN_BENCH_ROOT=<folder> marvin-bench prepare`); MARVIN_ORIGINAL_SERVER
names its server.js.
"""

import json
import os
import random
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import sweep  # noqa: E402

STAND_IN = sweep.TARGET + "fake-claude"
CAPTURE = sweep.ROOT + "/capture.jsonl"
WORDS = ["kestrel", "ledger", "Ünicode", "😀", "a b", "x.y", "<tag>", "`tick`", "  pad", "end  ", "\u00a0", "@docs/x.md", "${v}", "%s", "\\n"]


def text(r, n):
    return " ".join(r.choice(WORDS) for _ in range(n))


def git(folder, *args):
    env = {"PATH": "/usr/bin:/bin", "HOME": sweep.ROOT + "/home", "GIT_CONFIG_NOSYSTEM": "1",
           "GIT_AUTHOR_DATE": "2026-01-05T09:30:00Z", "GIT_COMMITTER_DATE": "2026-01-05T09:30:00Z"}
    subprocess.run(["git", "-C", folder, *args], check=True, capture_output=True, env=env)


def write(folder, name, content):
    path = os.path.join(folder, name)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as f:
        f.write(content)


def project(r, i):
    """A project with something for every part of both prompts."""
    folder = f"{sweep.ROOT}/gen/p{i}"
    os.makedirs(folder)
    for n in range(r.choice([0, 2, 5, 70])):
        name = r.choice(["src", "docs", "node_modules", "target", ".hidden", "Zed", "alpha", "é", "file"]) + str(n)
        if r.random() < 0.5:
            write(folder, name + "/k", "k")
        else:
            write(folder, name + ".txt", "k")
    if r.random() < 0.6:
        deps = {r.choice(["next", "react", "stripe", "express", "vitest", "tailwindcss", "prisma"]): "1" for _ in range(3)}
        write(folder, "package.json", json.dumps({"dependencies": deps}))
    for name in r.sample(["Cargo.toml", "pom.xml", "go.mod", "requirements.txt", "Dockerfile"], r.randint(0, 2)):
        write(folder, name, text(r, 5))
    size = r.choice([None, 0, 20, 3000, 12000, 40000])
    if size is not None:
        write(folder, ".marvin/memory.md", text(r, size)[: r.choice([10**7, 32767, 32768, 32769])])
    repo = r.random() < 0.9
    if repo:
        git(folder, "init", "-q", "-b", "main")
        git(folder, "config", "user.name", "t")
        git(folder, "config", "user.email", "t@x")
        write(folder, "base.txt", "one\ntwo\n")
        git(folder, "add", "-A")
        for n in range(r.choice([0, 1, 3, 25])):
            git(folder, "commit", "-q", "--allow-empty", "-m", text(r, r.randint(1, 8)).strip() or "c")
        kind = r.choice(["small", "small", "large", "huge", "nothing", "boundary"])
        if kind == "small":
            write(folder, "base.txt", "one\n" + text(r, 30) + "\n")
        elif kind == "large":
            write(folder, "base.txt", text(r, 25000) + "\n")
        elif kind == "huge":
            write(folder, "base.txt", ("y" * 99 + "\n") * 30000)
        elif kind == "boundary":
            write(folder, "base.txt", "😀" * r.randint(29900, 30100) + "\n")
        if kind != "nothing":
            git(folder, "add", "-A")
    listed = sweep.DATA + "/projects.json"
    with open(listed) as f:
        known = json.load(f)
    known["projects"].append({"id": f"gen-{i}", "name": f"gen-{i}", "workDir": folder, "createdAt": "2026-01-05T10:00:00.000Z", "lastUsedAt": None})
    write(sweep.DATA, "projects.json", json.dumps(known))
    return folder, repo


def given():
    """Every request to the program: its arguments and what it read."""
    out = []
    try:
        with open(CAPTURE, encoding="utf-8") as f:
            rows = [json.loads(line) for line in f]
    except FileNotFoundError:
        return out
    os.remove(CAPTURE)
    for row in rows:
        if "argv" in row:
            out.append({"argv": row["argv"], "stdin": []})
        else:
            message = json.loads(row["stdin"])
            if message.get("type") == "user":
                out[-1]["stdin"].append(message["message"])
            elif message.get("request", {}).get("subtype") == "initialize":
                request = message["request"]
                out[-1]["stdin"].append({k: request.get(k) for k in ("systemPrompt", "appendSystemPrompt", "agents")})
    return [o for o in out if o["argv"] not in (["--version"], ["-v"])]


def prompt_of(calls):
    """The text the model would be asked, wherever it travelled."""
    out = []
    for call in calls:
        argv = call["argv"]
        for flag in ("-p", "--print"):
            if flag in argv and argv.index(flag) + 1 < len(argv) and not argv[argv.index(flag) + 1].startswith("--"):
                out.append(argv[argv.index(flag) + 1])
        for message in call["stdin"]:
            content = message.get("content")
            if isinstance(content, str):
                out.append(content)
            elif content:
                out += [b.get("text", "") for b in content]
    return out


def ask(kind, count, seed):
    server = sweep.Server(kind, {"FAKE_CLAUDE_CAPTURE": CAPTURE, "ANTHROPIC_API_KEY": "sk-ant-test-not-a-key"}, STAND_IN)
    try:
        r = random.Random(seed)
        out = []
        for i in range(count):
            folder, repo = project(r, i)
            given()
            for path, body in (("/api/skills/discover", {"workDir": folder}), ("/api/git/commit-message", {"cwd": folder}), ("/api/git/commit-message", {"cwd": folder, "amend": True})):
                case = {"method": "POST", "path": path, "headers": {"x-marvin-client": "1", "content-type": "application/json"}, "body": json.dumps(body)}
                status, _ = server.send(case)
                out.append((i, path, "amend" in body, status, given()))
        return out
    finally:
        server.stop()


def main():
    count = int(sys.argv[1]) if len(sys.argv) > 1 else 40
    seed = int(sys.argv[2]) if len(sys.argv) > 2 else 1
    a, b = ask("original", count, seed), ask("engine", count, seed)
    differ, prompts, argvs = 0, 0, set()
    for x, y in zip(a, b):
        p, q = prompt_of(x[4]), prompt_of(y[4])
        prompts += len(p)
        for one, two in zip(x[4], y[4]):
            argvs.add((x[1], tuple(sorted(set(one["argv"]) - set(two["argv"]))), tuple(sorted(set(two["argv"]) - set(one["argv"])))))
        if p != q or (x[3] < 300) != (y[3] < 300) and not p:
            differ += 1
            if differ <= 5:
                at = next((n for n, (c, d) in enumerate(zip("".join(p), "".join(q))) if c != d), min(len("".join(p)), len("".join(q))))
                print(f"project {x[0]} {x[1]} amend={x[2]} original {x[3]} engine {y[3]} at {at}\n  {''.join(p)[max(at - 80, 0):at + 120]!r}\n  {''.join(q)[max(at - 80, 0):at + 120]!r}")
    print(f"requests {len(a)}, prompts compared {prompts}, differences {differ}")
    for path, only_original, only_engine in sorted(argvs):
        if only_original or only_engine:
            print("  arguments", path, "only original", [v[:80] for v in only_original][:8], "only engine", [v[:80] for v in only_engine][:8])


main()

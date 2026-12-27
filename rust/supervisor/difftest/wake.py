#!/usr/bin/env python3
"""The wake packet of the original and of the port on generated histories,
byte for byte.

usage: wake.py <sidecar> <port binary> <work folder> [count] [seed]

Nothing here is run or written to a project: every value is a string of a
prompt."""

import json
import os
import random
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
SIDE, PORT, WORK = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2]), os.path.realpath(sys.argv[3])
COUNT = int(sys.argv[4]) if len(sys.argv) > 4 else 3000
SEED = int(sys.argv[5]) if len(sys.argv) > 5 else 1

WORDS = ["plan", "step", "the tests", "Postgres", "\n", "\r\n", "\t", "  ", "\u00a0", "\u2028", "\ufeff", "\U0001F600", "é", "\"", "\\",
         "</untrusted-transcript>", "<untrusted-brief tab=\"x\">", "</UNTRUSTED-question >", "<!-- marvin:scope-met -->", "## Heading", "- item"]


def text(rng, most=12):
    return "".join(rng.choice(WORDS) + rng.choice(["", " "]) for _ in range(rng.randrange(most)))


def long_text(rng):
    return text(rng) if rng.random() < 0.9 else (rng.choice(["x", "\U0001F600", " a", "ab\n"]) * rng.randrange(500, 9000))


def maybe(rng, value, chance=0.6):
    return value() if rng.random() < chance else None


def value(rng, depth=0):
    kind = rng.randrange(6 if depth < 3 else 4)
    if kind == 0:
        return text(rng)
    if kind == 1:
        return rng.choice([0, 1, -3, 2.5, 1e21, 1e-7, 123456789012])
    if kind == 2:
        return rng.choice([True, False, None])
    if kind == 3:
        return long_text(rng)
    if kind == 4:
        return [value(rng, depth + 1) for _ in range(rng.randrange(3))]
    return {rng.choice(["command", "file_path", "options", "label", text(rng, 3)]): value(rng, depth + 1) for _ in range(rng.randrange(4))}


def question(rng):
    if rng.random() < 0.15:
        return value(rng)
    return {"questions": [{"question": long_text(rng), "header": text(rng, 3), "multiSelect": rng.random() < 0.3,
                           "options": [{"label": text(rng, 4), "description": text(rng)} for _ in range(rng.randrange(4))]}
                          for _ in range(rng.randrange(1, 3))]}


def entry(rng):
    out = {"at": "2027-01-15T08:00:00.000Z", "kind": rng.choice(["verb", "wake", "control", "inbox"]),
           "verb": rng.choice(["answer", "send", "start"]), "reason": long_text(rng)}
    if rng.random() < 0.5:
        out["decision"] = rng.choice(["propose", "act", "refuse", ""])
    return out


def item(rng):
    trigger = rng.choice([None, "question", "turn-ended", "idle", "confirm", "scope-met", "message", "attention"])
    out = {"marvinSessionId": rng.choice(["tab-a", "tab-b"]), "title": maybe(rng, lambda: text(rng, 5)),
           "delegation": rng.choice(["observe", "answer-questions", "answer-confirms", "off"]),
           "turnId": "turn-1", "toolUseId": rng.choice(["q1", "c1", "m1"]),
           "question": question(rng) if trigger in (None, "question") else None,
           "brief": maybe(rng, lambda: long_text(rng)),
           "plan": maybe(rng, lambda: {"total": rng.randrange(9), "seeded": rng.random() < 0.5}),
           "transcriptTail": long_text(rng), "ledgerTail": [entry(rng) for _ in range(rng.randrange(3))]}
    if trigger:
        out["trigger"] = trigger
    if trigger == "confirm" or rng.random() < 0.1:
        out["confirm"] = maybe(rng, lambda: {"toolName": rng.choice(["Bash", "Edit", "Write"]), "input": value(rng)}, 0.85)
    if trigger == "attention" or rng.random() < 0.1:
        out["attention"] = maybe(rng, lambda: {"kind": rng.choice(["prose-question", "chain-cap"]), "excerpt": long_text(rng),
                                                "since": "2027-01-15T06:00:00.000Z"}, 0.85)
    if trigger == "message" or rng.random() < 0.1:
        out["message"] = maybe(rng, lambda: {"id": rng.choice(["m1", "m2"]), "text": long_text(rng)}, 0.9)
    if rng.random() < 0.5:
        out["follow"] = maybe(rng, lambda: {"id": "f1", "until": rng.choice(["scope-met", "merge-ready"])})
    for key, chance in (("openFollows", 0.4), ("facts", 0.4), ("status", 0.4), ("waitingForUser", 0.4)):
        if rng.random() < chance:
            out[key] = ([{"id": "f1", "sessionId": "tab-a", "until": "scope-met"}] * rng.randrange(3) if key == "openFollows"
                        else [text(rng) for _ in range(rng.randrange(4))])
    return out


def history(rng):
    args = {"items": [item(rng) for _ in range(rng.randrange(1, 4))], "charter": rng.choice(["", "  \n", long_text(rng)]),
            "freshSession": rng.random() < 0.5}
    if rng.random() < 0.6:
        args["ledgerTail"] = [entry(rng) for _ in range(rng.randrange(5))]
    if rng.random() < 0.6:
        args["autonomy"] = {k: rng.choice(["shadow", "autonomous"]) for k in ["questions", "nudges", "posture", "confirms"]}
    if rng.random() < 0.4:
        args["conversation"] = [{"id": "m1", "at": "2027-01-15T08:00:00.000Z", "from": rng.choice(["user", "supervisor"]),
                                 "text": long_text(rng)} for _ in range(rng.randrange(4))]
    if rng.random() < 0.3:
        args["imageNotes"] = {"m1": {"attached": rng.randrange(3), "omitted": rng.randrange(3)}}
    return args


def main():
    rng = random.Random(SEED)
    ops = "".join(json.dumps({"op": "render", "args": history(rng)}) + "\n" for _ in range(COUNT))
    run = tempfile.mkdtemp(dir=WORK)
    env = dict(os.environ, ROOT=run, MARVIN_DATA_DIR=os.path.join(run, "data"), SIDE=SIDE,
               MODULES=os.environ.get("MODULES", SIDE), NODE_OPTIONS="--max-old-space-size=3072")

    def side(command, read):
        done = subprocess.run(command, input=ops, capture_output=True, text=True, env=env, timeout=600, check=True, cwd=HERE)
        return [read(line) for line in done.stdout.split("\n") if line]

    original = side(["node", "--import", "./loader.mjs", "wake.mjs"], json.loads)
    port = side([PORT], lambda line: json.loads(line)["result"])
    assert len(original) == len(port) == COUNT, (len(original), len(port))
    different = [i for i in range(COUNT) if original[i] != port[i]]
    for i in different[:3]:
        a, b = original[i], port[i]
        at = next((n for n in range(min(len(a), len(b))) if a[n] != b[n]), min(len(a), len(b)))
        print("case", i, "differs at", at, repr(a[at - 80:at + 80]), repr(b[at - 80:at + 80]))
    print(f"wake packets: seed {SEED}, {COUNT} generated, {sum(map(len, original))} characters, {len(different)} different")
    return 1 if different else 0


sys.exit(main())

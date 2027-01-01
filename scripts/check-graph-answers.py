#!/usr/bin/env python3
"""Checks what MARVIN's graph tools answer, for a new version of graphify.

    python3 scripts/check-graph-answers.py
    python3 scripts/check-graph-answers.py --graphify NEW/bin/graphify --graphify OLD/bin/graphify

Works on a copy of this repository in a temporary folder, without a network
and without a model. For each graphify it builds the code graph and asks:

  forms      a small invented project: constructor, several calls on one link,
             mutual calls, a call only the text shows, the tests of a
             component that stand in another folder
  questions  fixed questions about this repository, with the right answers
  documents  the line of a heading in the document graph, and one section read
             from the file after it changed
  callers    functions picked at random: every line that calls them, against a
             text search made here and now

Nothing is compared with a number from an earlier run. The exit code is 1 when
an answer is wrong or when a call that the text search finds is missing.
"""

from __future__ import annotations

import argparse
import json
import os
import random
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent

# --- The invented project ----------------------------------------------------

FORMS = {
    "queue.ts": "export class Queue {\n  constructor(size: number) {}\n  push(n: number) {}\n}\n",
    "use.ts": (
        'import { Queue } from "./queue";\n'
        "export function makeQueue() {\n"
        "  const a = new Queue(1);\n"
        "  const b = new Queue(2);\n"
        "  return [a, b];\n"
        "}\n"
    ),
    "store.py": "class Store:\n    def __init__(self, size):\n        self.size = size\n",
    "shop.py": "from store import Store\n\n\ndef open_shop():\n    return Store(3)\n",
    "turns.py": (
        "def even(n):\n    return n == 0 or odd(n - 1)\n\n\n"
        "def odd(n):\n    return n != 0 and even(n - 1)\n"
    ),
    "web/profile/Dialog.tsx": "export function Dialog({ open }: { open: boolean }) {\n  return open ? <div /> : null;\n}\n",
    "web/profile/index.ts": 'export { Dialog } from "./Dialog";\n',
    "web/account/flows.test.tsx": (
        'import { render } from "@testing-library/react";\n'
        'import { Dialog } from "../profile";\n\n'
        "const wrap = (ui: JSX.Element) => render(<div>{ui}</div>);\n\n"
        'it("shows it", () => {\n  wrap(<Dialog open />);\n});\n'
    ),
    "web/pages/Page.tsx": (
        'import { Dialog } from "../profile/Dialog";\n\n'
        "export default function Page() {\n  return <Dialog open />;\n}\n"
    ),
    "web/pages/Page.test.tsx": 'import Start from "./Page";\n\nit("starts", () => {\n  render(<Start />);\n});\n',
    "src/lib.rs": (
        "pub fn stored(n: u8) -> u8 {\n    n\n}\n\n"
        "pub fn twice() -> u8 {\n    let a = stored(1);\n    let b = stored(2);\n    a + b\n}\n\n"
        "pub fn hidden() {\n    assert_eq!(crate::stored(3), 3);\n}\n"
    ),
}

FORM_QUESTIONS = [
    ("a constructor is a call of its class", "Queue", ["use.ts:L3", "L4"]),
    ("a Python constructor too", "Store", ["shop.py:L5"]),
    ("mutual calls, one way", "odd", ["even() — turns.py:L2"]),
    ("mutual calls, the other way", "even", ["odd() — turns.py:L6"]),
    ("every place on one link, and one in a macro", "stored", ["src/lib.rs:L6", "L7", "L12"]),
]

# (what is asked, the tool, its arguments, what the answer must hold)
TEST_QUESTIONS = [
    ("a change names the tests that render it", "graph_change_impact", {"files": ["web/profile/Dialog.tsx"]},
     ["Tests to run: 2 file(s)", "web/account/flows.test.tsx:L2,L7",
      "web/pages/Page.test.tsx:L1 (through web/pages/Page.tsx)"]),
    ("the tests of a component", "graph_lookup", {"kind": "tests", "target": "Dialog"},
     ["web/account/flows.test.tsx", "web/pages/Page.test.tsx"]),
]

# --- Fixed questions about this repository -----------------------------------
# (what is asked, the tool, its arguments, what the answer must hold). Files and
# names, never line numbers. A question whose subject is gone is reported.

QUESTIONS = [
    ("who calls resolve_graph_root", "graph_affected", {"symbol": "resolve_graph_root"},
     ["rust/graph/src/mcp.rs", "rust/graph/tests/refresh.rs"]),
    ("who uses graphify_env", "graph_affected", {"symbol": "graphify_env"},
     ["rust/graph/src/refresh.rs", "rust/graph/src/stale.rs", "rust/graph/src/terse.rs"]),
    ("what breaks if date_parse changes", "graph_affected", {"symbol": "date_parse"},
     ["rust/base/src/js.rs", "rust/base/src/tz.rs", "Also mentioned here"]),
    ("which tests cover detect_refusal", "graph_lookup", {"kind": "tests", "target": "detect_refusal"},
     ["rust/graph/tests/stale_guard.rs"]),
    ("who calls refreshSessions", "graph_affected", {"symbol": "refreshSessions"},
     ["macos/MARVIN/"]),
    ("who implements TurnHost", "graph_lookup", {"kind": "implements", "target": "TurnHost"},
     ["rust/turns/src/orch.rs", "rust/runner/tests/gate.rs"]),
    ("where MIN_VERSION is defined", "graph_lookup", {"kind": "def", "target": "MIN_VERSION"},
     ["rust/graph/src/graphify.rs"]),
    ("which packages depend on marvin-graph", "graph_lookup", {"kind": "depends_on", "target": "marvin-graph"},
     ["marvin-runner", "marvin-hooks", "marvin-context"]),
    ("where reads without the graph are counted", "graph_search", {"query": "graph drift check"},
     ["rust/hooks/src/design.rs"]),
    ("where the search over names is", "graph_search", {"query": "`words_of` names split into words"},
     ["rust/graph/src/search.rs"]),
]

# --- A text search of its own ------------------------------------------------

DEFINES = {
    ".rs": r"\bfn\s+(\w+)",
    ".swift": r"\bfunc\s+(\w+)",
    ".ts": r"\bfunction\s+(\w+)",
    ".tsx": r"\bfunction\s+(\w+)",
    ".py": r"\bdef\s+(\w+)",
}
FAMILY = {".tsx": ".ts"}
STRING = re.compile(r'"(?:[^"\\\n]|\\.)*"')
GOES_ON = re.compile(r'"[^"]*\\$')  # a Rust string whose text continues on the next line
TEMPLATE = re.compile(r"`(?:[^`\\]|\\.)*`")
VALUE = re.compile(r"\$\{([^{}]*)\}")


def values_of(line: str) -> str:
    """The line with only the values of its `text ${value}` strings; as it is
    when one runs over the line or holds more than a plain value."""
    texts = TEMPLATE.findall(line)
    if "`" in TEMPLATE.sub("", line) or any("${" in VALUE.sub("", t) for t in texts):
        return line
    return TEMPLATE.sub(lambda t: f"`{' '.join(VALUE.findall(t[0]))}`", line)


def code_of(line: str, ending: str) -> str:
    """The line without comments and plain strings; rough on purpose."""
    if ending != ".py" and line.lstrip().startswith(("/*", "* ", "*/")):
        return ""
    line = STRING.sub('""', line)
    if ending == ".rs":
        line = GOES_ON.sub('""', line)
    if ending in (".ts", ".tsx"):
        line = values_of(line)
    return line.split("#" if ending == ".py" else "//")[0]


def text_calls(files: dict[Path, list[str]], name: str, ending: str) -> set[tuple[str, int]]:
    """Every line of the family that calls `name`."""
    call = re.compile(rf"(?<![\w$]){re.escape(name)}\s*(?:::<[^()]*>)?\(")
    declared = re.compile(rf"\b(?:fn|func|function|def|macro_rules!)\s+{re.escape(name)}\b")
    family = FAMILY.get(ending, ending)
    out = set()
    for path, lines in files.items():
        if FAMILY.get(path.suffix, path.suffix) != family:
            continue
        script = False
        for number, line in enumerate(lines, 1):
            # A text over many lines is no code, but for the values in it.
            inside = script and not re.search(r"\$\{|\\#*\(", line)
            quote = r"(?<!\\)`" if family == ".ts" else '"""'
            if family != ".rs" and len(re.findall(quote, line)) % 2:
                script = not script
            if name in line and not inside:
                code = code_of(line, ending)
                if call.search(code) and not declared.search(code):
                    out.add((str(path), number))
    return out


def picked(files: dict[Path, list[str]], count: int, seed: int) -> list[tuple[str, str, Path]]:
    """Functions with one definition and at least one call, at random."""
    defined: dict[tuple[str, str], list[Path]] = {}
    for path, lines in files.items():
        pattern = DEFINES.get(path.suffix)
        if not pattern:
            continue
        for line in lines:
            for name in re.findall(pattern, code_of(line, path.suffix)):
                key = (FAMILY.get(path.suffix, path.suffix), name)
                defined.setdefault(key, []).append(path)
    once = sorted((e, n, p[0]) for (e, n), p in defined.items() if len(p) == 1 and len(n) > 3)
    random.Random(seed).shuffle(once)
    out = []
    for ending, name, path in once:
        if len(out) == count:
            break
        if text_calls(files, name, ending):
            out.append((ending, name, path))
    return out


# --- Asking ------------------------------------------------------------------

ROW = re.compile(r"(?:— |- |^\s*)([\w@.+/()\[\]-]+\.\w+):(L\d+(?:,L\d+)*)")


def places(text: str) -> tuple[set[tuple[str, int]], set[tuple[str, int]]]:
    """The lines an answer names: from the graph, and from the text beside it."""
    graph, beside = set(), set()
    held = graph
    for line in text.splitlines():
        if line.startswith(("Also mentioned", "Named without", "Not confirmed")):
            held = beside
        elif line and not line.startswith(" ") and "Callers of" in line:
            held = graph
        for path, numbers in ROW.findall(line):
            held.update((path, int(n[1:])) for n in numbers.split(","))
    return graph, beside


class Asker:
    def __init__(self, program: Path, root: Path, env: dict[str, str]):
        self.program, self.root, self.env = program, root, env

    def __call__(self, calls: list[dict]) -> list[dict]:
        lines = "\n".join(json.dumps(c) for c in calls)
        run = subprocess.run([str(self.program), str(self.root)], input=lines, env=self.env,
                             capture_output=True, text=True, check=False)
        answers = [json.loads(line) for line in run.stdout.splitlines()]
        if len(answers) != len(calls):
            sys.exit(f"the tools stopped after {len(answers)} of {len(calls)} questions:\n{run.stderr[-2000:]}")
        return answers


def build(graphify: str, root: Path, env: dict[str, str]) -> None:
    run = subprocess.run([graphify, "extract", ".", "--code-only"], cwd=root, env=env,
                         capture_output=True, text=True, check=False)
    if not (root / "graphify-out/graph.json").exists():
        sys.exit(f"{graphify} built no graph (exit {run.returncode}):\n{(run.stderr or run.stdout)[-2000:]}")


def versioned(root: Path, env: dict[str, str]) -> None:
    """The text search asks git which files there are."""
    subprocess.run(["git", "init", "-q"], cwd=root, env=env, check=True)
    exclude = root / ".git/info/exclude"
    exclude.parent.mkdir(parents=True, exist_ok=True)
    exclude.write_text("graphify-out/\n", encoding="utf-8")
    subprocess.run(["git", "add", "-A"], cwd=root, env=env, check=True)


def copied(into: Path) -> None:
    listed = subprocess.run(["git", "ls-files", "-z"], cwd=REPO, capture_output=True, check=True)
    for name in listed.stdout.decode().split("\0"):
        source = REPO / name
        if name and source.is_file() and not source.is_symlink():
            target = into / name
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, target)


def program(given: str | None) -> Path:
    if given:
        return Path(given).resolve()
    cargo = ["cargo", "build", "--offline", "-p", "marvin-graph", "--example", "ask"]
    if subprocess.run(cargo, cwd=REPO / "rust", check=False).returncode != 0:
        sys.exit("the program that asks the tools did not build")
    target = Path(os.environ.get("CARGO_TARGET_DIR", REPO / "rust/target"))
    return target / "debug/examples/ask"


# --- The parts -------------------------------------------------------------

def missing(text: str, wanted: list[str]) -> list[str]:
    return [w for w in wanted if w not in text]


def forms(ask: Asker) -> int:
    asked = [(what, "graph_affected", {"symbol": s}, wanted) for what, s, wanted in FORM_QUESTIONS] + TEST_QUESTIONS
    answers = ask([{"tool": t, "args": a} for _, t, a, _ in asked])
    wrong = 0
    for (what, _, _, wanted), answer in zip(asked, answers):
        lost = missing(answer["text"], wanted)
        wrong += bool(lost)
        print(f"  {'WRONG' if lost else 'right'}  {what}" + (f": no {', '.join(lost)}" if lost else ""))
        if lost:
            print("    | " + answer["text"].replace("\n", "\n    | "))
    return wrong


def questions(ask: Asker, all_text: str) -> int:
    answers = ask([{"tool": t, "args": a} for _, t, a, _ in QUESTIONS])
    wrong = size = 0
    for (what, _, args, wanted), answer in zip(QUESTIONS, answers):
        subject = args.get("symbol") or args.get("target")
        if subject and not re.search(rf"\b{re.escape(subject)}\b", all_text):
            print(f"  GONE   {what}: this repository no longer names {subject}; change the question")
            wrong += 1
            continue
        lost = missing(answer["text"], wanted)
        wrong += bool(lost)
        size += len(answer["text"]) // 4
        print(f"  {'WRONG' if lost else 'right'}  {what} (about {len(answer['text']) // 4} tokens, {answer['ms']} ms)"
              + (f": no {', '.join(lost)}" if lost else ""))
    print(f"  {len(QUESTIONS) - wrong} of {len(QUESTIONS)} right, about {size} tokens in all")
    return wrong


def documents(graphify: str, root: Path, env: dict[str, str], ask: Asker) -> int:
    first = Path(graphify).resolve().read_bytes().split(b"\n", 1)[0].decode(errors="replace")
    python = first[2:].strip() if first.startswith("#!") and "python" in first else sys.executable
    (root / "docs").mkdir(exist_ok=True)
    (root / "docs/notes.md").write_text("# Notes\n\nWords.\n\n## Why sessions are kept\n", encoding="utf-8")
    run = subprocess.run([python, str(REPO / "scripts/build-knowledge-graph.py"), str(root)],
                         env=env, capture_output=True, text=True, check=False)
    (root / "docs/notes.md").write_text(
        "# Notes\n\nWords.\n\nMore.\n\n## Why sessions are kept\n\n```\n## No heading\n```\n\n## Next\n", encoding="utf-8")
    part = {"kind": "section", "target": "docs/notes.md", "target2": "why sessions are kept"}
    answer, section = ask([{"tool": "graph_search", "args": {"query": "sessions kept", "scope": "knowledge"}},
                           {"tool": "graph_lookup", "args": part}])
    right = "docs/notes.md:L5" in answer["text"]
    print("  right  a heading has its line" if right else f"  WRONG  a heading has no line: {answer['text']}\n{run.stderr[-800:]}")
    whole = section["text"].startswith("docs/notes.md:L7-12\n") and "## Next" not in section["text"]
    print("  right  a section is read from the file as it is" if whole else f"  WRONG  a section: {section['text']}")
    return (not right) + (not whole)


def callers(ask: Asker, files: dict[Path, list[str]], sample: list[tuple[str, str, Path]]) -> int:
    answers = ask([{"tool": "graph_affected", "args": {"symbol": n, "limit": 100}} for _, n, _ in sample])
    totals: dict[str, list[int]] = {}
    silent = []
    lost_lines = []
    open_names = []
    for (ending, name, _), answer in zip(sample, answers):
        text = answer["text"]
        by_text = text_calls(files, name, ending)
        graph, beside = places(text)
        # A name with too many definitions is counted per file, and asked for again.
        which = re.match(r"'.+' has \d+ definitions\. Ask again", text)
        if which and name not in open_names:
            open_names.append(name)
        cut = which or "… " in text or re.search(r"\(\+\d+ lines\)", text)
        # Calls of a name that is defined in two languages: the files are named.
        other = "\n".join(l for l in text.splitlines() if " in files of another language call " in l)
        lost = {(p, n) for p, n in by_text - graph - beside if p not in other}
        row = totals.setdefault(ending, [0, 0, 0, 0])
        row[0] += 1
        row[1] += len(by_text)
        row[2] += len(by_text & graph)
        row[3] += len(by_text) if cut else len(by_text) - len(lost)
        if lost and not cut:
            lost_lines += [f"{name}: {p}:L{n}" for p, n in sorted(lost)]
        if re.search(r"^No caller of|is dead|dead code", text) and by_text:
            silent.append(name)
    print("  language  functions  call lines  in the graph  in the answer")
    for ending, (functions, lines, graph_lines, answered) in sorted(totals.items()):
        print(f"  {ending[1:]:<8}  {functions:>9}  {lines:>10}  {graph_lines:>12}  {answered:>13}")
    if open_names:
        print(f"  answered with the question which definition is meant: {', '.join(open_names)}")
    for line in lost_lines[:20]:
        print(f"  NOT IN THE ANSWER  {line}")
    if len(lost_lines) > 20:
        print(f"  … {len(lost_lines) - 20} more")
    for name in silent:
        print(f"  WRONG  {name}: the answer says there is no caller")
    return len(lost_lines) + len(silent)


def main() -> int:
    parser = argparse.ArgumentParser(description=(__doc__ or "").splitlines()[0])
    parser.add_argument("--graphify", action="append", help="a graphify to check; may be given again")
    parser.add_argument("--functions", type=int, default=80, help="how many functions to pick")
    parser.add_argument("--seed", type=int, help="pick the same functions again")
    parser.add_argument("--ask", help="the built `ask` example, when it exists already")
    args = parser.parse_args()
    found = args.graphify or [os.environ.get("GRAPHIFY_BIN") or shutil.which("graphify")]
    if not found[0]:
        sys.exit("graphify is not installed; name one with --graphify")
    ask_program = program(args.ask)
    seed = args.seed if args.seed is not None else random.randrange(1_000_000)
    wrong = 0
    with tempfile.TemporaryDirectory(prefix="marvin-graph-check-") as temporary:
        base = Path(temporary).resolve()
        home = base / "home"
        home.mkdir()
        env = {k: v for k, v in os.environ.items() if not k.startswith(("GRAPHIFY_", "MARVIN_", "GIT_"))}
        env |= {"HOME": str(home), "GRAPHIFY_NO_AUTO_REFRESH": "1", "GRAPHIFY_BACKEND": "none",
                "GRAPHIFY_NO_TIPS": "1", "GRAPHIFY_MAX_WORKERS": "2"}
        for number, graphify in enumerate(found):
            graphify = str(Path(graphify).absolute())
            env["GRAPHIFY_BIN"] = graphify
            version = subprocess.run([graphify, "--version"], capture_output=True, text=True, env=env, check=False)
            print(f"\n{version.stdout.strip() or graphify} (functions picked with --seed {seed})")
            small, copy = base / f"small{number}", base / f"copy{number}"
            for name, text in FORMS.items():
                path = small / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(text, encoding="utf-8")
            copied(copy)
            for root in (small, copy):
                versioned(root, env)
                build(graphify, root, env)
            print("forms of a call")
            wrong += forms(Asker(ask_program, small, env))
            print("the document graph")
            wrong += documents(graphify, small, env, Asker(ask_program, small, env))
            files = {
                p.relative_to(copy): p.read_text(encoding="utf-8", errors="replace").splitlines()
                for ending in DEFINES
                for p in copy.rglob(f"*{ending}")
                if "graphify-out" not in p.parts
            }
            ask = Asker(ask_program, copy, env)
            print("questions about this repository")
            wrong += questions(ask, "\n".join("\n".join(lines) for lines in files.values()))
            print("callers, against a text search")
            wrong += callers(ask, files, picked(files, args.functions, seed))
            shutil.rmtree(copy)
    print("\nall right" if not wrong else f"\n{wrong} wrong")
    return 1 if wrong else 0


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
"""The graph tools on a large invented project.

    python3 rust/bench/impact.py world            make it (about 6 GB, once)
    python3 rust/bench/impact.py run [options]    ask, and say where the time went
    python3 rust/bench/impact.py compare OTHER    the answers of two builds

The project: 57,000 tracked files, 430 MB of text, a graph of about 250 MB, eight
linked worktrees with a graph of their own, 4,900 untracked files, branches of 10
to 544 changed files. Everything is
invented and stays under `MARVIN_BENCH_ROOT/impact`. `MARVIN_BENCH_ASK` names
the build of `marvin-graph`'s example `ask` that is asked.
"""

import argparse, json, os, random, shutil, statistics, subprocess, threading

RUST = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ROOT = os.path.join(os.path.realpath(os.environ.get("MARVIN_BENCH_ROOT", "/private/tmp/marvin-bench")), "impact")
ASK = os.environ.get("MARVIN_BENCH_ASK", f"{RUST}/target/release/examples/ask")
PROJECT = f"{ROOT}/proj"
FILES, METHODS, UNTRACKED = 26000, 6, 4900
# Changed files per tab.
TABS = [173, 544, 50, 10, 173, 20, 20, 20]
# Defined once, and a word that stands in every file.
EVERYWHERE = ["total", "label", "size", "return", "others", "adds", "what", "string", "public", "final"]
VERBS = "load store merge split check count paint fold pack send draw trim sort weigh stamp seal turn lift".split()
NOUNS = ("lantern marble ribbon kettle pebble anchor basket candle feather saddle mitten walnut thimble cobalt "
         "harbor meadow copper velvet pillar garnet willow cinder bramble quiver tassel").split()
IGNORE = ".marvin/\ngraphify-out/\nnode_modules/\n"


def git(*args, cwd=PROJECT):
    env = {**os.environ, "GIT_CONFIG_GLOBAL": "/dev/null"}
    return subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@example.invalid", *args], cwd=cwd,
                          env=env, check=True, capture_output=True, text=True).stdout


def write(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        f.write(text)


def constant(r):
    return f"{r.choice(NOUNS)}_{r.choice(NOUNS)}_{r.choice(VERBS)}".upper() + ("" if r.random() < 0.5 else f"_{r.randrange(40)}")


class Unit:
    """One source file: a class, its constants, its methods and their calls."""

    def __init__(self, n, r):
        self.java = n % 3 != 0
        self.name = f"{r.choice(NOUNS).title()}{r.choice(NOUNS).title()}{n}"
        folder = f"{'server' if self.java else 'web'}/{NOUNS[n % 25]}/{NOUNS[n // 25 % 25]}"
        self.path = f"{folder}/{self.name}.{'java' if self.java else 'ts'}"
        self.id = self.path.rsplit(".", 1)[0].replace("/", "_").lower()
        # A name in four is used all over the project.
        self.methods = [r.choice(VERBS) + r.choice(NOUNS).title() + ("" if m % 3 == 0 else f"{n}x{m}") for m in range(METHODS)]
        if n < len(EVERYWHERE) * 9 and n % 9 == 0:
            self.methods[1] = EVERYWHERE[n // 9]
        self.constants = [constant(r) for _ in range(r.randrange(3, 9))]
        self.route = f"{r.choice(NOUNS)}-{r.choice(VERBS)}s"
        self.calls = [[(r.randrange(FILES), r.randrange(METHODS)) for _ in range(2)] for _ in range(METHODS)]
        self.lines, self.sites = [], []

    def text(self, units):
        out = [f"// {self.name}: invented.", f"{'public ' if self.java else 'export '}class {self.name} {{"]
        for c in self.constants:
            out.append(f'    static final String {c} = "{c.lower()}";' if self.java else f'    static readonly {c} = "{c.lower()}";')
        out += ["    enum State {", *(f"        {c}," for c in self.constants), "    }"] if self.java else \
               ["    states = [", *(f'        "{c}",' for c in self.constants), "    ];"]
        out.append(f'    route = "/api/{self.route}/{{id}}/{NOUNS[len(self.name)]}_{VERBS[len(self.name) % 18]}s";')
        self.lines, self.sites = [], []
        for name, calls in zip(self.methods, self.calls):
            self.lines.append(len(out) + 1)
            out.append(f"    public int {name}(int size, String label) {{" if self.java else f"    {name}(size: number, label: string) {{")
            out.append("        // Adds up what the two others say about it.")
            out.append("        int total = size * 3;" if self.java else "        let total = size * 3;")
            sites = []
            for unit, method in calls:
                sites.append(len(out) + 1)
                other = units[unit]
                out.append(f"        total += other{unit}.{other.methods[method]}(total, \"{NOUNS[method]} of {VERBS[method]}\");")
            self.sites.append(sites)
            for k in range(16):
                out.append(f"        if (total > {len(name) * k} && label != null) {{ total = total / {k + 2} + size; }}")
            out += ["        return total;", "    }", ""]
        out.append("}")
        return "\n".join(out) + "\n"


def graph(units, commit):
    """What graphify writes for these files, a node or a link at a time."""
    head = {"directed": False, "multigraph": False, "graph": {"schema_version": 1}}
    with open(f"{PROJECT}/graphify-out/graph.json", "w") as f:
        f.write(json.dumps(head, separators=(",", ":"))[:-1] + ',"nodes":[')
        first = True

        def put(item):
            nonlocal first
            f.write(("" if first else ",") + json.dumps(item, separators=(",", ":")))
            first = False

        for n, u in enumerate(units):
            shared = {"_origin": "ast", "community": n // 40, "community_name": f"Part {n // 40}", "file_type": "code"}
            put({"id": u.id, "label": os.path.basename(u.path), **shared, "norm_label": os.path.basename(u.path).lower(),
                 "source_file": u.path, "source_location": "L1"})
            put({"id": f"{u.id}_{u.name.lower()}", "label": u.name, **shared, "norm_label": u.name.lower(),
                 "source_file": u.path, "source_location": "L2"})
            for m, name in enumerate(u.methods):
                put({"id": f"{u.id}_{u.name.lower()}_{name.lower()}_{m}", "label": f".{name}()", **shared,
                     "norm_label": f".{name.lower()}()", "source_file": u.path, "source_location": f"L{u.lines[m]}"})
        f.write('],"links":[')
        first = True
        for u in units:
            made = {"_origin": "ast", "confidence": "EXTRACTED", "confidence_score": 1.0, "source_file": u.path, "weight": 1.0}
            own = f"{u.id}_{u.name.lower()}"
            put({"source": u.id, "target": own, "relation": "contains", **made, "source_location": "L2"})
            for m, name in enumerate(u.methods):
                me = f"{own}_{name.lower()}_{m}"
                put({"source": own, "target": me, "relation": "method", **made, "source_location": f"L{u.lines[m]}"})
                put({"source": u.id, "target": me, "relation": "contains", **made, "source_location": f"L{u.lines[m]}"})
                for k, (unit, method) in enumerate(u.calls[m]):
                    # The graph misses one call in ten.
                    if (unit + method + k) % 10 == 0:
                        continue
                    other = units[unit]
                    put({"source": me, "target": f"{other.id}_{other.name.lower()}_{other.methods[method].lower()}_{method}",
                         "relation": "calls", **made, "context": "call", "source_location": f"L{u.sites[m][k]}"})
        f.write(f'],"hyperedges":[],"built_at_commit":"{commit}"}}')


def world():
    shutil.rmtree(ROOT, ignore_errors=True)
    r = random.Random(7)
    units = [Unit(n, r) for n in range(FILES)]
    for u in units:
        write(f"{PROJECT}/{u.path}", u.text(units))
    write(f"{PROJECT}/.gitignore", IGNORE)
    for n in range(8000):
        write(f"{PROJECT}/deploy/{NOUNS[n % 25]}/part-{n}.yaml", "".join(f"{r.choice(NOUNS)}-{r.choice(NOUNS)}-size: {constant(r)}\n" for _ in range(100)))
        write(f"{PROJECT}/docs/{NOUNS[n % 25]}/page-{n}.md", "".join(f"The {r.choice(NOUNS)} and `{constant(r)}` of the {r.choice(NOUNS)}.\n" for _ in range(100)))
    for n in range(300):
        write(f"{PROJECT}/server/migrations/{n:04}_{r.choice(NOUNS)}.sql", "".join(f"insert into {r.choice(NOUNS)}_{r.choice(NOUNS)} values ({k}, '{constant(r)}');\n" for k in range(200)))
    for n in range(40):
        rows = [{"id": k, "name": f"{r.choice(NOUNS)} {r.choice(NOUNS)}", "state": constant(r)} for k in range(14000)]
        write(f"{PROJECT}/data/table-{n}.json", json.dumps(rows, indent=1))
    for n in range(13400):
        os.makedirs(f"{PROJECT}/pictures/{n % 100}", exist_ok=True)
        with open(f"{PROJECT}/pictures/{n % 100}/{n}.png", "wb") as f:
            f.write(b"\x89PNG\0" + r.randbytes(900))
    # Two files that list some thousand values each.
    for name, count in (("Catalogue", 2500), ("Messages", 1500)):
        lines = [f"    {constant(r)}_{k}," for k in range(count)]
        write(f"{PROJECT}/web/lists/{name}.ts", f"export enum {name} {{\n" + "\n".join(lines) + "\n}\n")
    git("init", "-q", "-b", "main")
    git("add", "-A")
    git("commit", "-qm", "first")
    git("gc", "-q")
    os.makedirs(f"{PROJECT}/graphify-out")
    graph(units, git("rev-parse", "HEAD").strip())
    print(f"graph {os.path.getsize(f'{PROJECT}/graphify-out/graph.json') / 1e6:.0f} MB")
    for t, size in enumerate(TABS, 1):
        tab = f"{PROJECT}/.marvin/worktrees/tab-{t}"
        git("worktree", "add", "-q", "-b", f"marvin/tab/{t}", tab)
        os.makedirs(f"{tab}/graphify-out")
        subprocess.run(["cp", "-c", f"{PROJECT}/graphify-out/graph.json", f"{tab}/graphify-out/"], check=True)
        changed = [units[n] for n in r.sample(range(FILES), size)]
        changed += [units[n * 9] for n in range(len(EVERYWHERE)) if size > 100]
        for k, u in enumerate(changed):
            # A new constant, a renamed one, a method that calls another.
            old = list(u.constants)
            u.constants = [f"{old[0]}_NEXT", *old[1:], f"{constant(r)}_ADDED_{t}_{k}"]
            write(f"{tab}/{u.path}", u.text(units))
            u.constants = old
        os.remove(f"{tab}/{units[5 + t].path}")
        git("mv", units[50 + t].path, f"web/moved-{t}.{'java' if units[50 + t].java else 'ts'}", cwd=tab)
        if t % 2:
            git("add", "-A", cwd=tab)
            git("commit", "-qm", f"change {t}", cwd=tab)
        write(f"{tab}/web/fresh/New{t}.ts", f"export class New{t} {{\n  {units[3].methods[1]}() {{}}\n}}\n")
    for base in (PROJECT, f"{PROJECT}/.marvin/worktrees/tab-3"):
        for n in range(UNTRACKED):
            write(f"{base}/out/{NOUNS[n % 25]}/shot-{n}.txt", f"{constant(r)} {n}\n" * 20)
    files = {f"tab-{t}": git("diff", "--name-only", "main", cwd=f"{PROJECT}/.marvin/worktrees/tab-{t}").split() for t in range(1, len(TABS) + 1)}
    write(f"{ROOT}/changed.json", json.dumps(files))


def tab(n):
    return f"{PROJECT}/.marvin/worktrees/tab-{n}"


class Asker:
    """The example `ask`: one engine, kept for as many questions as wanted."""

    def __init__(self, program):
        self.child = subprocess.Popen([program, PROJECT, tab(1)], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                      stderr=subprocess.PIPE, text=True, env={**os.environ, "ASK_STEPS": "1"})
        self.steps = []
        threading.Thread(target=lambda: self.steps.extend(self.child.stderr), daemon=True).start()

    def __call__(self, question):
        self.child.stdin.write(json.dumps(question) + "\n")
        self.child.stdin.flush()
        return json.loads(self.child.stdout.readline())

    def peak(self):
        """The most memory it held, in MB."""
        out = subprocess.run(["footprint", "-p", str(self.child.pid)], capture_output=True, text=True).stdout
        found = [line.split(":")[1] for line in out.splitlines() if "phys_footprint_peak" in line]
        number, unit = found[0].split() if found else ("0", "MB")
        return float(number) * {"KB": 0.001, "MB": 1, "GB": 1000}[unit]

    def close(self):
        self.child.stdin.close()
        self.child.wait()


def impact(n, **args):
    return {"tool": "graph_change_impact", "args": args, "cwd": tab(n)}


def changed():
    with open(f"{ROOT}/changed.json") as f:
        return json.load(f)


def run(options):
    """Each question to a new engine and again, then several tabs together while
    graphs are replaced, as refreshes do."""
    code = [f for f in changed()["tab-1"] if f.startswith("server")]
    asked = [("2 files", impact(1, files=code[:2], limit=40)), ("10 changed", impact(4)), ("50 changed", impact(3)),
             ("173 changed", impact(1)), ("544 changed", impact(2)),
             ("affected", {"tool": "graph_affected", "args": {"symbol": "total"}})]
    for name, question in asked:
        ask = Asker(options.ask)
        first, again = ask(question), ask(question)
        peak = ask.peak()
        ask.close()
        print(f"{name:14} {first['ms'] / 1000:6.1f} s, again {again['ms'] / 1000:5.1f} s, {len(first['text']):6} characters, "
              f"peak {peak:5.0f} MB, load {os.getloadavg()[0]:.0f}", flush=True)
        for line in ask.steps[:2]:
            print("    " + line.strip())
    done = threading.Event()

    def refresh():
        n = 0
        while not done.wait(options.refresh):
            n = n % len(TABS) + 1
            graph = f"{tab(n)}/graphify-out/graph.json"
            subprocess.run(["cp", "-c", f"{PROJECT}/graphify-out/graph.json", graph + ".new"], check=True)
            os.replace(graph + ".new", graph)

    worker = threading.Thread(target=refresh)
    worker.start()
    ask, took = Asker(options.ask), []
    try:
        for _ in range(options.rounds):
            together = [impact(1), impact(2), impact(4), impact(5), {"tool": "graph_search", "args": {"query": "lantern"}, "cwd": tab(3)}]
            answers = ask(together)
            took += [a["ms"] / 1000 for a in answers[:4]]
            print("together with refreshes: " + " ".join(f"{a['ms'] / 1000:.1f}" for a in answers), flush=True)
    finally:
        done.set()
        worker.join()
    print(f"four checks and a search at once: median {statistics.median(took):.1f} s, longest {max(took):.1f} s, peak {ask.peak():.0f} MB")
    ask.close()


def questions(r):
    """Many inputs: whole branches, chosen files, and files that are new,
    deleted, moved, unknown to the graph or not there."""
    with open(f"{PROJECT}/graphify-out/graph.json") as f:
        nodes = json.load(f)["nodes"]
    files = changed()
    every = git("ls-files", cwd=tab(1)).split()
    text = [f for f in every if not f.endswith(".png")]
    out = [impact(n) for n in range(1, len(TABS) + 1)]
    out += [impact(1, base="HEAD~1"), impact(2, base="marvin/tab/1"), impact(1, base="nowhere"), impact(3, limit=5)]
    for n in range(1, len(TABS) + 1):
        gone = git("diff", "--name-only", "--diff-filter=D", "--no-renames", "main", cwd=tab(n)).split()
        out += [impact(n, files=gone), impact(n, files=[f"web/fresh/New{n}.ts"]),
                impact(n, files=[f for f in files[f"tab-{n}"] if "moved" in f] or ["none.ts"])]
    out += [impact(1, files=[]), impact(1, files=["none/such.java", "../outside.ts"]), impact(1, files=[f"{tab(1)}/{text[9]}"])]
    for _ in range(40):
        n = r.randrange(1, len(TABS) + 1)
        out.append(impact(n, files=r.sample(files[f"tab-{n}"], min(len(files[f"tab-{n}"]), r.randrange(1, 9))), limit=r.choice([5, 40, 200])))
    out += [impact(r.randrange(1, 9), files=r.sample(text, r.randrange(1, 5))) for _ in range(25)]
    out += [impact(1, files=["web/lists/Catalogue.ts", "web/lists/Messages.ts"]), impact(1, files=["server/migrations", "data/table-1.json"])]
    names = [n["label"].strip(".()") for n in r.sample(nodes, 20)] + EVERYWHERE
    out += [{"tool": "graph_affected", "args": {"symbol": name}, "cwd": tab(1)} for name in names]
    out += [{"tool": "graph_lookup", "args": {"kind": "tests", "target": name}, "cwd": tab(1)} for name in names[:5]]
    return out


def compare(options):
    """The same questions to two builds, on the same files."""
    # More new values than fit in one expression, not committed.
    listed = f"{tab(6)}/web/lists/Catalogue.ts"
    with open(listed) as f:
        lines = f.read().split("\n")
    grown = [line for i, line in enumerate(lines) for line in ([line, f"    FRESH_VALUE_{i}_ADDED,"] if 3 < i < 2400 and i % 6 == 0 else [line])]
    # One that is new, one that only a file of the base has had.
    grown.insert(12, "    LANTERN_MARBLE_LOAD,")
    write(listed, "\n".join(grown))
    try:
        asked = questions(random.Random(11)) + [impact(6), impact(6, files=["web/lists/Catalogue.ts"])]
        one, other = Asker(options.ask), Asker(options.other)
        differ, slowest = 0, 0
        for number, question in enumerate(asked):
            if number % 10 == 0:
                print(f"{number} of {len(asked)}", flush=True)
            a, b = one(question), other(question)
            slowest = max(slowest, a["ms"])
            if (a["text"], a["error"]) != (b["text"], b["error"]):
                differ += 1
                print(f"differs: {json.dumps(question)[:300]}", flush=True)
                was, now = b["text"].split("\n"), a["text"].split("\n")
                for line in [f"  - {l[:220]}" for l in was if l not in now][:5] + [f"  + {l[:220]}" for l in now if l not in was][:5]:
                    print(line)
        print(f"{len(asked)} questions, {differ} answers differ, slowest {slowest / 1000:.1f} s", flush=True)
        one.close()
        other.close()
    finally:
        write(listed, "\n".join(lines))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("what", choices=["world", "run", "compare"])
    parser.add_argument("other", nargs="?", help="the build to compare with")
    parser.add_argument("--ask", default=ASK)
    parser.add_argument("--rounds", type=int, default=5)
    parser.add_argument("--refresh", type=float, default=2.0, help="seconds between two replaced graphs")
    options = parser.parse_args()
    {"world": lambda o: world(), "run": run, "compare": compare}[options.what](options)


if __name__ == "__main__":
    main()

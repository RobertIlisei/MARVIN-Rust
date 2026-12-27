#!/usr/bin/env python3
"""Differential run of the graph tools against the TypeScript original.

    cargo build --release -p marvin-graph --example difftest
    python3 drive.py <work folder> [generated|real|all] [count] [seed]

Both sides read the same generated projects (small, large, damaged, and one over
the in-process limit), call the same stand-in graphify, and must answer the same
text in the same order. `REAL_GRAPHIFY_OUT` names a graphify-out folder to copy
into the work folder for the `real` run; it is only read. `MARVIN_SIDECAR`
points at the sidecar whose node_modules run the original.
"""

import collections
import json
import os
import queue
import random
import shutil
import subprocess
import sys
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
SIDE = os.environ.get("MARVIN_SIDECAR", os.path.join(REPO, "sidecar"))
PORT_BIN = os.environ.get("DIFFTEST_BIN", os.path.join(REPO, "rust", "target", "release", "examples", "difftest"))
LIMIT_S = float(os.environ.get("DIFFTEST_LIMIT_S", "120"))


class Side:
    def __init__(self, kind, env):
        self.env = dict(env, SIDE=SIDE)
        self.kind = kind
        if kind == "original":
            self.argv = ["node", "--max-old-space-size=4096", "--import", os.path.join(HERE, "loader.mjs"), os.path.join(HERE, "original.mjs")]
        else:
            self.argv = [PORT_BIN]
        self.cwd = env["HOME"]
        self.start()

    def start(self):
        self.child = subprocess.Popen(self.argv, env=self.env, cwd=self.cwd, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.lines = queue.Queue()

        def read(out, lines):
            for line in iter(out.readline, b""):
                lines.put(line)
            lines.put(b"")

        threading.Thread(target=read, args=(self.child.stdout, self.lines), daemon=True).start()

    def restart(self):
        """Only ever this object's own child."""
        self.child.kill()
        self.child.wait()
        self.start()

    def ask(self, request):
        self.child.stdin.write((json.dumps(request) + "\n").encode("utf-8"))
        self.child.stdin.flush()
        deadline = time.monotonic() + LIMIT_S
        while True:
            try:
                line = self.lines.get(timeout=max(0, deadline - time.monotonic()))
            except queue.Empty:
                self.restart()
                return {"unfinished": f"no answer in {LIMIT_S:g} s"}
            if not line:
                self.restart()
                return {"unfinished": "the process ended"}
            if self.kind == "original":
                return json.loads(line.decode("utf-8", "surrogatepass"))
            if b"\x01" in line:
                return json.loads(line[line.index(b"\x01") + 1:])

    def close(self):
        self.child.stdin.close()
        self.child.wait()


# ---- projects ---------------------------------------------------------------
WORDS = ["retry", "upload", "Cache", "parser", "login", "export", "Queue", "index", "été", "Ünicode", "straße", "ștergere", "日本語", "🚀", "HTTPServer", "parse_URL", "get", "set", "A", "İ", "e\u0301", "Σ", "ẞ"]
DIRS = ["src/api", "src/web", "src/core", "src/web/pages", "lib", "tests", "docs", "packages/a/src", "packages/b/src", "migrations", ".github/x", "naïve/dir"]
EXTS = [".ts", ".ts", ".tsx", ".py", ".rs", ".yml", ".toml", ".sql", ".md", ".sh"]
CONSTANTS = ["ORDER_STATUS_NEW", "ORDER_STATUS_PAID", "ORDER_STATUS_SHIPPED", "ORDER_STATUS_VOID", "MAX_UPLOAD_SIZE", "ROLE_ADMIN_USER", "ROLE_PLAIN_USER"]
RELATIONS = ["calls", "calls", "calls", "imports", "imports_from", "references", "contains", "method", "rationale_for"]


def words(r, low=1, high=3, sep=" "):
    return sep.join(r.choice(WORDS) for _ in range(r.randint(low, high)))


def symbol(r):
    n = words(r, 1, 3, r.choice(["", "_", ""]))
    return r.choice([f"{n}()", f"{n}()", f".{n}()", n, f"{n}.{r.choice(WORDS)}()", n + " " + r.choice(WORDS), "x" * r.choice([99, 100, 101]), "😀" * r.choice([49, 50, 51])])


def source_line(r):
    k = r.random()
    c = r.choice(CONSTANTS)
    if k < 0.25:
        return f"  {c},"
    if k < 0.35:
        return f'const path = "/api/{r.choice(["user-orders", "order_items", "upload-jobs", "v1", "x-{id}"])}/{r.choice(["upload-jobs", "cancel-order", ":id", "status"])}";'
    if k < 0.45:
        return f"{r.choice(['max-upload-size', 'retry_count_limit', 'short', 'UPLOAD_DIR_PATH'])}{r.choice([':', ' =', ''])} 5"
    if k < 0.55:
        return f"export function {r.choice(WORDS)}() {{}}"
    if k < 0.65:
        return f"if (status === {c}) return '{r.choice(['deploy.sh', 'app.config.yml', 'schema_orders.sql'])}';"
    return words(r, 0, 6)


def write(path, text, newline="\n"):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8", newline=newline) as f:
        f.write(text)


def git(root, env, *args):
    subprocess.run(["git", "-C", root, *args], env=env, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def file_names(r, count):
    out = []
    while len(out) < count:
        name = r.choice(["upload", "cache", "retry", "page", "orders", "order_items", "deploy", "app.config", "schema_orders", "UploadTest", "index", "café", "Dockerfile"]) + r.choice(EXTS)
        path = f"{r.choice(DIRS)}/{name}"
        if path not in out and not any(path.startswith(p + "/") or p.startswith(path + "/") for p in out):
            out.append(path)
    return out


def make_graph(r, root, files, size):
    nodes, links, ids = [], [], []
    names = [f"c{i}" for i in range(7)]
    community_names = [r.choice([None, f"Community {i}", words(r, 1, 3), "  ", "community   12", words(r) + " Service"]) for i in range(7)]

    def node(node_id, label, source, extra=True):
        n = {}
        if node_id is not None:
            n["id"] = node_id
        if label is not None:
            n["label"] = label
        if source is not None:
            n["source_file"] = source
        if r.random() < 0.8:
            c = r.randrange(7)
            n["community"] = c
            if community_names[c] is not None and r.random() < 0.85:
                n["community_name"] = community_names[c]
        k = r.random()
        if k < 0.7:
            n["file_type"] = "code"
        elif k < 0.8:
            n["file_type"] = r.choice(["document", "rationale", ""])
        if r.random() < 0.2:
            n["norm_label"] = "ignored"
            n["extra"] = {"a": [1, 2, {"b": None}]}
        nodes.append(n)
        return n

    def source(rel):
        k = r.random()
        if k < 0.1:
            return os.path.join(root, rel)
        if k < 0.13:
            return None
        if k < 0.16:
            return "gone/" + rel
        return rel

    for rel in files:
        stem = rel.rsplit(".", 1)[0].replace("/", "_").lower()
        node(stem, os.path.basename(rel), source(rel))
        ids.append((stem, rel))
    while len(nodes) < size:
        rel = r.choice(files)
        stem = rel.rsplit(".", 1)[0].replace("/", "_").lower()
        label = symbol(r)
        k = r.random()
        node_id = f"{stem}_{label.strip('.()').lower()}"
        if k < 0.03:
            node_id = r.choice(ids)[0]
        elif k < 0.05:
            node_id = None
        elif k < 0.08:
            label = None
        node(node_id, label, source(rel))
        if node_id is not None:
            ids.append((node_id, rel))
    with_calls = r.random() < 0.75
    for _ in range(int(size * r.choice([0.3, 1.2, 2.5]))):
        (a, file_a), (b, _) = r.choice(ids), r.choice(ids)
        if r.random() < 0.25:
            (b, _) = ids[r.randrange(min(4, len(ids)))]
        relation = r.choice(RELATIONS)
        if relation == "calls" and not with_calls:
            relation = "uses"
        link = {"source": a, "target": b}
        if r.random() < 0.95:
            link["relation"] = relation
        if r.random() < 0.5:
            link["confidence"] = r.choice(["EXTRACTED", "INFERRED", "AMBIGUOUS"])
        if r.random() < 0.9:
            link["source_file"] = file_a if r.random() < 0.9 else r.choice(files)
        if r.random() < 0.8:
            link["source_location"] = f"L{r.randint(1, 300)}"
        if r.random() < 0.08:
            # The direction graphify does not promise: the callee's file named as the site.
            link["source"], link["target"] = link["target"], link["source"]
        if r.random() < 0.02:
            del link["target"]
        links.append(link)
    if with_calls and r.random() < 0.3:
        hub, hub_file = ids[min(len(ids) - 1, len(files))]
        for i in range(45):
            a, file_a = r.choice(ids)
            links.append({"source": a, "target": hub, "relation": "calls", "source_file": file_a, "source_location": f"L{i}"})
    graph = {"directed": False, "multigraph": False, "graph": {}, "nodes": nodes, ("links" if r.random() < 0.85 else "edges"): links}
    if r.random() < 0.5:
        graph["built_at_commit"] = "0123456789abcdef"
    return graph


def cache(r, root, files, graph):
    nodes = [n for n in graph["nodes"] if isinstance(n, dict)] if isinstance(graph["nodes"], list) else []
    nids = [n["id"] for n in nodes if "id" in n] or ["x"]
    base = os.path.join(root, "graphify-out", "cache")
    if r.random() < 0.6:
        base = os.path.join(base, "ast", r.choice(["v0.9.9", "v0.9.10"]))
        if r.random() < 0.5:
            write(os.path.join(root, "graphify-out", "cache", "ast", "v0.9.2", "stale.json"), json.dumps({"raw_calls": [{"callee": "old", "caller_nid": "old", "source_file": files[0]}]}))
    for i in range(r.randint(1, 8)):
        calls = []
        for _ in range(r.choice([0, 3, 20, 60])):
            label = r.choice(nodes or [{}]).get("label", "x")
            label = label if isinstance(label, str) else "x"
            call = {"callee": label.strip(".()") if r.random() < 0.9 else r.choice(["get", "retry"]), "caller_nid": r.choice(["", "$graphify-root$_"]) + r.choice(nids + ["file_cls_member", "a__b__", ""]), "source_file": r.choice(files + ["gone/x.ts", ""]), "source_location": r.choice([f"L{r.randint(1, 500)}", ""])}
            if r.random() < 0.05:
                del call[r.choice(["callee", "caller_nid", "source_file"])]
            calls.append(call)
        text = json.dumps({"nodes": [], "raw_calls": calls})
        if r.random() < 0.05:
            text = r.choice(["{", "[]", "{}"])
        write(os.path.join(base, f"{i:02d}.json"), text)


def damage(r, graph):
    k = r.randrange(9)
    text = json.dumps(graph, ensure_ascii=r.random() < 0.3, indent=r.choice([None, 1, 2]))
    if k == 0:
        return text[: r.randrange(len(text) + 1)]
    if k == 1:
        at = r.randrange(len(text))
        return text[:at] + r.choice(['"', "}", "]", ",", "x", "\n", "\x01", "\\", "é", "01", "-", "tru", "1.", "1e"]) + text[at + r.choice([0, 1]):]
    if k == 2:
        return r.choice(["", " ", "null", "[]", "{}", '"x"', "12", "nul", "{'a':1}", "\ufeff{}", "{} {}", "[1,]", '{"nodes":null,"links":null}', '{"nodes":{},"links":"x"}', "<<<<<<< HEAD\n{}", "{\"a\":\"abcdefghijklmnopqrstuvwxyz\",}"])
    nodes = graph["nodes"]
    if k == 3:
        nodes.insert(r.randrange(len(nodes) + 1), None)
    elif k == 4:
        graph.get("links", graph.get("edges", [])).insert(0, None)
    elif k == 5:
        r.choice(nodes)["norm_label"] = r.choice([5, True, ["a"], {"x": 1}])
    elif k == 6:
        nodes.append({})
    elif k == 7:
        graph["nodes"] = {"not": "a list"}
    else:
        nodes.extend([5, "text", [1]])
    return json.dumps(graph, ensure_ascii=False)


def make_project(r, root, env, kind):
    size = {"small": r.randint(3, 40), "large": r.randint(400, 2500), "damaged": r.randint(3, 25), "huge": 1500}[kind]
    files = file_names(r, r.randint(2, 8 if kind == "small" else 40))
    for rel in files:
        write(os.path.join(root, rel), "\n".join(source_line(r) for _ in range(r.randint(0, 25))) + "\n")
    write(os.path.join(root, ".gitignore"), "graphify-out/\n")
    graph = make_graph(r, root, files, size)
    out = os.path.join(root, "graphify-out")
    if kind == "huge":
        graph["padding"] = "p" * (9 * 1024 * 1024)
    if kind == "damaged":
        write(os.path.join(out, "graph.json"), damage(r, graph))
    elif r.random() > 0.04:
        write(os.path.join(out, "graph.json"), json.dumps(graph, ensure_ascii=r.random() < 0.2, indent=r.choice([None, 2])))
    else:
        os.makedirs(out, exist_ok=True)
    if r.random() < 0.6:
        cache(r, root, files, graph)
    if r.random() < 0.5:
        docs = [f"docs/{i}.md" for i in range(3)]
        write(os.path.join(out, "knowledge", "graph.json"), json.dumps(make_graph(r, root, docs, r.randint(3, 30))))
    if r.random() < 0.3:
        write(os.path.join(out, "reflections", "LESSONS.md"), r.choice(["", "  \n", "# Lessons\n- é\n", "l" * 7000, "😀" * 3500]))
    if r.random() < 0.3:
        write(os.path.join(out, "graph.html"), "<html>é</html>")
    git(root, env, "init", "-q", "-b", "main")
    git(root, env, "add", "-A")
    git(root, env, "commit", "-qm", "base")
    worktree = None
    if r.random() < 0.3:
        worktree = os.path.join(root, ".marvin", "worktrees", "tab-a")
        git(root, env, "worktree", "add", "-q", "-b", "tab-a", worktree)
        if r.random() < 0.5:
            write(os.path.join(worktree, "graphify-out", "graph.json"), json.dumps(make_graph(r, worktree, files, r.randint(3, 30))))
    # The branch's own changes, committed and not.
    tree = worktree or root
    if r.random() < 0.8:
        git(tree, env, "checkout", "-q", "-b", "work")
        for step in range(2):
            for rel in r.sample(files, r.randint(1, min(5, len(files)))):
                path = os.path.join(tree, rel)
                if not os.path.exists(path):
                    continue
                with open(path, encoding="utf-8", newline="") as f:
                    lines = f.read().split("\n")
                for _ in range(r.randint(1, 6)):
                    at = r.randrange(len(lines))
                    if r.random() < 0.5:
                        lines.insert(at, source_line(r))
                    else:
                        del lines[at]
                    lines = lines or [""]
                write(path, "\n".join(lines))
            if step == 0:
                git(tree, env, "add", "-A")
                git(tree, env, "commit", "-qm", "work", "--allow-empty")
        if r.random() < 0.6:
            write(os.path.join(tree, "src/api/new_route-handler.ts"), "\n".join(source_line(r) for _ in range(6)))
    return {"root": root, "worktree": worktree, "files": files, "graph": graph, "kind": kind}


# ---- requests ---------------------------------------------------------------
JUNK = [None, True, "", "x", [], {}, 0, -1, 1.5, 51, 10**9, 10**20, ["a", ""], [1], [None] * 8, "scope", {"length": 3}]


def pick_label(r, p):
    nodes = p["graph"]["nodes"] if isinstance(p["graph"]["nodes"], list) else []
    n = r.choice([n for n in nodes if isinstance(n, dict)] or [{}])
    k = r.random()
    label = n.get("label") if isinstance(n.get("label"), str) else "x"
    if k < 0.25:
        return str(n.get("id", "no-id"))
    if k < 0.55:
        return label
    if k < 0.7:
        return label.strip(".()")
    if k < 0.8:
        return label[: max(1, len(label) // 2)].upper()
    if k < 0.9:
        return words(r, 1, 4)
    return r.choice(["nothing here", " ", "  spaced  words ", "-x", "a\tb", "src", "()", "Community"])


def scope(r):
    return r.choice(["code", "knowledge", "all"])


def tool_args(r, p, name):
    lab = lambda: pick_label(r, p)
    num = lambda low, high: r.randint(low, high)
    some = lambda fields: {k: make() for k, prob, make in fields if r.random() < prob}
    files = lambda: r.sample(p["files"], r.randint(0, min(6, len(p["files"])))) + r.choice([[], ["nope.ts"], ["src/api/new_route-handler.ts"], [os.path.join(p["root"], p["files"][0])]])
    table = {
        "graph_summary": lambda: some([("scope", 0.6, lambda: scope(r))]),
        "graph_search": lambda: some([("query", 1, lab), ("limit", 0.4, lambda: num(1, 50)), ("scope", 0.4, lambda: scope(r))]),
        "graph_neighbors": lambda: some([("node", 1, lab), ("limit", 0.4, lambda: num(1, 50)), ("scope", 0.4, lambda: scope(r))]),
        "graph_path": lambda: some([("from", 1, lab), ("to", 1, lab), ("relations", 0.3, lambda: r.sample(["calls", "imports", "contains", "method", "related", "uses"], r.randint(0, 5))), ("scope", 0.4, lambda: scope(r))]),
        "graph_query": lambda: some([("question", 1, lab), ("budget", 0.3, lambda: num(200, 8000)), ("dfs", 0.3, lambda: r.random() < 0.5), ("context", 0.2, lambda: [lab()]), ("seed", 0.2, lambda: [lab(), lab()]), ("scope", 0.4, lambda: scope(r))]),
        "graph_lookup": lambda: some([("kind", 1, lambda: r.choice(["def", "callers", "callees", "chain", "importers", "tests", "outline"])), ("target", 1, lab), ("target2", 0.4, lab), ("depth", 0.4, lambda: num(1, 3))]),
        "graph_cycles": lambda: some([("scope", 0.3, lambda: scope(r)), ("limit", 0.6, lambda: num(1, 50))]),
        "graph_affected": lambda: some([("symbol", 1, lab), ("depth", 0.6, lambda: num(1, 3)), ("limit", 0.3, lambda: num(1, 100))]),
        "graph_change_impact": lambda: some([("files", 0.5, files), ("base", 0.15, lambda: r.choice(["main", "HEAD", "nope", " main "])), ("limit", 0.3, lambda: num(1, 200))]),
        "graph_community": lambda: some([("community", 1, lambda: r.choice([num(0, 8), num(0, 8), lab(), "service", "c", "Community 1", "é"])), ("limit", 0.3, lambda: num(1, 200)), ("scope", 0.4, lambda: scope(r))]),
        "graph_save_result": lambda: some([("question", 1, lab), ("answer", 1, lab), ("type", 0.3, lambda: r.choice(["query", "path_query", "explain"])), ("nodes", 0.3, lambda: [lab() for _ in range(r.randint(0, 3))]), ("outcome", 0.6, lambda: r.choice(["useful", "dead_end", "corrected"])), ("correction", 0.4, lambda: r.choice([lab(), "  ", ""])), ("scope", 0.3, lambda: r.choice(["code", "knowledge"]))]),
        "graph_reflect": lambda: some([("scope", 0.5, lambda: r.choice(["code", "knowledge"])), ("halfLifeDays", 0.3, lambda: num(1, 365)), ("minCorroboration", 0.3, lambda: num(1, 10))]),
        "graph_god_nodes": lambda: some([("top", 0.5, lambda: num(1, 50))]),
        "graph_diagnose": lambda: some([("maxExamples", 0.5, lambda: num(1, 20))]),
        "graph_index_schema": lambda: some([("dsnEnv", 0.8, lambda: r.choice(["DIFF_DSN", "DIFF_DSN_UNSET", "bad name", "_X"]))]),
        "graph_explain": lambda: some([("node", 1, lab)]),
        "graph_benchmark": lambda: {},
        "graph_export_callflow": lambda: {},
    }
    args = table[name]()
    if r.random() < 0.1:
        keys = ["scope", "limit", "query", "node", "from", "to", "relations", "question", "budget", "dfs", "context", "seed", "kind", "target", "depth", "symbol", "files", "base", "community", "answer", "nodes", "outcome", "top", "maxExamples", "dsnEnv", "other"]
        for key in r.sample(list(args) or ["other"], 1) + r.sample(keys, r.randint(0, 2)):
            if r.random() < 0.2:
                args.pop(key, None)
            else:
                args[key] = r.choice(JUNK)
    return args


# Weighted toward the tools that read the graph here.
TOOLS = ["graph_summary"] * 6 + ["graph_search"] * 10 + ["graph_neighbors"] * 9 + ["graph_path"] * 9 + ["graph_affected"] * 10 + ["graph_change_impact"] * 7 + ["graph_community"] * 6 + ["graph_query", "graph_lookup"] * 3 + ["graph_cycles", "graph_save_result", "graph_reflect", "graph_god_nodes", "graph_diagnose", "graph_index_schema", "graph_explain", "graph_benchmark", "graph_export_callflow"]


def request(r, p):
    root = p["root"]
    cwd = p["worktree"] if p["worktree"] and r.random() < 0.8 else root
    k = r.random()
    if k < 0.9:
        name = r.choice(TOOLS)
        return {"op": "tool", "root": root, "cwd": cwd, "name": name, "args": tool_args(r, p, name)}
    if k < 0.97:
        from urllib.parse import urlencode

        cwd_value = r.choice([root, root, f" {root} ", "", None])
        if r.random() < 0.2:
            params = {} if cwd_value is None else {"cwd": cwd_value}
            return {"op": "route", "path": "/api/graph/html", "method": "GET", "query": urlencode(params)}
        body = {}
        if cwd_value is not None:
            body["cwd"] = cwd_value
        if r.random() < 0.7:
            body["q"] = r.choice([pick_label(r, p), "", "  "])
        if r.random() < 0.4:
            body["limit"] = r.choice([0, 1, 5, 100, -2, 2.5, "7", "x", "", None, True])
        if r.random() < 0.5:
            body["scope"] = r.choice(["knowledge", "code", "all"])
        if r.random() < 0.6:
            return {"op": "route", "path": "/api/graph/query", "method": "GET", "query": urlencode({k: ("" if v is None else str(v)) for k, v in body.items()})}
        raw = r.choice([json.dumps(body)] * 12 + ["", "{", "null", "[]", '"s"', '{"cwd": 5}', '{"cwd":"x","q":[1]}'])
        return {"op": "route", "path": "/api/graph/query", "method": "POST", "query": "", "body": raw}
    titles = [words(r, 1, 8, r.choice([" ", "/", "_", ""])) + r.choice(["", " src/api", " migrations", " pages"]) for _ in range(4)]
    return {"op": "areas", "graph": os.path.join(root, "graphify-out", "graph.json"), "titles": titles}


def pure(r):
    op = r.choice(["tokens", "cycles", "callers", "ambiguity", "refusal", "segments", "cross"])
    soup = lambda n: "".join(r.choice(WORDS + CONSTANTS + [" ", " ", "\n", "\r\n", "/", "-", "_", ".", ":", "0", "12", "\u00a0", "\u2028", "\ufeff", "\t", '"', "'", "`", "{", "}", "$", ">", "rg", "L"]) for _ in range(n))
    if op in ("tokens", "segments"):
        return {"op": op, "text": soup(r.randint(0, 30)) + "\n" + source_line(r) + source_line(r)}
    if op == "cycles":
        return {"op": op, "text": "\n".join([soup(3)] + ["  " + " -> ".join(r.choice(["a/b/c.ts", "a/b/d.ts", "a/x.py", soup(3)]) for _ in range(r.randint(1, 4))) for _ in range(r.choice([0, 2, 9, 600]))])}
    if op == "callers":
        return {"op": op, "text": "\n".join(r.choice(["", "  "]) + r.choice([f"a.ts:{r.randint(0, 9999999)}  f()", soup(4) + ":12 " + soup(2), "rg agrees", "a b:1", soup(6)]) for _ in range(r.randint(0, 8)))}
    if op == "ambiguity":
        return {"op": op, "text": r.choice(["ambiguous: 'x' matches 3 definitions", "ambiguous: 'a'b' matches 1 definition; x", soup(5), "ambiguous: '' matches 2 definitions"]) + "\n" + soup(8)}
    if op == "refusal":
        return {"op": op, "text": soup(3) + r.choice(["", "[graphify] WARNING: new graph has 3 nodes but existing graph.json has 9. Refusing to overwrite — you may", "Refusing to overwrite - saved semantic node(s) are missing", "refusing to OVERWRITE\n– x", "Refusing to overwrite; delete the file", "new graph has x nodes"]) + soup(3)}
    files = {f: "\n".join(source_line(r) for _ in range(r.randint(0, 12))) for f in file_names(r, r.randint(1, 4))}
    diff = []
    for f in files:
        diff += [f"diff --git a/{f} b/{f}", "index 1..2", f"--- a/{f}", f"+++ b/{f}", "@@ -1 +1 @@"]
        diff += [r.choice(["+", "-", " ", "+", ""]) + source_line(r) for _ in range(r.randint(0, 14))]
    tokens = CONSTANTS + ["deploy.sh", "app.config.yml", "upload-jobs", "user-orders", "order_items", "max-upload-size"]
    hits = [{"file": r.choice(file_names(r, 3) + ["node_modules/x.ts", ".gitignore", "a.md", "tests/a.test.ts"]), "line": str(r.randint(1, 99)), "text": " ".join(r.sample(tokens, r.randint(1, 4)))} for _ in range(r.choice([0, 5, 30, 200]))]
    return {"op": "cross", "diff": "\n".join(diff), "changed": list(files), "files": files, "hits": hits}


# ---- the run ----------------------------------------------------------------
def environment(work):
    home = os.path.join(work, "home")
    data = os.path.join(work, "data")
    os.makedirs(home, exist_ok=True)
    os.makedirs(data, exist_ok=True)
    os.makedirs(os.path.join(work, "tmp"), exist_ok=True)
    stand_in = os.path.join(HERE, "stand-in.py")
    return {
        "HOME": home,
        "PATH": os.environ["PATH"],
        "TMPDIR": os.path.join(work, "tmp"),
        "MARVIN_DATA_DIR": data,
        "TZ": "UTC",
        "LANG": "en_US.UTF-8",
        "GIT_CONFIG_NOSYSTEM": "1",
        # Two known faults of the original (git quotes non-ASCII names; a CRLF
        # hit is dropped) have their own tests: the first is switched off here,
        # and no generated file has CRLF line ends.
        "GIT_CONFIG_COUNT": "1",
        "GIT_CONFIG_KEY_0": "core.quotepath",
        "GIT_CONFIG_VALUE_0": "false",
        "GIT_AUTHOR_NAME": "t",
        "GIT_AUTHOR_EMAIL": "t@t.invalid",
        "GIT_COMMITTER_NAME": "t",
        "GIT_COMMITTER_EMAIL": "t@t.invalid",
        "GIT_AUTHOR_DATE": "2026-01-01T00:00:00Z",
        "GIT_COMMITTER_DATE": "2026-01-01T00:00:00Z",
        "GRAPHIFY_BIN": stand_in,
        "DIFF_DSN": "postgresql://u:secret@localhost:5432/db",
        "MARVIN_GRAPH_INPROC_MAX_MB": "8",
        # The machine's free memory must not decide an answer.
        "MARVIN_GRAPH_REFRESH_MIN_FREE_PCT": "5",
    }


def register(env, roots):
    projects = [{"id": f"p{i}", "name": f"p{i}", "workDir": root, "createdAt": "2026-01-01T00:00:00.000Z", "updatedAt": "2026-01-01T00:00:00.000Z"} for i, root in enumerate(roots)]
    write(os.path.join(env["MARVIN_DATA_DIR"], "projects.json"), json.dumps({"projects": projects}))


def whole(value):
    """The original cuts a character in two where the port never does (plan 5.3)."""
    if isinstance(value, str):
        return value.encode("utf-16", "surrogatepass").decode("utf-16", "replace")
    if isinstance(value, list):
        return [whole(v) for v in value]
    if isinstance(value, dict):
        return {k: whole(v) for k, v in value.items()}
    return value


class Run:
    def __init__(self, env, out):
        self.original, self.port = Side("original", env), Side("port", env)
        self.total = 0
        self.kinds = collections.Counter()
        self.errors = collections.Counter()
        self.differences = []
        self.out = out

    def one(self, req):
        a, b = whole(self.original.ask(req)), self.port.ask(req)
        # A graph with a null node: the original throws out of `discoverAreas`,
        # the port answers "no areas".
        if req["op"] == "areas" and "reading 'source_file'" in str(a.get("thrown")):
            a = {"ok": {"areas": None, "titles": []}}
            b = {"ok": {"areas": b.get("ok", {}).get("areas"), "titles": []}}
        self.total += 1
        kind = req.get("name", req["op"])
        self.kinds[kind] += 1
        ok = a.get("ok")
        if isinstance(ok, dict) and ok.get("isError"):
            self.errors[kind] += 1
        if a != b:
            self.differences.append({"request": req, "original": a, "port": b})
            with open(self.out, "a", encoding="utf-8") as f:
                f.write(json.dumps(self.differences[-1]) + "\n")

    def report(self, what):
        print(f"{what}: {self.total} requests, {len(self.differences)} differences")
        print("  " + ", ".join(f"{k} {v}" + (f" ({self.errors[k]} errors)" if self.errors[k] else "") for k, v in sorted(self.kinds.items())))


def generated(work, count, seed):
    env = environment(work)
    r = random.Random(seed)
    projects = []
    kinds = ["small"] * 30 + ["large"] * 6 + ["damaged"] * 30 + ["huge"] * 2
    for i, kind in enumerate(kinds):
        root = os.path.realpath(work) + f"/{kind}-{i}"
        projects.append(make_project(r, root, env, kind))
    register(env, [p["root"] for p in projects])
    run = Run(env, os.path.join(work, "differences.jsonl"))
    weights = [{"small": 10, "large": 5, "damaged": 3, "huge": 3}[p["kind"]] for p in projects]
    for i in range(count):
        if i % 5 == 4:
            run.one(pure(r))
        else:
            run.one(request(r, r.choices(projects, weights)[0]))
        if (i + 1) % 1000 == 0:
            print(f"  {i + 1}: {len(run.differences)} differences", flush=True)
    run.report("generated")
    return run


def real(work, count, seed):
    source = os.environ["REAL_GRAPHIFY_OUT"]
    env = environment(work)
    env["MARVIN_GRAPH_INPROC_MAX_MB"] = "240"
    root = os.path.realpath(work) + "/real"
    shutil.copytree(source, os.path.join(root, "graphify-out"), ignore=shutil.ignore_patterns("*.html"), dirs_exist_ok=True)
    with open(os.path.join(root, "graphify-out", "graph.json"), encoding="utf-8") as f:
        graph = json.load(f)
    files = sorted({n["source_file"] for n in graph["nodes"] if n.get("source_file") and not n["source_file"].startswith("/")})
    write(os.path.join(root, ".gitignore"), "graphify-out/\n")
    for rel in files:
        if ".." not in rel.split("/"):
            write(os.path.join(root, rel), "x\n")
    git(root, env, "init", "-q", "-b", "main")
    git(root, env, "add", "-A")
    git(root, env, "commit", "-qm", "base")
    r = random.Random(seed)
    git(root, env, "checkout", "-q", "-b", "work")
    for rel in r.sample(files, 40):
        write(os.path.join(root, rel), "y\n")
    register(env, [root])
    p = {"root": root, "worktree": None, "files": files, "graph": graph, "kind": "real"}
    print(f"real graph: {len(graph['nodes'])} nodes, {len(graph.get('links', graph.get('edges', [])))} links, {len(files)} files")
    run = Run(env, os.path.join(work, "differences.jsonl"))
    for _ in range(count):
        run.one(request(r, p))
    run.report("real")
    return run


def main():
    work = os.path.abspath(sys.argv[1])
    mode = sys.argv[2] if len(sys.argv) > 2 else "all"
    count = int(sys.argv[3]) if len(sys.argv) > 3 else 6000
    seed = int(sys.argv[4]) if len(sys.argv) > 4 else 1
    runs = []
    if mode in ("generated", "all"):
        runs.append(generated(os.path.join(work, "generated"), count, seed))
    if mode in ("real", "all"):
        runs.append(real(os.path.join(work, "real"), count if mode == "real" else count // 4, seed))
    for run in runs:
        run.original.close()
        run.port.close()
    sys.exit(1 if any(run.differences for run in runs) else 0)


if __name__ == "__main__":
    main()

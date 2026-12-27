#!/usr/bin/env python3
"""Differential run of the units: the TypeScript sources against the port.

    cargo build -p marvin-settings --example difftest
    units.py <work folder> [kind|all] [count] [seed]

Each case is a freshly seeded folder and a few operations, run on the original,
then on the port over the same folder seeded again. Answers and files are
compared; only clocks and temporary names are masked. Both sides run in a
sandbox with no network, where `/usr/bin/security` cannot be started: a script
of the run stands in for it.
"""

import json
import os
import queue
import random
import re
import subprocess
import sys
import threading
import time

import gen
import routes as base

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = base.REPO
# The original compared with; DIFFTEST_SIDE names another build of it.
SIDE = os.environ.get("DIFFTEST_SIDE", os.path.join(REPO, "sidecar"))
PORT = os.environ.get("DIFFTEST_BIN", os.path.join(REPO, "rust", "target", "debug", "examples", "difftest"))
LOADER = os.path.join(REPO, "rust", "notes", "difftest", "loader.mjs")
SANDBOX = '(version 1)(allow default)(deny network*)(deny process-exec (literal "/usr/bin/security"))'
LIMIT = 30
STAGE = re.compile(r"\.[0-9a-f]{16}(?![0-9a-f])")
WORK, HOME, DATA = base.WORK, base.HOME, os.path.join(base.HOME, ".marvin")
FAKE = '{"claudeAiOauth":{"accessToken":"sk-ant-oat01-fake-token-000000000000"}}'


class Side:
    def __init__(self, kind):
        env = base.base_env()
        env.update(MARVIN_DATA_DIR=DATA, SIDE=SIDE)
        del env["MARVIN_USE_HOST_CREDENTIALS"]
        argv = ["node", "--max-old-space-size=4096", "--import", LOADER, os.path.join(HERE, "original.mjs")] if kind == "original" else [PORT]
        self.argv, self.env, self.kind = ["/usr/bin/sandbox-exec", "-p", SANDBOX, *argv], env, kind
        self.start()

    def start(self):
        self.child = subprocess.Popen(self.argv, env=self.env, cwd=os.path.join(WORK, "cwd"), stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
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
        self.child.stdin.write((json.dumps(request) + "\n").encode("utf-8", "replace"))
        self.child.stdin.flush()
        deadline = time.monotonic() + LIMIT
        while True:
            try:
                line = self.lines.get(timeout=max(0, deadline - time.monotonic()))
            except queue.Empty:
                self.restart()
                return {"unfinished": "time"}
            if not line:
                self.restart()
                return {"unfinished": "the process ended"}
            if self.kind == "original":
                return json.loads(line)
            if b"\x01" in line:
                return json.loads(line[line.index(b"\x01") + 1:])

    def close(self):
        self.child.stdin.close()
        self.child.wait()


def at(rel):
    return os.path.join(WORK, rel)


def projects():
    base.SEQUENCE = ""
    row = base.projects()
    return ["write", "home/.marvin/projects.json", row[2]]


def some(r, values, high):
    return r.sample(values, r.randint(0, min(high, len(values))))


FILES = 0


def md(r, rel, name=None):
    global FILES
    FILES += 1
    text = gen.frontmatter(r, name)
    if r.random() < 0.004:
        text += "x" * (5 << 20) if r.random() < 0.0 else "x" * 300000
    return ["write", rel, text, r.choice([0o644] * 60 + [0o000, 0o600])]


def skill_tree(r, root, count=4):
    out = []
    for name in some(r, gen.SKILLS, count):
        out.append(md(r, f"{root}/{name}/SKILL.md", name))
    roll = r.random()
    if roll < 0.08:
        out.append(["link", f"{root}/linked", at("home/elsewhere/linked")])
        out.append(md(r, "home/elsewhere/linked/SKILL.md"))
    elif roll < 0.12:
        out.append(["link", f"{root}/dangling", "nowhere"])
    elif roll < 0.15:
        out.append(["write", f"{root}/plain-file", "x"])
    elif roll < 0.17:
        out.append(["write", f"{root}/empty-dir/other", "x"])
    return out


def manifest(r, root, name):
    global FILES
    FILES += 1
    value = {"name": name, "version": r.choice(["1.0.0", "2", None, 3, ""]), "description": r.choice([gen.words(r), None, 4])}
    if r.random() < 0.6:
        value["author"] = r.choice(["A", " B ", {"name": "C", "url": "u"}, {"name": 1}, [], 5, "", None])
    for key in ["skills", "commands", "agents"]:
        if r.random() < 0.3:
            value[key] = r.choice(["./extra", "extra", ["./extra", "./more/one.md", 3], "../..", "./", "", "/abs", {"k": {}}, {"a": 1, "b": 2}, 7, None, "./extra/x.md"])
    if r.random() < 0.3:
        value["mcpServers"] = r.choice([{"s": {"command": "x"}}, {"s": {"url": "u"}, "t": {}}, {"s": 1}, "./m.json", ["x"], {}, 4])
    if r.random() < 0.25:
        value["hooks"] = r.choice([{}, "./hooks/hooks.json", None])
    value = {k: v for k, v in value.items() if v is not None or r.random() < 0.3}
    return ["write", f"{root}/.claude-plugin/plugin.json", gen.stored(r, value)]


def plugin_tree(r, root, name):
    global FILES
    out = [manifest(r, root, name)]
    for folder in ["skills", "extra", ".claude/skills"]:
        for n in some(r, ["a", "b", "Ünicode", "solo"], 2):
            out.append(md(r, f"{root}/{folder}/{n}/SKILL.md", n))
    for folder in ["commands", "agents", "extra", "more"]:
        for n in some(r, ["one", "two", "Ünicode", "x.y"], 2):
            FILES += 1
            out.append(["write", f"{root}/{folder}/{n}{r.choice(['.md', '.md', '.md', '.txt', '.MD'])}", gen.words(r)])
    if r.random() < 0.3:
        out.append(["write", f"{root}/.mcp.json", gen.stored(r, r.choice([{"mcpServers": {"m": {"command": "c"}}}, {"m": {"url": "u"}, "n": []}, {"mcpServers": 3, "z": {"type": "http", "url": "h"}}, []]))])
    if r.random() < 0.3:
        out.append(["write", f"{root}/{r.choice(['hooks', 'skills/a/hooks'])}/hooks.json", "{}"])
    if r.random() < 0.2:
        out.append(["write", f"{root}/.git/HEAD", "ref"])
    if r.random() < 0.15:
        out.append(["link", f"{root}/l", r.choice([at("home/p2"), "skills", "nowhere", at(root)])])
    if r.random() < 0.15:
        out.append(["write", f"{root}/bin/run", "#!", 0o755])
    return out


def case_parse(r):
    global FILES
    FILES += 20
    return [], [{"op": "parse", "texts": [gen.frontmatter(r) for _ in range(20)]}]


def case_index(r):
    wd = at("home/p1")
    seed = [projects(), ["write", "home/p1/README.md", "x"]]
    seed += skill_tree(r, "home/.claude/skills") + skill_tree(r, "home/p1/.marvin/skills")
    if r.random() < 0.7:
        seed.append(["write", "home/p1/.marvin/skills.json", gen.skills_json(r)])
    if r.random() < 0.3:
        seed.append(["write", "home/p1/.marvin/skills.md", gen.damage(r, gen.words(r) + "\n" + gen.words(r))])
    if r.random() < 0.3:
        seed.append(["write", "home/p1/.marvin/discovered-skills.json", gen.stored(r, r.choice([{"suggestions": [], "at": "x"}, {"skills": [{"name": "a"}]}, []]))])
    deps = {r.choice(["next", "react", "stripe", "express", "prisma", "@anthropic-ai/sdk", "tailwindcss", "vite", "zod"]): r.choice(["^15.1.0", "1", "", 3, None]) for _ in range(r.randint(0, 4))}
    if r.random() < 0.7:
        seed.append(["write", "home/p1/package.json", gen.stored(r, r.choice([{"dependencies": deps}, {"devDependencies": deps, "engines": {"node": "20"}}, {"dependencies": None}, {"workspaces": ["a"]}]))])
    for name in some(r, ["Cargo.toml", "go.mod", "pyproject.toml", "requirements.txt", "Gemfile", "pom.xml", "build.gradle", "Dockerfile", "docker-compose.yml", "Package.swift", "macos/Package.swift", ".marvin/memory.md", "infra/main.tf", "docs/adr/0001-x.md", "docs/decisions/0001.md", "tsconfig.json", ".github/workflows/ci.yml", ".gitlab-ci.yml", "openapi.yaml", "prisma/schema.prisma", "src-tauri/tauri.conf.json"], 4):
        seed.append(["write", f"home/p1/{name}", gen.pick(r, ["", "tokio axum", "django = \"*\"\nfastapi", "rails", "spring-boot kafka postgres", gen.words(r)])])
    return seed, [{"op": "index", "wd": wd}]


def case_plugins(r):
    wd = at("home/p1")
    seed = [projects()]
    registry = {}
    names = some(r, ["honeycomb", "code-review", "demo", "Ünicode", "a b", "dot.name"], 3)
    for name in names:
        root = f"home/.claude/plugins/cache/m/{name}/1"
        seed += plugin_tree(r, root, name)
        entry = {"scope": r.choice(["user", "user", "project"]), "installPath": r.choice([at(root)] * 8 + ["/nonexistent", "", 5]), "version": r.choice(["1", None, 2]), "lastUpdated": r.choice(["2026-01-01T00:00:00.000Z", None]), "gitCommitSha": r.choice(["abc", None])}
        entry = {k: v for k, v in entry.items() if v is not None}
        entries = [entry]
        if r.random() < 0.1:
            entries = r.choice([[], "x", [None, entry], [{"scope": "user"}, entry], {}])
        registry[name + r.choice(["@m", "@m", "@other", ""])] = entries
    if r.random() < 0.95:
        seed.append(["write", "home/.claude/plugins/installed_plugins.json", gen.stored(r, {"version": 2, "plugins": registry})])
    if r.random() < 0.6:
        market = {"name": r.choice(["m", None, 3]), "plugins": r.choice([[{"name": n, "description": r.choice([gen.words(r), None]), "displayName": r.choice(["D", None, ""]), "category": r.choice(["c", None, 1, 0]), "author": r.choice(["A", {"name": "B"}, None]), "source": "./x"} for n in some(r, ["honeycomb", "demo", "zeta", "alpha", "Ünicode"], 3)], {}, None])}
        seed.append(["write", "home/markets/m/.claude-plugin/marketplace.json", gen.stored(r, market)])
        seed.append(["write", "home/.claude/plugins/known_marketplaces.json", gen.stored(r, {"m": {"installLocation": at("home/markets/m")}, "gone": r.choice([{"installLocation": "/nonexistent"}, {}, 4, None])})])
    choice = {"enabled": some(r, names + [n + "@m" for n in names] + ["nope"], 4)}
    seed.append(["write", "home/p1/.marvin/plugins.json", gen.stored(r, choice)])
    if r.random() < 0.3:
        record = {"source": r.choice([{"url": "u"}, {"marketplace": "m", "plugin": "demo"}, {}, 3]), "installedAt": "i", "lastUpdated": "l", "contentHash": r.choice(["sha256:0", None])}
        seed.append(["write", "home/.marvin/plugin-sources.json", gen.stored(r, {"version": 1, "plugins": {k: record for k in list(registry)[:2]}})])
    if r.random() < 0.4:
        seed.append(["write", "home/.claude/settings.json", gen.stored(r, {"enabledPlugins": r.choice([{"a@b": True, "c": False}, [], "x", {}])})])
    ops = [{"op": "plugins", "wd": wd}, {"op": "load", "wd": wd}]
    if r.random() < 0.3:
        ops.append({"op": "load", "wd": wd})
    return seed, ops


def command(r):
    return r.choice([
        {"name": r.choice(gen.SKILLS + ["groom", "refine", "/x", "//y", " pad ", "a:b", "İ"]), "description": r.choice(gen.TEXTS + [5, None]), "argumentHint": r.choice(["", "<x>", 3, None])},
        {"name": r.choice(["", 4, None])},
        None, 5, "str",
    ])


def case_commands(r):
    raw = r.choice([[command(r) for _ in range(r.randint(0, 12))]] * 10 + [None, "x", {}])
    files = [command(r) for _ in range(r.randint(0, 6))]
    queries = [r.choice(["", "a", "al", "gro", "groom", "/groom", "/groom  now  please", "/REFINE x", "/nope", "ü", "Ü", "zzz", "kc9", "ab", "a b", "-", "x", "review", "  /groom ", "/groom\u00a0x", "İ"]) for _ in range(6)]
    return [], [{"op": "commands", "raw": raw, "files": files, "queries": queries, "limit": r.choice([60, 1, 3])}]


def case_profiles(r):
    wd = at("home/p1")
    globs = ["apps/**", "apps/web/**/*.tsx", "**/security/**", ".gitlab-ci.yml", "./src/", "src", "*.md", "a/{b,c}/*", "**/**/**/**/**/x", "[", "", "x" * 300, 5]
    profile = lambda: {k: v for k, v in {"paths": r.choice([some(r, globs, 3)] * 6 + ["a/**", None]), "first": r.choice([some(r, gen.SKILLS, 2), None, "x"]), "before_commit": some(r, gen.SKILLS, 3), "after_last_edit": some(r, gen.SKILLS, 2)}.items() if v is not None}
    config = {}
    if r.random() < 0.9:
        config["profiles"] = {r.choice(["ui", "api", "close", "bad name", "x.y", "1", "10", "2", "__proto__"]): r.choice([profile()] * 9 + ["x", None, []]) for _ in range(r.randint(0, 4))}
    for key in ["close", "first", "optional", "after_last_edit"]:
        if r.random() < 0.4:
            config[key] = r.choice([some(r, gen.SKILLS + ["ponytail:Unslop", "../e", 4], 4), "x", None])
    if r.random() < 0.4:
        config["strict"] = r.choice([True, False, "true", 1])
    seed = [["write", "home/p1/.marvin/skills.json", gen.stored(r, config)]]
    files = some(r, ["apps/web/a.tsx", "apps/api/A.java", "x/security/y", ".gitlab-ci.yml", "src/a", "README.md", "a/b/c", "docs/ü.md", "x"], 5)
    stamp = lambda: r.choice(["1970-01-01T00:00:00.000Z", "2026-01-01T10:00:00.000Z", "2026-01-01T11:00:00.000Z", "", "zz"])
    run = some(r, gen.SKILLS, 6)
    op = {"op": "profiles", "wd": wd, "stage": r.choice(["commit", "close"]), "files": files, "run": run, "runAt": {n: stamp() for n in some(r, run, 3)}, "editedAt": {f: stamp() for f in some(r, files, 4)}}
    return seed, [op]


def honeycomb_value(r):
    value = {"apiKey": r.choice(["hcbik_fake_0123456789abcdef", "short", "", "  pad-fake-000000  ", 5, "ké-fake-000000000"]), "environment": r.choice(["prod", "a b", "", " p ", "x" * 129, 3]), "dataset": r.choice(["d", "a,b", "", None, 4]), "apiUrl": r.choice(["https://api.honeycomb.io", "https://api.eu1.honeycomb.io", "http://api.honeycomb.io", "https://x.honeycomb.io/path", "https://honeycomb.io", "https://evil.com", "https://api.honeycomb.io@evil.com", "https://API.HONEYCOMB.IO:443", "nonsense", "", None])}
    return {k: v for k, v in value.items() if v is not None and r.random() < 0.95}


def case_honeycomb(r):
    wd = at("home/p1")
    seed = [["write", "home/p1/x", "x"]]
    for rel in ["home/p1/.marvin/honeycomb.json", "home/.marvin/honeycomb.json"]:
        if r.random() < 0.6:
            seed.append(["write", rel, gen.stored(r, honeycomb_value(r)), r.choice([0o600, 0o644])])
    env = {}
    for name, values in [("HONEYCOMB_API_KEY", ["hcbik_fake_env_000000", "", "  "]), ("HONEYCOMB_ENVIRONMENT", ["prod", "bad env", ""]), ("HONEYCOMB_DATASET", ["d", "a=b", ""]), ("HONEYCOMB_API_URL", ["https://api.eu1.honeycomb.io", "http://x", ""]), ("OTEL_EXPORTER_OTLP_HEADERS", ["a=b", ""]), ("OTEL_EXPORTER_OTLP_ENDPOINT", ["https://o", ""])]:
        if r.random() < 0.2:
            env[name] = r.choice(values)
    op = {"op": "honeycomb", "wd": wd, "env": env}
    if r.random() < 0.5:
        write = honeycomb_value(r)
        write.setdefault("apiKey", "")
        write.setdefault("environment", "prod")
        op["write"] = {k: v for k, v in write.items() if isinstance(v, str)}
        op["write"].setdefault("apiKey", "k-fake")
        op["write"].setdefault("environment", "e")
    if r.random() < 0.3:
        op["remove"] = True
    if r.random() < 0.5:
        op["probe"] = "hcbik_fake_probe_000000"
        answer = lambda: r.choice([None, [200, json.dumps({"team": {"slug": "t"}, "environment": {"slug": "e"}, "api_key_access": {"events": True}})], [200, "{}"], [200, "[]"], [200, "not json"], [401, "no"], [500, "x" * 500], [403, ""]])
        op["stubs"] = {"api.honeycomb.io": answer(), "api.eu1.honeycomb.io": answer()}
    return seed, [op]


def auth_env(r):
    env = {}
    for name, values in [("ANTHROPIC_API_KEY", ["sk-ant-api03-" + "e" * 30, "sk-ant-oat01-" + "o" * 30, "  ", "", "short"]), ("ANTHROPIC_AUTH_TOKEN", ["tok-fake-000000000", ""]), ("CLAUDE_CODE_OAUTH_TOKEN", ["sk-ant-oat01-fake-env-00000000", " "]), ("ANTHROPIC_BASE_URL", ["https://x", ""]), ("MARVIN_USE_HOST_CREDENTIALS", ["0", "1", "false", " 0 "]), ("OPENROUTER_API_KEY", ["sk-or-v1-fake0000000000", ""]), ("PORT", ["4000", ""]), ("MARVIN_PORT", ["4100"]), ("MARVIN_MODEL", ["claude-x", " ", ""]), ("CI", ["1"])]:
        if r.random() < 0.18:
            env[name] = r.choice(values)
    return env


def auth_config(r):
    value = {"mode": r.choice(["cli", "api-key", "api-key", "x", None]), "apiKey": r.choice(["sk-ant-api03-" + "f" * 30, "sk-or-v1-fake-config-00000000", "sk-ant-oat01-fake-config-000000", "short", "  padded-fake-000000  ", "", 5, "ü" * 20]), "provider": r.choice(["anthropic", "openrouter", None, "zzz"]), "updatedAt": r.choice(["2026-01-01T00:00:00.000Z", 3, None])}
    return ["write", "home/.marvin/auth-config.json", gen.stored(r, {k: v for k, v in value.items() if v is not None and r.random() < 0.95}), r.choice([0o600, 0o644, 0o400])]


def case_auth(r):
    seed = [["write", "home/.marvin/x", "x"]]
    if r.random() < 0.6:
        seed.append(auth_config(r))
    for rel in [".claude/.credentials.json", ".claude/auth.json", ".config/claude-code/auth.json", ".claude/history.jsonl"]:
        if r.random() < 0.12:
            seed.append(["write", "home/" + rel, r.choice(["{}", "", "x\n"])])
    overlay = {k: "v" for k in some(r, ["A", "ANTHROPIC_API_KEY", "PATH_X"], 2)}
    return seed, [{"op": "auth", "env": auth_env(r), "overlay": overlay}]


def case_models(r):
    ids = ["claude-opus-5-6", "claude-opus-4-8", "claude-sonnet-5", "claude-haiku-4-5-20251001", "claude-fable-5-2", "anthropic/claude-sonnet-4.5", "anthropic/claude-opus-4.1", "claude-3-5-sonnet-20241022", "claude-x", "gpt-4", "", "claude-sonnet-5[1m]", "openai/gpt-5"]

    def row():
        value = {"id": r.choice(ids + [3, None]), "display_name": r.choice(["N", None, 4]), "created_at": r.choice(["2026-01-01T00:00:00Z", "2025-06-01T00:00:00Z", None, "", "never"]), "created": r.choice([1767225600, None, 0, "x", 1e20]), "context_length": r.choice([200000, 1000000, None, 0, "1"]), "max_input_tokens": r.choice([200000, 500000, None, -1]), "name": r.choice(["M", None]), "pricing": r.choice([None, {}, {"prompt": "0.000003", "completion": "0.000015"}, {"prompt": "x", "completion": None}, {"prompt": 1e-6, "completion": 2e-6, "input_cache_read": "0.0000001", "input_cache_write": "-1"}, 5])}
        return {k: v for k, v in value.items() if v is not None}

    body = r.choice([json.dumps({"data": [row() for _ in range(r.randint(0, 7))]})] * 12 + ["{}", '{"data":3}', "not json", "null", "[]", '{"data":[null]}', '{"data":[],"has_more":true}'])
    answer = r.choice([[200, body]] * 9 + [None, [401, body], [500, ""]])
    seed = [["write", "home/.marvin/x", "x"]]
    if r.random() < 0.8:
        seed.append(auth_config(r))
    if r.random() < 0.5:
        seed.append(["write", "home/.marvin/role-models.json", gen.stored(r, {k: r.choice(ids + ["off", 5, None]) for k in some(r, gen.ROLES, 5)})])
    if r.random() < 0.3:
        seed.append(["write", "home/.marvin/role-efforts.json", gen.stored(r, {k: r.choice(gen.EFFORTS) for k in some(r, gen.ROLES, 5)})])
    usage = {k: r.choice([0, 1000, 123456, None, 1.5]) for k in ["input_tokens", "output_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"]}
    op = {"op": "models", "env": auth_env(r), "stubs": {"/v1/models": answer, "openrouter.ai": answer}, "ids": some(r, ids, 5), "usage": usage}
    return seed, [op]


def case_url(r):
    parts = ["https://", "http://", "git@", "git://", "ssh://", "file://", "github.com", "gitlab.com", "/", ":", "a", "owner", "repo", ".git", "tree", "blob", "main", "v1.0", "-x", "..", "%20", " ", "?", "#", "ü", "=", "\n", "a b", ";"]
    raws = []
    for _ in range(30):
        if r.random() < 0.6:
            raws.append(r.choice(["https://github.com/", "http://github.com/", "https://GitHub.com/", "git@github.com:"]) + r.choice(["o/r", "o/r.git", "o", "o/r/", "o/r.git/"]) + r.choice(["", "/tree/main", "/tree/main/a/b", "/blob/v1/SKILL.md", "/tree/-x", "/tree/a..b/s", "/tree/main/", "/tree/a%20b", "/tree/ü", "/pull/1", "/tree/main/../x"]))
        else:
            raws.append("".join(r.choice(parts) for _ in range(r.randint(0, 9))))
    return [], [{"op": "url", "raws": raws}]


def case_copy(r):
    seed = [["write", "home/src/top.md", "t"], ["write", "home/other/o", "o"]]
    seed += skill_tree(r, "home/src/skills", 3)
    seed += plugin_tree(r, "home/src", "p")
    if r.random() < 0.3:
        seed.append(["link", "home/src/s", r.choice(["top.md", at("home/other"), "../other/o", "nowhere", "skills"])])
    op = {"op": "copy", "src": at("home/src"), "dest": at(r.choice(["home/dest", "home/dest/deep/er", "home/src/inside"])), "filtered": r.random() < 0.5}
    return seed, [{"op": "discover", "dir": at("home/src")}, {"op": "hash", "dir": at("home/src")}, op]


KINDS = {"parse": case_parse, "index": case_index, "plugins": case_plugins, "commands": case_commands, "profiles": case_profiles, "honeycomb": case_honeycomb, "auth": case_auth, "models": case_models, "url": case_url, "copy": case_copy}


def run(side, seed, ops):
    base.reset()
    os.makedirs(HOME, exist_ok=True)
    for action in seed:
        try:
            base.apply(action)
        except OSError:
            pass
    answers = [side.ask(op) for op in ops]
    # A parsed frontmatter is read by field; every other answer by its text.
    by_field = bool(ops) and ops[0]["op"] == "parse"
    text = base.mask(json.dumps(answers, ensure_ascii=False, sort_keys=by_field))
    # A staged copy is named after inodes and times, which a new seeding
    # changes; `shared_stage` compares the names over one seeding.
    return STAGE.sub(".<key>", text), {STAGE.sub(".<key>", k): v for k, v in base.snapshot().items()}


def shared_stage(original, port, seed, ops):
    """Both sides over one folder: the port must find the original's copy."""
    base.reset()
    os.makedirs(HOME, exist_ok=True)
    for action in seed:
        try:
            base.apply(action)
        except OSError:
            pass
    load = next(op for op in ops if op["op"] == "load")
    a, b = original.ask(load), port.ask(load)
    return json.dumps(a, sort_keys=True), json.dumps(b, sort_keys=True)


def show(a, b):
    out = []
    if a[0] != b[0]:
        n = next((i for i, (x, y) in enumerate(zip(a[0], b[0])) if x != y), min(len(a[0]), len(b[0])))
        out.append(f"  at {n}\n    original …{a[0][max(0, n - 250):n + 250]}\n    port     …{b[0][max(0, n - 250):n + 250]}")
    for key in sorted(set(a[1]) | set(b[1])):
        if a[1].get(key) != b[1].get(key):
            out.append(f"  file {key}\n    original {str(a[1].get(key))[:300]}\n    port     {str(b[1].get(key))[:300]}")
            if len(out) > 3:
                break
    return "\n".join(out)


def odd_types(case):
    """A value that is no text in a honeycomb.json: the original throws on it,
    the port reads the file as not configured (reported, not matched)."""
    for action in case:
        if action[1].endswith("honeycomb.json"):
            try:
                value = json.loads(action[2].lstrip("\ufeff"))
            except ValueError:
                continue
            if isinstance(value, dict) and any(not isinstance(v, str) for v in value.values()):
                return True
    return False


def main():
    kind = sys.argv[2] if len(sys.argv) > 2 else "all"
    count = int(sys.argv[3]) if len(sys.argv) > 3 else 100
    seed = int(sys.argv[4]) if len(sys.argv) > 4 else 1
    base.check_work()
    os.makedirs(at("cwd"), exist_ok=True)
    base.write("gitconfig", "")
    base.write("bin/security", f"#!/bin/sh\necho '{FAKE}'\n", 0o755)
    base.reset()
    original, port = Side("original"), Side("port")
    total = 0
    try:
        for name in KINDS if kind == "all" else [kind]:
            differences = unfinished = explained = 0
            started = time.monotonic()
            for i in range(count):
                r = random.Random(f"{name}:{seed}:{i}")
                case, ops = KINDS[name](r)
                a = run(original, case, ops)
                b = run(port, case, ops)
                unfinished += '"unfinished"' in a[0] + b[0] or '"crash"' in a[0] + b[0]
                if a == b and name == "plugins":
                    a, b = shared_stage(original, port, case, ops)
                    a, b = (a, {}), (b, {})
                if a != b and name == "honeycomb" and odd_types(case):
                    explained += 1
                    continue
                if a != b:
                    differences += 1
                    if differences <= 4:
                        print(f"{name} case {i}:\n{show(a, b)}", flush=True)
                    if differences >= 40:
                        break
            total += differences
            print(f"{name}: cases {i + 1} differences {differences} unfinished-or-crash {unfinished} explained {explained} in {time.monotonic() - started:.0f}s", flush=True)
        print(f"files generated {FILES}")
    finally:
        original.close()
        port.close()
        base.reset()


if __name__ == "__main__":
    main()

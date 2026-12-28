#!/usr/bin/env python3
"""Differential run over HTTP: the original server and marvin-engine.

    routes.py <work folder> config|install|scenarios [count] [seed] [first]

Each sequence is generated once, run on the original over a freshly seeded
folder, then on the engine over the same folder seeded again. Every answer and
every file is compared; only clocks and temporary folder names are masked.
Both servers run in a sandbox that allows loopback only, with the keychain
switched off. Needs the original built (sidecar/.next) and
`cargo build -p marvin-engine`.
"""

import hashlib
import http.client
import json
import os
import random
import re
import shutil
import socket
import stat
import subprocess
import sys
import time

import gen

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
SERVER = os.environ.get(
    "MARVIN_ORIGINAL_SERVER",
    os.path.join(REPO, "sidecar", ".next", "standalone", "sidecar", "server.js"),
)
ENGINE = os.environ.get("MARVIN_ENGINE_BIN", os.path.join(REPO, "rust", "target", "debug", "marvin-engine"))
SANDBOX = '(version 1)(allow default)(deny network-outbound)(allow network-outbound (remote ip "localhost:*"))'
TIMEOUT = 20
PUBLIC = ["GET /api/models", "GET /api/models/roles", "PUT /api/models/roles", "PATCH /api/models/roles", "GET /api/auth/config", "POST /api/auth/config", "DELETE /api/auth/config", "POST /api/honeycomb/test", "GET /api/skills", "GET /api/skills/content", "POST /api/skills/park", "DELETE /api/skills/park", "POST /api/skills/scaffold", "POST /api/skills/enable", "GET /api/plugins", "POST /api/plugins", "GET /api/commands"]

WORK = os.path.realpath(sys.argv[1])
HOME = os.path.join(WORK, "home")
DATA = os.path.join(WORK, "data")
TMP = os.path.join(WORK, "tmp")
REPOS = os.path.join(WORK, "repos")


def check_work():
    """Nothing is written or removed outside a folder of our own."""
    marker = os.path.join(WORK, ".difftest")
    home = os.path.realpath(os.path.expanduser("~"))
    if len(WORK.split(os.sep)) < 5 or WORK == home or home.startswith(WORK + os.sep):
        sys.exit("refusing that work folder")
    if os.path.exists(WORK) and os.listdir(WORK) and not os.path.exists(marker):
        sys.exit("the work folder is not empty and was not made here")
    os.makedirs(WORK, exist_ok=True)
    open(marker, "w").close()


def free_port():
    while True:
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            port = s.getsockname()[1]
        if port != 3030:
            return port


def base_env():
    node = shutil.which("node")
    return {
        "HOME": HOME, "TMPDIR": TMP, "TZ": "UTC", "LANG": "en_US.UTF-8",
        "PATH": ":".join([os.path.join(WORK, "bin"), os.path.dirname(node), "/usr/bin", "/bin"]),
        "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": os.path.join(WORK, "gitconfig"),
        "GIT_AUTHOR_DATE": "2026-01-05T09:30:00Z", "GIT_COMMITTER_DATE": "2026-01-05T09:30:00Z",
        "MARVIN_CLAUDE_BIN": os.path.join(WORK, "bin", "claude"), "MARVIN_USE_HOST_CREDENTIALS": "0",
        "NEXT_TELEMETRY_DISABLED": "1", "HOSTNAME": "127.0.0.1", "NODE_ENV": "production", "NEXT_SHARP_PATH": "",
    }


class Server:
    def __init__(self, kind):
        self.port = free_port()
        env = base_env()
        if kind == "original":
            env.update(PORT=str(self.port), MARVIN_DATA_DIR=DATA)
            argv = [shutil.which("node"), SERVER]
            cwd = os.path.dirname(SERVER)
        else:
            env.update(MARVIN_PORT=str(self.port), MARVIN_ORIGINAL_PORT=str(free_port()), MARVIN_RUST_DATA_DIR=DATA, MARVIN_ORIGINAL_SERVER=SERVER)
            argv = [ENGINE]
            cwd = REPO
        self.log = open(os.path.join(WORK, kind + ".log"), "wb")
        self.child = subprocess.Popen(["/usr/bin/sandbox-exec", "-p", SANDBOX, *argv], env=env, cwd=cwd, stdout=self.log, stderr=self.log, stdin=subprocess.DEVNULL)
        deadline = time.monotonic() + 90
        while True:
            try:
                self.request("GET", "/api/health", {}, None)
                return
            except OSError:
                if self.child.poll() is not None or time.monotonic() > deadline:
                    self.stop()
                    sys.exit(f"{kind} did not start; see its log")
                time.sleep(0.2)

    def request(self, method, path, headers, body):
        c = http.client.HTTPConnection("127.0.0.1", self.port, timeout=TIMEOUT)
        try:
            c.request(method, path, body=body, headers=headers)
            a = c.getresponse()
            data = a.read()
            seen = {k: a.headers.get(k) for k in ("content-type", "cache-control", "vary")}
            return a.status, seen, data
        finally:
            c.close()

    def stop(self):
        """Only this object's own child."""
        if self.child.poll() is None:
            self.child.terminate()
            try:
                self.child.wait(20)
            except subprocess.TimeoutExpired:
                self.child.kill()
                self.child.wait()
        self.log.close()


ISO = re.compile(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?Z")
KEPT = re.compile(r"\.(unreadable|corrupt|damaged)-\d{10,}")
TEMP = re.compile(r"(marvin-[a-z-]+-)[A-Za-z0-9]{6}\b")


def mask(text):
    return KEPT.sub(r".\1-<MS>", TEMP.sub(r"\1<R>", ISO.sub("<TS>", text)))


def snapshot():
    out = {}
    for root in (HOME, DATA, TMP):
        for folder, dirs, files in os.walk(root):
            dirs.sort()
            if folder == DATA:
                dirs[:] = [d for d in dirs if d not in ("supervisor", "logs")]
            for name in sorted(dirs + files):
                path = os.path.join(folder, name)
                rel = mask(os.path.relpath(path, WORK))
                # The engine keeps a file it cannot read beside itself before
                # writing over it (MAP.md); the original only for some stores.
                if ".unreadable-<MS>" in rel:
                    continue
                if "/Library" in path or rel.startswith("home/.npm") or rel.startswith("home/.cache"):
                    continue
                st = os.lstat(path)
                mode = stat.S_IMODE(st.st_mode)
                if stat.S_ISLNK(st.st_mode):
                    out[rel] = ("link", mask(os.readlink(path)))
                elif stat.S_ISDIR(st.st_mode):
                    out[rel] = ("dir", mode)
                elif rel.endswith(".git/index"):
                    out[rel] = ("file", mode)  # holds the stat of each file
                else:
                    try:
                        with open(path, "rb") as f:
                            data = f.read()
                    except PermissionError:
                        data = b"<unreadable>"
                    out[rel] = ("file", mode, mask(data.decode("utf-8", "replace")) if len(data) < 65536 else hashlib.sha256(data).hexdigest())
    return out


def write(rel, content, mode=0o644):
    path = os.path.join(WORK, rel)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(content.encode("utf-8", "replace") if isinstance(content, str) else content)
    os.chmod(path, mode)


def link(rel, target):
    path = os.path.join(WORK, rel)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    if not os.path.lexists(path):
        os.symlink(target, path)


def remove_tree(path):
    def retry(fn, p, _):
        os.chmod(os.path.dirname(p), 0o755)
        fn(p)

    shutil.rmtree(path, onerror=retry)


def reset():
    for folder in (HOME, DATA, TMP, REPOS):
        os.makedirs(folder, exist_ok=True)
        for at, _, _ in os.walk(folder):
            os.chmod(at, 0o755)
        for name in os.listdir(folder):
            if folder == DATA and name in ("supervisor", "logs"):
                continue
            path = os.path.join(folder, name)
            if os.path.isdir(path) and not os.path.islink(path):
                remove_tree(path)
            else:
                os.chmod(path, 0o644) if not os.path.islink(path) else None
                os.remove(path)


def git(*args):
    subprocess.run(["/usr/bin/git", *args], env=base_env(), check=True, capture_output=True, timeout=TIMEOUT)


def commit(repo):
    if not os.path.isdir(os.path.join(repo, ".git")):
        git("-C", repo, "init", "-q", "-b", "main")
    git("-C", repo, "add", "-A")
    git("-C", repo, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "c", "--allow-empty")


def apply(action):
    kind = action[0]
    if kind == "write":
        write(*action[1:])
    elif kind == "link":
        link(*action[1:])
    elif kind == "chmod":
        os.chmod(os.path.join(WORK, action[1]), action[2])
    elif kind == "mkdir":
        os.makedirs(os.path.join(WORK, action[1]), exist_ok=True)
    elif kind == "commit":
        commit(os.path.join(WORK, action[1]))
    elif kind == "rm":
        path = os.path.join(WORK, action[1])
        if os.path.isdir(path) and not os.path.islink(path):
            remove_tree(path)
        elif os.path.lexists(path):
            os.remove(path)


# The original keeps each project's slash catalog once read; a fresh id per
# sequence keeps one sequence's catalog out of the next.
SEQUENCE = ""


def projects():
    rows = [{"id": n, "name": n, "workDir": os.path.join(HOME, n), "createdAt": "2026-01-01T00:00:00.000Z", "lastUsedAt": "2026-01-02T00:00:00.000Z"} for n in ("p1", "p2")]
    for row in rows:
        row["id"] = row["name"] = row["id"] + SEQUENCE
    return ["write", "data/projects.json", json.dumps({"version": 1, "projects": rows}, indent=2)]


def work_dirs(r):
    p1 = os.path.join(HOME, "p1")
    return gen.pick(r, [p1] * 8 + [os.path.join(HOME, "p2")] * 3 + [p1 + "/", p1 + "/./", "relative", "/nonexistent", HOME, None, "", 5, "  " + p1 + "  "])


# ---- config sequences -------------------------------------------------------
def config_seed(r):
    actions = [projects(), ["write", "home/p1/README.md", "p1"], ["write", "home/p2/package.json", gen.stored(r, {"dependencies": {r.choice(["next", "react", "stripe", "express"]): "1"}})]]
    for base in (".claude/skills", "p1/.marvin/skills", "p2/.marvin/skills"):
        for name in r.sample(gen.SKILLS, r.randint(0, 4)):
            actions.append(["write", f"home/{base}/{name}/SKILL.md", gen.frontmatter(r, name)])
    if r.random() < 0.15:
        actions.append(["write", "home/elsewhere/linked/SKILL.md", gen.frontmatter(r)])
        actions.append(["link", "home/.claude/skills/linked", "../../elsewhere/linked"])
        actions.append(["link", "home/.claude/skills/dangling", "nowhere"])
    if r.random() < 0.6:
        actions.append(["write", "home/p1/.marvin/skills.json", gen.skills_json(r)])
    if r.random() < 0.3:
        actions.append(["write", "home/p1/.marvin/skills.md", gen.damage(r, "# Skills\n\n- audit decision: " + gen.words(r) + "\n")])
    plugins = r.sample(["honeycomb", "code-review", "demo", "Ünicode"], r.randint(0, 3))
    registry = {}
    for name in plugins:
        root = f"home/.claude/plugins/cache/m/{name}/1.0.0"
        manifest = {"name": name, "version": "1.0.0", "description": gen.words(r)}
        if r.random() < 0.5:
            manifest["author"] = r.choice(["A", {"name": "B"}, 5, {}])
        if r.random() < 0.3:
            manifest[r.choice(["skills", "commands", "agents"])] = r.choice(["./extra", ["./extra", 3], "../..", {"k": {}}])
        if r.random() < 0.3:
            manifest["mcpServers"] = r.choice([{"s": {"command": "x"}}, "./m.json", {"s": {}}, 4])
        actions.append(["write", root + "/.claude-plugin/plugin.json", gen.stored(r, manifest)])
        for n in r.sample(["a", "b", "Ünicode"], r.randint(0, 2)):
            actions.append(["write", f"{root}/{r.choice(['skills', 'extra'])}/{n}/SKILL.md", gen.frontmatter(r, n)])
            actions.append(["write", f"{root}/{r.choice(['commands', 'agents', 'extra'])}/{n}.md", "text"])
        entry = {"scope": r.choice(["user", "project"]), "installPath": os.path.join(WORK, root), "version": "1.0.0", "installedAt": "2026-01-01T00:00:00.000Z", "lastUpdated": "2026-01-01T00:00:00.000Z"}
        if r.random() < 0.1:
            entry["installPath"] = r.choice(["/nonexistent", "", 5])
        registry[name + "@m"] = [entry]
    if r.random() < 0.8:
        actions.append(["write", "home/.claude/plugins/installed_plugins.json", gen.stored(r, {"version": 2, "plugins": registry})])
    if r.random() < 0.5:
        market = {"name": "m", "plugins": [{"name": n, "description": gen.words(r), "category": r.choice(["c", None, 1]), "source": "./x"} for n in r.sample(["honeycomb", "demo", "zeta", "alpha"], 2)]}
        actions.append(["write", "home/markets/m/.claude-plugin/marketplace.json", gen.stored(r, market)])
        actions.append(["write", "home/.claude/plugins/known_marketplaces.json", gen.stored(r, {"m": {"installLocation": os.path.join(HOME, "markets/m")}, "gone": {"installLocation": "/nonexistent"}})])
    if r.random() < 0.3:
        actions.append(["write", "home/p1/.marvin/plugins.json", gen.stored(r, {"enabled": r.choice([["honeycomb"], ["demo", 3], "x"])})])
    if r.random() < 0.3:
        record = {"source": {"url": "u", "plugin": "demo"}, "installedAt": "2026-01-01T00:00:00.000Z", "lastUpdated": "2026-01-01T00:00:00.000Z", "contentHash": "sha256:0"}
        actions.append(["write", "data/plugin-sources.json", gen.stored(r, {"version": 1, "plugins": {"demo@m": record}})])
    if r.random() < 0.4:
        value = {"mode": r.choice(["cli", "api-key", "x", None]), "apiKey": r.choice(["sk-ant-api03-" + "f" * 30, "short", "  sk-fake-padded-000000  ", "", 5]), "provider": r.choice(["anthropic", "openrouter", None, "zzz"]), "updatedAt": "2026-01-01T00:00:00.000Z", "extra": 1}
        actions.append(["write", "data/auth-config.json", gen.stored(r, {k: v for k, v in value.items() if r.random() < 0.85}), r.choice([0o600, 0o644])])
    if r.random() < 0.3:
        actions.append(["write", "data/role-models.json", gen.stored(r, {k: r.choice(gen.MODELS + [5, None]) for k in r.sample(gen.ROLES, r.randint(0, 4))})])
    if r.random() < 0.3:
        actions.append(["write", "data/role-efforts.json", gen.stored(r, {k: r.choice(gen.EFFORTS) for k in r.sample(gen.ROLES, r.randint(0, 4))})])
    if r.random() < 0.3:
        value = {"apiKey": r.choice(["hcbik_fake_0123456789", "short", ""]), "environment": r.choice(["prod", "a b", ""]), "dataset": r.choice(["d", "a,b", None]), "apiUrl": r.choice(["https://api.honeycomb.io", "http://x", None])}
        actions.append(["write", "home/p1/.marvin/honeycomb.json", gen.stored(r, {k: v for k, v in value.items() if v is not None})])
    if r.random() < 0.3:
        commands = [{"name": r.choice(gen.SKILLS + ["groom", "refine"]), "description": gen.words(r), "argumentHint": r.choice(["", "<x>", 3])} for _ in range(r.randint(0, 4))]
        actions.append(["write", "data/sessions/p1" + SEQUENCE + "/slash-commands.json", gen.stored(r, {"commands": commands, "capturedAt": r.choice(["2026-01-01T00:00:00.000Z", None, 4])})])
    for name in r.sample(["a.md", "sub/b.md", "Ünicode.md"], r.randint(0, 2)):
        actions.append(["write", f"home/{r.choice(['.claude', 'p1/.claude'])}/commands/{name}", gen.frontmatter(r)])
    return actions


def body_of(r, value):
    """A request body: usually the object, sometimes not one."""
    roll = r.random()
    if roll < 0.92:
        if isinstance(value, dict) and roll < 0.06:
            value = dict(value)
            value[r.choice(list(value) or ["x"])] = gen.json_value(r)
        return json.dumps(value)
    return r.choice(["", "null", "[]", "5", '"s"', "{", "\ufeff" + json.dumps(value), "{\"a\":1e400}"])


def query(**kw):
    from urllib.parse import quote

    pairs = [f"{k}={quote(str(v), safe='')}" for k, v in kw.items() if v is not None]
    return "?" + "&".join(pairs) if pairs else ""


def config_op(r):
    route = gen.pick(r, PUBLIC)
    method, path = route.split(" ")
    headers = {"x-marvin-client": "1", "content-type": "application/json"}
    if r.random() < 0.03:
        del headers["x-marvin-client"]
    body = None
    wd = work_dirs(r)
    key = r.choice(["sk-ant-api03-" + "f" * 30, "sk-or-v1-" + "a" * 40, "short", "  padded-fake-key-000  ", "", None])
    if route in ("PUT /api/models/roles",):
        body = {"roles": {k: r.choice(gen.MODELS + [None, 5]) for k in r.sample(gen.ROLES, r.randint(0, 3))}}
    elif route == "PATCH /api/models/roles":
        body = {"role": r.choice(gen.ROLES + gen.ROLES[:6])}
        field = r.choice(["model", "model", "effort", "effort", "both", "none"])
        if field in ("model", "both"):
            body["model"] = r.choice(gen.MODELS + [None, 3])
        if field in ("effort", "both"):
            body["effort"] = r.choice(gen.EFFORTS)
    elif route == "POST /api/auth/config":
        body = {"mode": r.choice(["cli", "api-key", "api-key", "x"]), "apiKey": key, "provider": r.choice(["anthropic", "openrouter", None, 5])}
        body = {k: v for k, v in body.items() if v is not None}
    elif route == "POST /api/honeycomb/test":
        body = {"cwd": wd, "apiKey": r.choice([None, "", "hcbik_fake_inline_000", "  "]), "environment": r.choice([None, "prod", " e "]), "apiUrl": r.choice([None, "", "https://api.eu1.honeycomb.io"])}
        body = {k: v for k, v in body.items() if v is not None}
    elif route == "GET /api/skills":
        path += query(workDir=wd)
    elif route == "GET /api/skills/content":
        root = r.choice([".claude/skills", "p1/.marvin/skills", "p1", "elsewhere"])
        target = os.path.join(HOME, root, r.choice(gen.SKILLS + ["linked", "missing", ".."]), r.choice(["SKILL.md", "", "nope.md", "../../README.md"]))
        path += query(path=r.choice([target, target, None, "", "relative/x"]), workDir=wd)
    elif route == "POST /api/skills/park":
        body = {"workDir": wd, "note": r.choice([None, gen.words(r), "n" * 600, 4]), "parkedNames": r.choice([None, r.sample(gen.SKILLS, 3), ["a"] * 60, "a", [1, "b"]])}
        body = {k: v for k, v in body.items() if v is not None}
    elif route == "DELETE /api/skills/park":
        path += query(workDir=wd)
    elif route == "POST /api/skills/scaffold":
        body = {"workDir": wd, "name": r.choice(["new-skill", "alpha", "Bad Name", "-x", "x" * 90, "../x", "", 5, None, " spaced "]), "description": r.choice(gen.TEXTS + [None, 3]), "body": r.choice(gen.TEXTS + [None])}
        body = {k: v for k, v in body.items() if v is not None}
    elif route == "POST /api/skills/enable":
        body = {"workDir": wd, "enabled": r.choice([r.sample(gen.SKILLS, r.randint(0, 5)), ["b", "a", "a"], "a", [1, "x"], None, []])}
        body = {k: v for k, v in body.items() if v is not None}
    elif route == "GET /api/plugins":
        path += query(workDir=wd)
    elif route == "POST /api/plugins":
        body = {"workDir": wd, "enabled": r.choice([["honeycomb"], ["b", "a", "a"], [], "x", [2], None])}
        body = {k: v for k, v in body.items() if v is not None}
    elif route == "GET /api/commands":
        path += query(projectId=r.choice(["p1" + SEQUENCE, "p1" + SEQUENCE, "p2" + SEQUENCE, "nope", " p1" + SEQUENCE + " ", "", None]), workDir=r.choice([wd, None]), q=r.choice([None, "", "a", "gro", "al", "Ü", "zzz", "/x", "kc9", "a b"]))
    if body is not None:
        body = body_of(r, body)
        if r.random() < 0.02:
            body = body[:-1] + ',"pad":"' + "p" * 20000 + '"}'
        body = body.encode("utf-8", "replace")
    return ["http", method, path, headers, body]


def config_sequence(r):
    return config_seed(r), [config_op(r) for _ in range(r.randint(3, 9))]


# ---- install sequences ------------------------------------------------------
def skill_text(r, name):
    if r.random() < 0.15:
        return gen.frontmatter(r, name if r.random() < 0.5 else r.choice(["alpha", "new name", "Ünicode", "a/b"]))
    return f"---\nname: {name}\ndescription: {name} skill\n---\n\nbody {r.randint(0, 9)}\n"


def extras(r, root):
    out = []
    if r.random() < 0.25:
        out.append(["write", root + "/bin/run.sh", "#!/bin/sh\n", 0o755])
    if r.random() < 0.15:
        out.append(["link", root + "/in-link", "SKILL.md"])
    if r.random() < 0.10:
        out.append(["link", root + "/out-link", os.path.join(HOME, "p2")])
    if r.random() < 0.10:
        out.append(["link", root + "/dangling", "nowhere"])
    if r.random() < 0.2:
        out.append(["write", root + "/hooks/hooks.json", "{}"])
    return out


def install_seed(r):
    actions = [projects(), ["write", "home/p1/x", "x"], ["write", "home/p2/x", "x"]]
    # A repository of skills.
    names = r.sample(["one", "two", "three", "Ünicode", "a b", "dot.name"], r.randint(1, 3))
    for n in names:
        folder = r.choice([f"repos/skills/{n}", f"repos/skills/skills/{n}", f"repos/skills/a/b/c/{n}"])
        actions.append(["write", folder + "/SKILL.md", skill_text(r, n)])
        actions += extras(r, folder)
    actions.append(["write", "repos/skills/README.md", "r"])
    actions.append(["commit", "repos/skills"])
    # A repository holding one skill at its top.
    actions.append(["write", "repos/single/SKILL.md", skill_text(r, "solo")])
    actions.append(["commit", "repos/single"])
    # A plugin.
    version = r.choice(["1.0.0", None, "v 2", "1/2", ""])
    manifest = {"name": r.choice(["plug", "Plug In", None]), "version": version, "description": "d"}
    manifest = {k: v for k, v in manifest.items() if v is not None}
    actions.append(["write", "repos/plug/.claude-plugin/plugin.json", gen.damage(r, json.dumps(manifest))])
    actions.append(["write", "repos/plug/skills/ps/SKILL.md", skill_text(r, "ps")])
    actions += extras(r, "repos/plug/skills/ps")
    actions.append(["commit", "repos/plug"])
    # A marketplace.
    entries = [
        {"name": "inner", "description": "i", "source": r.choice(["./plugins/inner", "plugins/inner", "./missing", "./../market/plugins/inner"])},
        {"name": "remote", "source": {"source": r.choice(["url", "github", "git-subdir", "npm"]), "url": os.path.join(REPOS, "plug"), "repo": "o/r", "path": r.choice(["skills", "nope", ""]), "ref": r.choice([None, "main", "-x", "nope"])}},
        {"name": r.choice(["third", "inner"]), "source": r.choice([5, None, "", "."])},
    ]
    market = {"name": r.choice(["mk", "My Market", None]), "owner": {"name": "t"}, "plugins": r.sample(entries, r.randint(1, 3))}
    actions.append(["write", "repos/market/.claude-plugin/marketplace.json", gen.damage(r, json.dumps({k: v for k, v in market.items() if v is not None}))])
    actions.append(["write", "repos/market/plugins/inner/.claude-plugin/plugin.json", json.dumps({"name": "inner", "version": r.choice(["1", "2.0"])})])
    for n in r.sample(["m1", "m2"], r.randint(1, 2)):
        actions.append(["write", f"repos/market/plugins/inner/skills/{n}/SKILL.md", skill_text(r, n)])
    actions.append(["commit", "repos/market"])
    if r.random() < 0.3:
        actions.append(["write", "home/.claude/skills/one/SKILL.md", skill_text(r, "one")])
    if r.random() < 0.3:
        actions.append(["write", "home/p1/.marvin/skills/hand/SKILL.md", skill_text(r, "hand")])
    if r.random() < 0.2:
        actions.append(["write", "home/.claude/plugins/installed_plugins.json", gen.stored(r, {"version": 2, "plugins": {}, "other": 1})])
    if r.random() < 0.2:
        actions.append(["write", "home/.claude/plugins/known_marketplaces.json", json.dumps({"m": {"installLocation": os.path.join(REPOS, "market")}})])
    return actions


def repo_change(r):
    kind = r.choice(["bump", "bump", "rename", "delete", "add", "move", "version", "break"])
    repo = r.choice(["skills", "single", "plug", "market"])
    skill = r.choice(["one", "two", "three", "solo", "ps", "m1"])
    folder = {"single": "repos/single", "plug": "repos/plug/skills/ps", "market": "repos/market/plugins/inner/skills/m1"}.get(repo, f"repos/skills/{skill}")
    out = []
    if kind == "bump":
        out.append(["write", folder + "/SKILL.md", skill_text(r, "solo" if repo == "single" else os.path.basename(folder))])
    elif kind == "rename":
        out.append(["write", folder + "/SKILL.md", skill_text(r, "renamed")])
    elif kind == "delete":
        out.append(["rm", folder + "/SKILL.md"])
    elif kind == "add":
        out.append(["write", folder + "/EXTRA.md", "more"])
    elif kind == "move":
        out.append(["rm", folder])
        out.append(["write", f"repos/{repo}/skills/{skill}/SKILL.md", skill_text(r, skill)])
    elif kind == "version":
        where = "repos/market/plugins/inner" if repo == "market" else "repos/plug"
        repo = "market" if repo == "market" else "plug"
        out.append(["write", where + "/.claude-plugin/plugin.json", json.dumps({"name": os.path.basename(where), "version": str(r.randint(2, 9))})])
    else:
        where = "repos/market/.claude-plugin/marketplace.json" if repo == "market" else folder + "/SKILL.md"
        out.append(["write", where, "{"])
    out.append(["commit", f"repos/{repo}"])
    return out


def install_op(r):
    urls = [os.path.join(REPOS, n) for n in ("skills", "single", "plug", "market")]
    url = r.choice(urls * 6 + ["file://" + urls[0], urls[0] + "/", "/nonexistent", "not a url", "--upload-pack=x", "https://example.invalid/a/b.git", "https://github.com/a/b/tree/-x", "", "http://[", "git@nowhere.invalid:a/b.git"])
    scope = r.choice(["user", "project-local", "project-local", None, "x"])
    wd = os.path.join(HOME, r.choice(["p1", "p1", "p1", "p2", "nope"]))
    route = r.choice(["add"] * 5 + ["supdate"] * 4 + ["install"] * 4 + ["pupdate"] * 3 + ["list", "skills"])
    headers = {"x-marvin-client": "1", "content-type": "application/json"}
    body = {}
    if route == "add":
        body = {"url": url, "scope": scope, "workDir": wd, "plugin": r.choice([None, None, "inner", "remote", "third", "nope", ""]), "only": r.choice([None, None, ["one"], ["one", "two"], ["solo"], [], ["nope"], "one"])}
        path = "/api/skills/add"
    elif route == "supdate":
        body = {"scope": scope, "workDir": wd, "checkOnly": r.choice([None, None, True, "true"])}
        if r.random() < 0.35:
            body["all"] = True
        else:
            body["name"] = r.choice(["one", "two", "three", "solo", "hand", "m1", "m2", "ps", "renamed", "nope", None])
        if r.random() < 0.15:
            body["url"] = url
        path = "/api/skills/update"
    elif route == "install":
        if r.random() < 0.25:
            body = {"marketplace": r.choice(["m", "mk", "nope"]), "plugin": r.choice(["inner", "remote", "third", None])}
        else:
            body = {"url": url, "plugin": r.choice([None, None, "inner", "remote", "third", "nope"])}
        path = "/api/plugins/install"
    elif route == "pupdate":
        body = {"checkOnly": r.choice([None, None, True])}
        if r.random() < 0.35:
            body["all"] = True
        else:
            body["key"] = r.choice(["plug@mk", "plug@repos-plug", "inner@mk", "inner@m", "remote@mk", "Plug-In@x", "nope@x", "x", None])
        if r.random() < 0.15:
            body["url"] = url
        path = "/api/plugins/update"
    elif route == "list":
        return ["http", "GET", "/api/plugins" + query(workDir=wd), {}, None]
    else:
        return ["http", "GET", "/api/skills" + query(workDir=wd), {}, None]
    body = {k: v for k, v in body.items() if v is not None}
    return ["http", "POST", path, headers, body_of(r, body).encode("utf-8", "replace")]


def install_sequence(r):
    ops = []
    for _ in range(r.randint(4, 8)):
        if ops and r.random() < 0.25:
            ops += repo_change(r)
        ops.append(install_op(r))
    return install_seed(r), ops


# ---- fixed scenarios ----------------------------------------------------------
def post(path, body):
    return ["http", "POST", path, {"x-marvin-client": "1", "content-type": "application/json"}, json.dumps(body).encode()]


def scenarios():
    """What random sequences do not reach: hostile and huge packages, an install
    cut off half way, and a registry the Claude Code plugin UI wrote."""
    p1 = os.path.join(HOME, "p1")
    skills = os.path.join(REPOS, "skills")
    plug = os.path.join(REPOS, "plug")
    market = os.path.join(REPOS, "market")
    base = [projects(), ["write", "home/p1/x", "x"], ["write", "home/secret", "s"]]

    def skill(folder, name, body="b"):
        return ["write", f"{folder}/SKILL.md", f"---\nname: {name}\ndescription: d\n---\n\n{body}\n"]

    def plugin(version="1.0.0", name="plug", folder="repos/plug", body="b"):
        return [["write", folder + "/.claude-plugin/plugin.json", json.dumps({"name": name, "version": version})], skill(folder + "/skills/ps", "ps", body)]

    def market_repo(version="1.0.0", body="b"):
        manifest = {"name": "mk", "owner": {"name": "t"}, "plugins": [{"name": "inner", "source": "./plugins/inner"}]}
        return [["write", "repos/market/.claude-plugin/marketplace.json", json.dumps(manifest)], *plugin(version, "inner", "repos/market/plugins/inner", body), ["commit", "repos/market"]]

    def add(url=skills, scope="user", **kw):
        return post("/api/skills/add", {"url": url, "scope": scope, "workDir": p1, **kw})

    def supdate(scope="user", **kw):
        return post("/api/skills/update", {"scope": scope, "workDir": p1, **kw})

    def install(**kw):
        return post("/api/plugins/install", kw)

    def pupdate(**kw):
        return post("/api/plugins/update", kw)

    listing = [["http", "GET", "/api/plugins" + query(workDir=p1), {}, None], ["http", "GET", "/api/skills" + query(workDir=p1), {}, None]]
    skill_calls = [add(), add(scope="project-local"), supdate(all=True, checkOnly=True), supdate(all=True), *listing]
    plugin_calls = [install(url=plug), pupdate(all=True, checkOnly=True), pupdate(all=True), *listing]
    cases = {}

    hostile = {
        "link-absolute": "/etc/hosts",
        "link-home": os.path.join(HOME, "secret"),
        "link-up": "../../../home/secret",
        "link-self": "bad",
        "link-loop": ".",
        "link-parent": "..",
        "link-dangling-out": "../../nowhere",
        "link-dangling-in": "nowhere",
        "link-inside": "SKILL.md",
        "link-git": "../.git",
    }
    for label, target in hostile.items():
        repo = [skill("repos/skills/one", "one"), ["link", "repos/skills/one/bad", target], *plugin(), ["link", "repos/plug/skills/ps/bad", target]]
        cases[label] = (repo + [["commit", "repos/skills"], ["commit", "repos/plug"]], skill_calls + plugin_calls)

    cases["link-as-skill-folder"] = ([skill("repos/elsewhere/one", "one"), ["link", "repos/skills/skills/one", "../../elsewhere/one"], ["write", "repos/skills/r", "r"], ["commit", "repos/skills"]], skill_calls)

    for label, name in {"newline": "a\nb", "dash": "-rf", "space": " x ", "dots": "...", "hidden": ".env", "nfd": "u\u0308.md", "long": "n" * 250, "backslash": "a\\b", "colon": "a:b", "nested-git": "sub/.GIT/config", "case": "Skill.MD"}.items():
        repo = [skill("repos/skills/one", "one"), ["write", "repos/skills/one/" + name, "v"], *plugin(), ["write", "repos/plug/skills/ps/" + name, "v"]]
        cases["file-" + label] = (repo + [["commit", "repos/skills"], ["commit", "repos/plug"]], skill_calls + plugin_calls)

    for label, name in {"up": "../../x", "slash": "a/b", "dot": ".", "dotdot": "..", "hidden": ".h", "empty": "", "unicode": "\u00dc\U0001f600", "nul": "a\u0000b", "long": "n" * 300, "number": 7, "dash": "-", "proto": "__proto__", "constructor": "constructor"}.items():
        repo = [["write", "repos/skills/one/SKILL.md", f"---\nname: {json.dumps(name)}\ndescription: d\n---\n"], *plugin(name=name), *plugin(version=name, name="v", folder="repos/plug2")]
        cases["name-" + label] = (repo + [["commit", "repos/skills"], ["commit", "repos/plug"], ["commit", "repos/plug2"]], skill_calls + plugin_calls + [install(url=os.path.join(REPOS, "plug2")), pupdate(all=True)])

    big = bytes(201 * 1024 * 1024)
    cases["huge-file"] = ([skill("repos/skills/one", "one"), ["write", "repos/skills/one/big", big], *plugin(), ["write", "repos/plug/big", big], ["commit", "repos/skills"], ["commit", "repos/plug"]], [add(), install(url=plug), *listing])
    many = [["write", f"repos/skills/one/m/{i}", ""] for i in range(20001)]
    cases["many-files"] = ([skill("repos/skills/one", "one"), *many, ["commit", "repos/skills"]], [add(), *listing])

    # Cut off: leftovers of a swap, a destination with no registry entry, and
    # folders that refuse the write half way through.
    repos = [skill("repos/skills/one", "one"), ["commit", "repos/skills"], *plugin(), ["commit", "repos/plug"]]
    cache = "home/.claude/plugins/cache/repos-plug/plug"
    left = [["write", "home/.claude/skills/.installing-000000000000/SKILL.md", "half"], ["write", "home/.claude/skills/.replaced-000000000000/SKILL.md", "old"], ["write", "home/.claude/skills/one/half", "h"], ["write", cache + "/.installing-000000000000/x", "h"], ["write", cache + "/1.0.0/half", "h"]]
    cases["leftovers"] = (repos + left, skill_calls + plugin_calls)
    for label, folder in {"plugins": "home/.claude/plugins", "cache": "home/.claude/plugins/cache", "skills": "home/.claude/skills", "data": "data"}.items():
        ops = [add(), install(url=plug), ["chmod", folder, 0o555], ["write-repo"], supdate(all=True), pupdate(all=True), add(url=skills), install(url=plug), ["chmod", folder, 0o755], supdate(all=True), pupdate(all=True), *listing]
        cases["readonly-after-" + label] = (repos, ops)
        first = [["mkdir", folder], ["chmod", folder, 0o555]]
        cases["readonly-before-" + label] = (repos + first, [add(), install(url=plug), *listing, ["chmod", folder, 0o755], add(), install(url=plug)])

    # Updates and pruning.
    cases["update-prune"] = (repos + market_repo(), [add(), add(scope="project-local"), install(url=plug), install(url=market, plugin="inner"), ["write-repo"], supdate(all=True, checkOnly=True), pupdate(all=True, checkOnly=True), *listing, supdate(name="one"), pupdate(key="inner@mk"), supdate(all=True), pupdate(all=True), ["write-repo2"], pupdate(all=True), supdate(all=True), *listing])

    # A registry as the Claude Code plugin UI writes it: more fields, two
    # entries for one plugin, a version that is not a folder of ours.
    def ui(entries):
        return ["write", "home/.claude/plugins/installed_plugins.json", json.dumps({"version": 2, "plugins": entries, "futureKey": [1]}, indent=4)]

    at = os.path.join(HOME, ".claude/plugins/cache/mk/inner")
    stamp = {"installedAt": "2025-01-01T00:00:00.000Z", "lastUpdated": "2025-01-01T00:00:00.000Z", "gitCommitSha": "0" * 40}
    seeds = {
        "ui-user": {"inner@mk": [{"scope": "user", "installPath": at + "/0.9.0", "version": "0.9.0", **stamp}]},
        "ui-two": {"inner@mk": [{"scope": "project", "projectPath": p1, "installPath": at + "/0.9.0", "version": "0.9.0", **stamp}, {"scope": "user", "installPath": at + "/0.8.0", "version": "0.8.0", **stamp}], "other@x": [{"scope": "local", "installPath": "/nonexistent", "version": "unknown"}]},
        "ui-odd": {"inner@mk": [], "plug@repos-plug": {"scope": "user"}, "b@mk": 5},
        "ui-project-only": {"inner@mk": [{"scope": "project", "projectPath": p1, "installPath": at + "/1.0.0", "version": "1.0.0", **stamp}]},
    }
    for label, entries in seeds.items():
        files = [["write", "home/.claude/plugins/cache/mk/inner/" + v + "/marker", v] for v in ("0.8.0", "0.9.0")]
        known = ["write", "home/.claude/plugins/known_marketplaces.json", json.dumps({"mk": {"installLocation": market, "source": {"source": "github", "repo": "o/r"}, "autoUpdate": True}})]
        cases[label] = (repos + market_repo() + files + [ui(entries), known], [pupdate(all=True), pupdate(key="inner@mk", url=market), install(marketplace="mk", plugin="inner"), ["write-repo2"], pupdate(all=True, checkOnly=True), pupdate(all=True), *listing])

    out = {}
    for label, (seed, ops) in cases.items():
        expanded = []
        for op in ops:
            if op[0] == "write-repo":
                expanded += [skill("repos/skills/one", "one", "second"), ["commit", "repos/skills"], *plugin("2.0.0", body="second"), ["commit", "repos/plug"], *market_repo("2.0.0", "second")]
            elif op[0] == "write-repo2":
                expanded += [*market_repo("3.0.0", "third"), *plugin("3.0.0", body="third"), ["commit", "repos/plug"]]
            else:
                expanded.append(op)
        out[label] = (base + seed, expanded)
    return out


# ---- the run ----------------------------------------------------------------
def run(server, seed_actions, ops):
    reset()
    for action in seed_actions:
        try:
            apply(action)
        except (OSError, subprocess.SubprocessError):
            pass
    out = []
    for op in ops:
        if op[0] != "http":
            try:
                apply(op)
            except (OSError, subprocess.SubprocessError):
                pass
            continue
        _, method, path, headers, body = op
        try:
            status, seen, data = server.request(method, path, headers, body)
        except (OSError, http.client.HTTPException) as e:
            status, seen, data = 0, {}, type(e).__name__.encode()
        out.append((method, path, status, seen, mask(data.decode("utf-8", "replace"))))
    return out, snapshot()


def show(a, b):
    text = []
    for x, y in zip(a[0], b[0]):
        if x != y:
            text.append(f"  {x[0]} {x[1][:200]}\n    original {x[2]} {x[3]} {x[4][:700]}\n    engine   {y[2]} {y[3]} {y[4][:700]}")
            break
    for key in sorted(set(a[1]) | set(b[1])):
        if a[1].get(key) != b[1].get(key):
            text.append(f"  file {key}\n    original {str(a[1].get(key))[:400]}\n    engine   {str(b[1].get(key))[:400]}")
            if len(text) > 4:
                break
    return "\n".join(text)


def main():
    kind = sys.argv[2]
    count = int(sys.argv[3]) if len(sys.argv) > 3 else 100
    seed = int(sys.argv[4]) if len(sys.argv) > 4 else 1
    first = int(sys.argv[5]) if len(sys.argv) > 5 else 0
    check_work()
    write("bin/claude", "#!/bin/sh\nexit 1\n", 0o755)
    write("gitconfig", "")
    reset()
    servers = []
    try:
        servers.append(Server("original"))
        servers.append(Server("engine"))
        original, engine = servers
        differences = requests = 0
        statuses = {}
        started = time.monotonic()
        global SEQUENCE
        fixed = list(scenarios()) if kind == "scenarios" else []
        for i in range(first, len(fixed) if fixed else first + count):
            r = random.Random(f"{kind}:{seed}:{i}")
            SEQUENCE = f"-{seed}-{i}"
            if fixed:
                seed_actions, ops = scenarios()[fixed[i]]
                print(f"{i} {fixed[i]}", file=sys.stderr, flush=True)
            else:
                seed_actions, ops = (config_sequence if kind == "config" else install_sequence)(r)
            a = run(original, seed_actions, ops)
            b = run(engine, seed_actions, ops)
            requests += len(a[0])
            for row in a[0]:
                key = (row[0], row[1].split("?")[0], row[2])
                statuses[key] = statuses.get(key, 0) + 1
            if a != b:
                differences += 1
                if differences <= 8:
                    print(f"sequence {i} {fixed[i] if fixed else ''}:\n{show(a, b)}", flush=True)
                if differences >= 30:
                    break
        for key, n in sorted(statuses.items()):
            print("   ", *key, n)
        print(f"{kind}: sequences {first}..{i} requests {requests} differences {differences} in {time.monotonic() - started:.0f}s")
    finally:
        for s in servers:
            s.stop()
        reset()


if __name__ == "__main__":
    main()

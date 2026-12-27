"""Send the same requests to the original engine and to marvin-engine, each on
its own copy of an invented world, and compare the answers, the files and git.

Run through run.py. Nothing here touches anything outside BASE."""

import collections
import hashlib
import http.client
import json
import os
import re
import shutil
import signal
import subprocess
import time
import urllib.parse

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "../../.."))
DATE = "2026-01-05T09:30:00Z"


def slug(path):
    return re.sub(r"[^a-zA-Z0-9]+", "-", path.lstrip("/")).lower()


class Side:
    def __init__(self, base, name, port, node_dir):
        self.name = name
        self.root = os.path.join(base, name)
        self.home = os.path.join(self.root, "home")
        self.work = os.path.join(self.root, "work")
        self.data = os.path.join(self.home, "data")
        self.port = port
        self.node_dir = node_dir
        self.tokens = {}
        self.mtimes = {}
        self.keep_mtime = False
        self.conn = None
        self.proc = None

    def env(self):
        return {
            "HOME": self.home,
            "TZ": "UTC",
            "LANG": "en_US.UTF-8",
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_AUTHOR_DATE": DATE,
            "GIT_COMMITTER_DATE": DATE,
            "TMPDIR": os.path.join(self.root, "tmp"),
            "PATH": f"{self.home}/.local/bin:{self.node_dir}:/usr/bin:/bin:/usr/sbin:/sbin",
            "MARVIN_USE_HOST_CREDENTIALS": "0",
            "NEXT_TELEMETRY_DISABLED": "1",
        }

    def build(self):
        os.makedirs(self.home + "/.local/bin")
        os.makedirs(self.work)
        os.makedirs(self.data)
        os.makedirs(self.root + "/tmp")
        os.makedirs(self.root + "/outside")
        with open(self.home + "/.gitconfig", "w") as f:
            f.write("[user]\n\tname = Ada\n\temail = ada@example.test\n"
                    "[init]\n\tdefaultBranch = main\n[protocol \"file\"]\n\tallow = always\n"
                    "[commit]\n\tgpgsign = false\n")
        # Reveal in Finder is never triggered for real.
        with open(self.home + "/.local/bin/open", "w") as f:
            f.write('#!/bin/sh\nprintf "%s\\n" "$@" >> "$HOME/opened"\n')
        os.chmod(self.home + "/.local/bin/open", 0o755)

    def git(self, cwd, *args, check=True):
        return subprocess.run(["git", *args], cwd=cwd, env=self.env(), check=check,
                              capture_output=True).stdout

    def start(self, argv, cwd, extra):
        env = self.env()
        env.update(extra)
        self.log = open(os.path.join(self.root, "server.log"), "wb")
        self.proc = subprocess.Popen(argv, cwd=cwd, env=env, stdout=self.log,
                                     stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL)
        deadline = time.time() + 90
        while time.time() < deadline:
            try:
                if self.send("GET", "/api/health", {}, None)[0] == 200:
                    return
            except OSError:
                self.close()
            if self.proc.poll() is not None:
                break
            time.sleep(0.2)
        raise SystemExit(f"{self.name} did not start; see {self.root}/server.log")

    def stop(self):
        self.close()
        if self.proc and self.proc.poll() is None:
            self.proc.send_signal(signal.SIGTERM)
            try:
                self.proc.wait(15)
            except subprocess.TimeoutExpired:
                self.proc.kill()

    def close(self):
        if self.conn:
            self.conn.close()
            self.conn = None

    def send(self, method, path, headers, body):
        for attempt in (0, 1):
            if not self.conn:
                self.conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=60)
            try:
                self.conn.putrequest(method, path, skip_accept_encoding=True, skip_host=True)
                self.conn.putheader("Host", f"127.0.0.1:{self.port}")
                pairs = headers.items() if isinstance(headers, dict) else headers
                for key, value in pairs:
                    self.conn.putheader(key, value)
                if body is not None or method in ("POST", "PUT", "PATCH"):
                    self.conn.putheader("Content-Length", str(len(body or b"")))
                self.conn.endheaders(body)
                response = self.conn.getresponse()
                data = response.read()
                return response.status, {k.lower(): v for k, v in response.getheaders()}, data
            except (ConnectionError, http.client.HTTPException):
                self.close()
                if attempt:
                    raise

    def fill(self, text):
        """{R} is this side's root."""
        return text.replace("{R}", self.root).replace("{S}", slug(self.root))

    def scrub(self, data):
        data = data.replace(self.root.encode(), b"{R}")
        data = data.replace(urllib.parse.quote(self.root, safe="").encode(), b"{R}")
        data = data.replace(slug(self.root).encode(), b"{S}")
        data = re.sub(rb"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z", b"{T}", data)
        if not self.keep_mtime:
            data = re.sub(rb'"mtime(Ms)?":[0-9.]+', rb'"mtime\1":0', data)
        data = re.sub(rb'"currentMtime":[0-9.]+', b'"currentMtime":0', data)
        data = re.sub(rb'"token":"[A-Za-z0-9_-]{32}"', b'"token":"{K}"', data)
        return data


class Req:
    def __init__(self, method, path, query=None, headers=None, body=None, note=""):
        self.method = method
        self.path = path
        self.query = query  # list of (k, v)
        self.headers = headers if headers is not None else {}
        self.body = body  # str (filled per side), bytes, dict/list (JSON), or callable(side)
        self.note = note

    def render(self, side):
        path = self.path
        if self.query is not None:
            path += "?" + urllib.parse.urlencode(
                [(k, side.fill(v)) for k, v in self.query], errors="surrogatepass")
        headers = [(k, side.fill(v)) for k, v in
                   (self.headers.items() if isinstance(self.headers, dict) else self.headers)]
        body = self.body
        if callable(body):
            body = body(side)
        if isinstance(body, (dict, list)):
            body = json.dumps(body, ensure_ascii=False)
        if isinstance(body, str):
            body = side.fill(body).encode("utf-8", "surrogatepass")
        return path, headers, body

    def show(self):
        return f"{self.method} {self.path} q={self.query} h={self.headers} b={self.body!r:.300} {self.note}"


class Diff:
    def __init__(self, a, b):
        self.a, self.b = a, b
        self.count = 0
        self.differences = []
        self.explained = {}
        self.statuses = {}
        self.history = collections.deque(maxlen=8)

    def view(self, side, answer):
        status, headers, body = answer
        keep = {k: side.scrub(headers.get(k, "").encode()) for k in
                ("content-type", "cache-control", "vary", "etag", "location", "allow")}
        if "application/json" in headers.get("content-type", ""):
            body = side.scrub(body)
        else:
            body = side.scrub(body)
        return status, keep, body

    def send(self, req, explain=None, key=None, normal=None):
        self.history.append(req.show()[:300])
        answers = []
        for side in (self.a, self.b):
            path, headers, body = req.render(side)
            answers.append(side.send(req.method, path, headers, body))
        self.count += 1
        views = [self.view(s, x) for s, x in zip((self.a, self.b), answers)]
        if normal:
            views = [normal(v) for v in views]
        route = f"{req.method} {req.path}"
        self.statuses.setdefault(route, {}).setdefault(views[0][0], 0)
        self.statuses[route][views[0][0]] += 1
        if views[0] != views[1]:
            why = explain(req, views[0], views[1]) if explain else None
            if why:
                self.explained[why] = self.explained.get(why, 0) + 1
            else:
                self.differences.append((req.show(), views[0], views[1]))
        return answers

    def same(self, label, one, two):
        if one != two:
            if os.environ.get("HISTORY"):
                print("BEFORE", label, *self.history, sep="\n  ", flush=True)
            self.differences.append((label, one, two))


def snapshot(side, top):
    """Everything below `top`: names, kinds, modes, links, contents."""
    out = {}
    for folder, dirs, files in os.walk(top):
        for name in dirs + files:
            full = os.path.join(folder, name)
            rel = os.path.relpath(full, top)
            parts = rel.split(os.sep)
            if ".git" in parts:
                continue
            try:
                st = os.lstat(full)
            except PermissionError:
                out[rel] = ("unreadable",)
                continue
            if os.path.islink(full):
                out[rel] = ("link", side.scrub(os.readlink(full).encode("utf-8", "surrogateescape")))
            elif os.path.isdir(full):
                out[rel] = ("dir", st.st_mode & 0o7777)
            elif os.path.isfile(full):
                try:
                    with open(full, "rb") as f:
                        data = f.read()
                except PermissionError:
                    data = b"<unreadable>"
                # A large file holds nothing to scrub: compare its digest.
                seen = side.scrub(data) if len(data) <= 65536 else hashlib.sha256(data).hexdigest()
                out[rel] = ("file", st.st_mode & 0o7777, seen)
            else:
                out[rel] = ("other",)
    return out


def git_state(side, repo):
    def run(*args):
        return side.scrub(side.git(repo, *args, check=False))
    return (
        run("symbolic-ref", "-q", "HEAD"),
        run("rev-parse", "-q", "--verify", "HEAD"),
        run("status", "--porcelain=v2", "--branch", "--untracked-files=all"),
        run("for-each-ref", "--format=%(refname) %(objectname) %(upstream)"),
        run("stash", "list", "--format=%H %gs"),
        run("ls-files", "-s"),
    )


def clean(path):
    for folder, dirs, files in os.walk(path):
        for name in dirs:
            full = os.path.join(folder, name)
            if not os.path.islink(full):
                try:
                    os.chmod(full, 0o755)
                except OSError:
                    pass
    shutil.rmtree(path, ignore_errors=True)

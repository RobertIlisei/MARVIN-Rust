"""The git routes over repositories in every state. Remotes are local bare
repositories; `ssh` is a stub that only prints what a server would have."""

import concurrent.futures
import json
import os
import re
import shutil
import threading

import harness
import world as W
from common import JSON, csrf_headers
from gen_write import TokenReq, learn

REPOS = ["proj", "empty", "detached", "conflict", "rebase", "super", "clean", "hooked", "plain"]

SSH = """#!/bin/sh
case "$*" in
  *pubkey*) echo "git@host: Permission denied (publickey)." >&2 ;;
  *auth*) echo "fatal: Authentication failed" >&2 ;;
  *network*) echo "ssh: Could not resolve hostname network: nodename nor servname provided" >&2 ;;
  *refused*) echo "connect to host refused port 22: Connection refused" >&2 ;;
  *upstream*) echo "there is no upstream here" >&2 ;;
  *merge*) echo "Automatic merge failed: CONFLICT" >&2 ;;
  *) echo "something else went wrong" >&2 ;;
esac
exit 255
"""


def lines(*text):
    return "".join(t + "\n" for t in text)


def repo(side, name):
    return os.path.join(side.work, name)


def init(side, name, files=(("a.txt", "one\n"),)):
    r = repo(side, name)
    for f, data in files:
        W.write(os.path.join(r, f), data)
    side.git(r, "init", "-q")
    side.git(r, "add", "-A")
    side.git(r, "commit", "-qm", "one")
    return r


def commit(side, r, f, data, message):
    W.write(os.path.join(r, f), data)
    side.git(r, "add", "-A")
    side.git(r, "commit", "-qm", message)


def build(side):
    w = side.work
    ssh = side.home + "/.local/bin/ssh"
    W.write(ssh, SSH, 0o755)

    # proj: branches, tags, a remote that has moved on, stashes, every change.
    p = init(side, "proj", [("a.txt", "one\n"), ("b.txt", "b\n"), ("dir/c.txt", "c\n"),
                            ("é 名.txt", "n\n"), ("bin.dat", b"\0\1\2"), ("gone.txt", "g\n"),
                            ("old name", "rename me please, a long enough line\n"),
                            ("a*", "g\n"), ("ab", "g\n"), ("[id]", "g\n"), ("i", "g\n"), ("q?", "g\n"),
                            ("qq", "g\n"), ("{x,y}", "g\n"), ("x", "g\n"), ("x -> y", "g\n"),
                            (".gitignore", "ignored/\n")])
    side.git(w, "init", "-q", "--bare", "remote.git")
    side.git(p, "remote", "add", "origin", "../remote.git")
    for name in ["pubkey", "auth", "network", "refused", "upstream", "merge", "other"]:
        side.git(p, "remote", "add", name, f"git@{name}:x/y.git")
    side.git(p, "remote", "add", "nowhere", "../nowhere.git")
    side.git(p, "push", "-qu", "origin", "main")
    side.git(p, "branch", "merged-one")
    side.git(p, "tag", "v1")
    side.git(p, "tag", "-am", "annotated", "v2")
    side.git(p, "switch", "-qc", "feature/x")
    commit(side, p, "a.txt", "feature\n", "feature \"quoted\"\ttab")
    side.git(p, "push", "-q", "origin", "feature/x")
    side.git(p, "switch", "-q", "main")
    side.git(p, "branch", "tracking", "origin/feature/x")
    side.git(p, "switch", "-qc", "gone-upstream")
    side.git(p, "push", "-qu", "origin", "gone-upstream")
    side.git(p, "push", "-q", "origin", "--delete", "gone-upstream")
    side.git(p, "switch", "-q", "main")
    commit(side, p, "b.txt", "b2\n", "two 名")
    # Someone else pushed.
    side.git(w, "clone", "-q", "remote.git", "other-clone")
    commit(side, w + "/other-clone", "theirs.txt", "t\n", "theirs")
    side.git(w + "/other-clone", "push", "-q", "origin", "main")
    side.git(p, "fetch", "-q", "origin")
    for i in range(2):
        W.write(p + "/a.txt", f"stashed {i}\n")
        side.git(p, "stash", "push", "-qm", f"stash {i} stash@{{7}}")
    side.git(p, "worktree", "add", "-q", "-b", "wt-branch", w + "/proj-wt")
    W.write(w + "/proj-wt/dirty", "d")
    side.git(p, "worktree", "add", "-q", "--detach", w + "/proj-wt-detached")
    side.git(p, "worktree", "lock", w + "/proj-wt-detached")
    dirty(side)

    r = repo(side, "empty")
    os.makedirs(r)
    side.git(r, "init", "-q")
    W.write(r + "/first", "f\n")

    r = init(side, "detached")
    commit(side, r, "a.txt", "two\n", "two")
    side.git(r, "checkout", "-q", "--detach", "HEAD~1")
    W.write(r + "/a.txt", "changed\n")

    r = init(side, "conflict")
    side.git(r, "switch", "-qc", "side")
    commit(side, r, "a.txt", "side\n", "side")
    side.git(r, "switch", "-q", "main")
    commit(side, r, "a.txt", "main\n", "main")
    side.git(r, "merge", "side", check=False)

    r = init(side, "rebase")
    side.git(r, "switch", "-qc", "side")
    commit(side, r, "a.txt", "side\n", "side")
    side.git(r, "switch", "-q", "main")
    commit(side, r, "a.txt", "main\n", "main")
    side.git(r, "switch", "-q", "side")
    side.git(r, "rebase", "main", check=False)

    lib = init(side, "lib")
    r = init(side, "super")
    side.git(r, "submodule", "add", "-q", "../lib", "vendor/lib")
    side.git(r, "commit", "-qm", "submodule")
    W.write(r + "/vendor/lib/a.txt", "inside the submodule\n")

    r = init(side, "clean")
    side.git(w, "clone", "-q", "--bare", "clean", "clean-remote.git")
    side.git(r, "remote", "add", "origin", "../clean-remote.git")
    side.git(r, "push", "-qu", "origin", "main")
    side.git(w, "clone", "-q", "clean-remote.git", "clean-other")
    commit(side, w + "/clean-other", "a.txt", "remote change\n", "remote change")
    side.git(w + "/clean-other", "push", "-q", "origin", "main")
    side.git(r, "fetch", "-q", "origin")

    r = init(side, "hooked")
    W.write(r + "/.git/hooks/pre-commit",
            "#!/bin/sh\necho 'the hook refuses: nothing to commit?' >&2\nexit 1\n", 0o755)
    W.write(r + "/.git/hooks/pre-push", "#!/bin/sh\necho 'rejected by hook' >&2\nexit 1\n", 0o755)
    side.git(w, "init", "-q", "--bare", "hooked-remote.git")
    side.git(r, "remote", "add", "origin", "../hooked-remote.git")
    W.write(r + "/a.txt", "x\n")

    W.write(repo(side, "plain") + "/a.txt", "p\n")
    projects = [{"id": n, "name": n, "workDir": repo(side, n), "createdAt": "2026-01-01T00:00:00.000Z",
                 "lastUsedAt": None} for n in REPOS + ["proj-wt", "gone"]]
    W.write(side.data + "/projects.json", json.dumps({"projects": projects}))


def dirty(side):
    p = repo(side, "proj")
    W.write(p + "/a.txt", "changed\n")
    for name in GLOBS:
        W.write(p + "/" + name, "changed\n")
    W.write(p + "/new*", "u")
    W.write(p + "/newer", "u")
    W.write(p + "/say \"hi\" é", "u")
    W.write(p + "/bin.dat", b"\0\x09\x09")
    W.write(p + "/dir/c.txt", "c2\n")
    side.git(p, "add", "dir/c.txt")
    W.write(p + "/dir/c.txt", "c3\n")
    os.remove(p + "/gone.txt")
    side.git(p, "mv", "old name", "new name")
    W.write(p + "/untracked 名/x", "u")
    W.write(p + "/e\u0301.new", "u")
    W.write(p + "/ignored/x", "i")
    W.write(p + "/huge.txt", "h\n" * 100)
    side.git(p, "add", "huge.txt")
    W.write(p + "/huge.txt", "0123456789abcdef\n" * 150_000)
    W.write(p + "/vast.txt", "v\n")
    side.git(p, "add", "vast.txt")
    W.write(p + "/vast.txt", "0123456789abcdef0123456789abcdef\n" * 360_000)


def world(side):
    build(side)


GLOBS = ["a*", "ab", "[id]", "i", "q?", "qq", "{x,y}", "x", "x -> y"]
PATHS = GLOBS + ["new*", "newer", "[i]d", "a?", "say \"hi\" é"] + ["a.txt", "b.txt", "dir/c.txt", "dir", "é 名.txt", "e\u0301 名.txt", "bin.dat", "gone.txt",
         "old name", "new name", "untracked 名/x", "untracked 名", "e\u0301.new", "é.new", "ignored/x",
         "ignored", "huge.txt", "vast.txt", "A.TXT", "vendor/lib", "vendor/lib/a.txt", "missing", ".",
         "..", "../empty/first", "/etc/hosts", "-x", ":(top)a.txt", ":/", "", "*", "*.txt", "[ab].txt",
         "a\0b", "a.txt\n", "x" * 1025, "x" * 400, ".git", ".git/config", "{R}/work/proj/a.txt", "first"]
REFS = ["main", "side", "feature/x", "merged-one", "tracking", "gone-upstream", "wt-branch",
        "origin/main", "origin/feature/x", "v1", "v2", "HEAD", "HEAD~1", "new-branch", "new/nested",
        "Main", "-x", ".x", "x.", "x/", "a..b", "a@{0}", "a//b", "x.lock", "é", "", "a b", "x" * 251,
        "x" * 250, "0123456", "missing", "feature", "heads/main", "refs/heads/main", "@"]
REMOTES = ["origin", "pubkey", "auth", "network", "refused", "upstream", "merge", "other", "nowhere",
           "missing", "-x", "../remote.git", "", "a b", "x" * 101]
MESSAGES = ["msg", "multi\nline\n\nbody", "é 名 😀", "", "   ", "\ufeff", "a\0b", "x" * 16384,
            "x" * 16385, "# comment only", "-F", "nothing to commit", "with \"quotes\" `x`", "\u00a0"]


def cwd(rng):
    roll = rng.random()
    if roll < 0.55:
        return "{R}/work/proj"
    if roll < 0.9:
        return "{R}/work/" + rng.choice(REPOS)
    return rng.choice(["{R}/work/proj-wt", "{R}/work/proj-wt-detached", "{R}/work/proj/dir",
                       "{R}/work/proj/", "{R}/work", "{R}/work/gone", "{R}/work/proj/a.txt",
                       "{R}/work/remote.git", "{R}/work/super/vendor/lib", "{R}/work/lib", "",
                       "proj", "{R}/work/proj/.git", "{R}/work/unlisted"])


def read(rng, etags):
    if rng.random() < 0.06:
        return harness.Req("GET", "/api/files/status", query=[("cwd", cwd(rng))])
    route = rng.choice(["status", "status", "diff", "diff", "diff", "log", "graph", "branch",
                        "repos", "stash"])
    query = [("cwd", cwd(rng))] if rng.random() < 0.97 else []
    headers = {}
    if route == "status" and etags and rng.random() < 0.5:
        headers["if-none-match"] = rng.choice(etags + ["*", 'W/"0"'])
    if route == "diff":
        if rng.random() < 0.96:
            query.append(("path", rng.choice(PATHS)))
        if rng.random() < 0.8:
            query.append(("mode", rng.choice(["working", "staged", "head", "HEAD", ""])))
    if route in ("log", "graph") and rng.random() < 0.7:
        query.append(("limit", rng.choice(["1", "2", "0", "-1", "3.9", "1e3", " 2 ", "+4", "x", "",
                                           "501", "1001", "9" * 30, "0x10", "2abc"])))
    if route == "log" and rng.random() < 0.4:
        query.append(("path", rng.choice(PATHS)))
    if route == "graph" and rng.random() < 0.5:
        query.append(("all", rng.choice(["0", "1", "false", ""])))
    return harness.Req("GET", "/api/git/" + route, query=query, headers=headers)


def some_paths(rng):
    if rng.random() < 0.06:
        return rng.choice([[], [1], "a.txt", None, ["a.txt", 1], [""], {}])
    return [rng.choice(PATHS) for _ in range(rng.choice([1, 1, 1, 2, 3]))]


def maybe_break(rng, body):
    roll = rng.random()
    if roll < 0.02:
        return rng.choice(["", "{", "null", "[]", "7", '"s"', "{}"])
    if roll < 0.06:
        body[rng.choice(list(body))] = rng.choice([1, None, True, False, [], {}, "", ["a"], 1.5, "true"])
    elif roll < 0.07:
        del body[rng.choice(list(body))]
    return body


def mutation(rng):
    """A route, its body, and the op the confirm route would be given for it."""
    kind = rng.choice(["stage", "stage", "unstage", "discard", "discard", "commit", "commit",
                       "branch/create", "branch/switch", "branch/switch", "branch/delete",
                       "branch/delete", "push", "push", "pull", "fetch", "stash", "stash"])
    where = cwd(rng)
    body = {"cwd": where}
    if kind in ("stage", "unstage"):
        body["paths"] = some_paths(rng)
        op = {"kind": kind, "paths": body["paths"]}
    elif kind == "discard":
        body.update(paths=some_paths(rng), mode=rng.choice(["working", "staged", "untracked", "x"]))
        op = {"kind": "discard", "paths": body["paths"], "mode": body["mode"]}
    elif kind == "commit":
        body["message"] = rng.choice(MESSAGES)
        if rng.random() < 0.4:
            body["amend"] = rng.choice([True, True, False, "true", 1])
        if rng.random() < 0.1:
            del body["message"]
        op = {"kind": "commit", "message": body.get("message", ""), "amend": body.get("amend") is True,
              "hasPushedHead": rng.random() < 0.3}
    elif kind == "branch/create":
        body["name"] = rng.choice(REFS)
        if rng.random() < 0.5:
            body["from"] = rng.choice(REFS)
        source = body.get("from") or "HEAD"
        op = {"kind": "branch-create", "name": body["name"],
              "from": "main" if source == "HEAD" else source}
    elif kind == "branch/switch":
        body["name"] = rng.choice(REFS)
        if rng.random() < 0.3:
            body["detach"] = rng.choice([True, False, "true"])
        op = {"kind": "branch-switch", "name": body["name"], "workingTreeClean": rng.random() < 0.6,
              "detach": body.get("detach") is True}
        if rng.random() < 0.05:
            del op["detach"]
    elif kind == "branch/delete":
        body["name"] = rng.choice(REFS)
        if rng.random() < 0.4:
            body["force"] = rng.choice([True, False, "true"])
        op = {"kind": "branch-delete", "name": body["name"], "merged": rng.random() < 0.6,
              "isCurrent": rng.random() < 0.1}
    elif kind == "push":
        if rng.random() < 0.6:
            body["remote"] = rng.choice(REMOTES)
        if rng.random() < 0.5:
            body["branch"] = rng.choice(REFS)
        for flag in ("forceWithLease", "setUpstream"):
            if rng.random() < 0.3:
                body[flag] = rng.choice([True, True, False, "true"])
        op = {"kind": "push", "force": "with-lease" if body.get("forceWithLease") is True else "none",
              "branch": body.get("branch") or "main", "setUpstream": body.get("setUpstream") is True,
              "upstreamAhead": rng.choice([0, 0, 0, 1, 1, 2, -1, 0.5, 1.5, 1e21, -0.0])}
        if rng.random() < 0.1:
            op["force"] = rng.choice(["plain", "none", "x"])
    elif kind == "pull":
        body["strategy"] = rng.choice(["ff-only", "ff-only", "rebase", "merge", "x"])
        op = {"kind": "pull", "strategy": body["strategy"]}
    elif kind == "fetch":
        if rng.random() < 0.7:
            body["remote"] = rng.choice(REMOTES)
        op = {"kind": "fetch", "remote": body.get("remote") or "origin"}
    else:
        body["action"] = rng.choice(["push", "pop", "apply", "drop", "drop", "x"])
        if rng.random() < 0.4:
            body["message"] = rng.choice(MESSAGES)
        if rng.random() < 0.5:
            body["index"] = rng.choice([0, 1, 2, 5, -1, 1.5, 999, 1000, "0"])
        if rng.random() < 0.3:
            body["includeUntracked"] = rng.choice([True, False])
        op = {"kind": "stash", "action": body["action"],
              "entryCount": rng.choice([2, 2, 2, 0, 1, 3, 2.5])}
    return kind, where, maybe_break(rng, body), op


def restore(diff):
    for side in (diff.a, diff.b):
        harness.clean(side.work)
        harness.clean(side.data)
        os.makedirs(side.work)
        os.makedirs(side.data)
        build(side)
        side.tokens.clear()


STATES = ["proj", "empty", "detached", "conflict", "rebase", "super", "clean", "hooked", "proj-wt"]
POOL = concurrent.futures.ThreadPoolExecutor(4)


def state(diff, label):
    looked = [(n, s) for n in STATES for s in (diff.a, diff.b)]
    gits = list(POOL.map(lambda x: harness.git_state(x[1], repo(x[1], x[0])), looked))
    for i, name in enumerate(STATES):
        a, b = gits[2 * i], gits[2 * i + 1]
        x, y = (harness.snapshot(s, repo(s, name)) for s in (diff.a, diff.b))
        if a != b:
            diff.same(f"git {name} {label}", a, b)
            return False
        if x != y:
            keys = sorted(k for k in set(x) | set(y) if x.get(k) != y.get(k))[:4]
            diff.same(f"tree {name} {label}", {k: x.get(k) for k in keys}, {k: y.get(k) for k in keys})
            return False
    for remote in ["remote.git", "clean-remote.git", "hooked-remote.git"]:
        a, b = (s.scrub(s.git(repo(s, remote), "for-each-ref", check=False)) for s in (diff.a, diff.b))
        if a != b:
            diff.same(f"remote {remote} {label}", a, b)
            return False
    return True


def together(diff, req, slot):
    """The same token used twice at once: one of the two must be refused, on each side."""
    diff.history.append("twice at once: " + req.show()[:300])
    outcomes = []
    for side in (diff.a, diff.b):
        path, headers, body = req.render(side)
        results = [None, None]

        def go(i, path=path, headers=headers, body=body, side=side):
            other = harness.Side(side.root.rsplit("/", 1)[0], side.name, side.port, side.node_dir)
            results[i] = other.send(req.method, path, headers, body)
            other.close()

        threads = [threading.Thread(target=go, args=(i,)) for i in range(2)]
        for t in threads:
            t.start()
        for t in threads:
            t.join()
        rejected = sum(b"token-rejected" in r[2] for r in results)
        outcomes.append((rejected,))
    diff.count += 2
    diff.same("two uses of one token at once", outcomes[0], outcomes[1])


def run(diff, rng, count):
    etags = []
    since = 0
    compare_every = 6
    while diff.count < count:
        since += 1
        if since > 120:
            state(diff, f"before reset at {diff.count}")
            restore(diff)
            since = 0
        roll = rng.random()
        if roll < 0.42:
            answers = diff.send(read(rng, etags))
            tag = answers[0][1].get("etag")
            if tag and len(etags) < 6:
                etags.append(tag)
            elif tag:
                etags[rng.randrange(6)] = tag
        elif roll < 0.44:
            diff.send(harness.Req(rng.choice(["GET", "PUT", "DELETE", "OPTIONS", "HEAD"]),
                                  "/api/git/" + rng.choice(["confirm", "commit", "stage", "unstage",
                                                            "discard", "branch/create", "push",
                                                            "branch/switch", "branch/delete", "pull",
                                                            "fetch", "stash", "status"]),
                                  headers=csrf_headers(rng)))
        else:
            kind, where, body, op = mutation(rng)
            route = "/api/git/" + kind
            slot = rng.randrange(6)
            flow = rng.random()
            if flow < 0.55:
                if rng.random() < 0.12:
                    op[rng.choice(list(op))] = rng.choice([1, "main", ["a.txt"], None, "x", True])
                asked = harness.Req("POST", "/api/git/confirm", headers=csrf_headers(rng),
                                    body=maybe_break(rng, {"cwd": where, "op": op}))
                learn(diff, diff.send(asked), slot)
                if rng.random() < 0.08:
                    kind2, _, body, _ = mutation(rng)
                    route = "/api/git/" + kind2
                if rng.random() < 0.04:
                    # Only an op the gate holds: two clients running one it lets
                    # through race in git itself, in either engine.
                    probe = diff.send(harness.Req("POST", route, headers=JSON, body=body))
                    if b'"needs-confirm"' in probe[0][2]:
                        together(diff, TokenReq("POST", route, headers=csrf_headers(rng), body=body,
                                                slot=slot), slot)
                        continue
                for _ in range(rng.choice([1, 1, 1, 2])):
                    diff.send(TokenReq("POST", route, headers=csrf_headers(rng), body=body, slot=slot))
            else:
                diff.send(TokenReq("POST", route, headers=csrf_headers(rng), body=body,
                                   slot=slot if rng.random() < 0.15 else None))
        if since % compare_every == 0 and not state(diff, f"after request {diff.count}"):
            restore(diff)
            since = 0
    state(diff, "at the end")

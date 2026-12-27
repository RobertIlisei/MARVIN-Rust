"""The write routes, tokens and all. A successful move to the Trash is never
asked for: the original would use the real one."""

import json
import os
import random
import re

import harness
import world as W
from common import csrf_headers


def world(side):
    W.build(side, mtimes=False)


NEW = ["new.txt", "new/deep/x.txt", "src/new.ts", ".env", "conf/.env.local", "id_rsa", "x.pem",
       ".git/config", ".git", "node_modules/x", "a/node_modules/y", ".marvin/plugins-stage/z", "é new",
       "..notes", "..notes/a", "..x/y", "...more", "..notes/../..", "e\u0301 new", "Src/Main.ts", "SRC", "with space/f", "dir.d", "names/new\nline2", "t\tab",
       "emptydir/in", "locked/x", "locked/dir/x", "locked/ro.txt", "nox/new", "dangling/x", "dangling",
       "link-out-dir/w.txt", "link-out-dir/deep/w", "link-out.png", "link-in-dir/w", "loop1/w",
       "src/main.ts/child", "fifo", "x" * 300, "y/" * 100]


def path(rng):
    roll = rng.random()
    if roll < 0.45:
        return rng.choice(NEW)
    if roll < 0.55:
        return f"w/{rng.randrange(12)}" + rng.choice(["", ".txt", ".env", "/x", "/X"])
    return W.target(rng)


def cwd(rng):
    return "{R}/work/proj" if rng.random() < 0.85 else rng.choice(W.CWDS)


CONTENT = ["", "x", "héllo 名\n", "a\r\nb\r\n", "\0binary", "\ufeffbom", "no newline", "z" * 70_000]


def maybe_break(rng, body):
    roll = rng.random()
    if roll < 0.02:
        return rng.choice(["", "{", "null", "[]", "7", '"s"', "{}", '{"cwd":"{R}/work/proj"}'])
    if roll < 0.05:
        body[rng.choice(list(body))] = rng.choice([1, None, True, [], {}, "", ["a"], 1.5])
    elif roll < 0.06:
        del body[rng.choice(list(body))]
    return body


def op_and_call(rng):
    """One mutating request and the op the confirm route would be given for it."""
    kind = rng.choice(["create", "create", "save", "save", "save", "rename", "rename", "move",
                       "delete", "delete"])
    where = cwd(rng)
    if kind == "create":
        target, what = path(rng), rng.choice(["file", "file", "file", "dir", "dir"])
        content = rng.choice(CONTENT)
        body = {"cwd": where, "path": target, "kind": what, "content": content,
                "overwrite": rng.choice([False, False, True, "true"])}
        op = {"kind": "create-file" if what == "file" else "create-dir", "path": target}
        if what == "file":
            op["bytes"] = len(content.encode())
    elif kind == "save":
        target, content = path(rng), rng.choice(CONTENT)
        body = {"cwd": where, "path": target, "content": content}
        roll = rng.random()
        if roll < 0.3:
            body["expectedMtime"] = rng.choice([1, 0, -1.5, "1", None])
        elif roll < 0.55:
            body["expectedMtime"] = "@mtime:" + target
        if rng.random() < 0.3:
            body["recreate"] = rng.choice([True, True, False, "true"])
        exists = rng.random() < 0.6
        op = ({"kind": "write-file", "path": target, "bytes": len(content.encode()), "overwrite": True}
              if exists else {"kind": "create-file", "path": target, "bytes": len(content.encode())})
    elif kind == "rename":
        a = path(rng)
        b = a.upper() if rng.random() < 0.08 else a.swapcase() if rng.random() < 0.05 else path(rng)
        body = {"cwd": where, "from": a, "to": b}
        op = {"kind": "rename", "from": a, "to": b}
    elif kind == "move":
        sources = [path(rng) for _ in range(rng.choice([1, 1, 1, 2, 3]))]
        if rng.random() < 0.05:
            sources = rng.choice([[], sources + sources, [1], "src", "ab", ["src", 1], "."])
        to = rng.choice(["emptydir", "src", "names", "w", ".", "{R}/work/proj", "src/main.ts",
                         "missing", "locked/dir", ".git", "link-in-dir", "conf"])
        body = {"cwd": where, "from": sources, "to": to}
        op = {"kind": "move", "from": sources, "to": to}
    else:
        paths = [path(rng) for _ in range(rng.choice([1, 1, 2, 3]))]
        if rng.random() < 0.08:
            paths = rng.choice([[], paths + paths, ["src", "src/main.ts"], ["."], ["{R}/work/proj"], [1], "ab", "src"])
        mode = rng.choice(["permanent", "permanent", "permanent", "trash", "nope"])
        body = {"cwd": where, "paths": paths, "mode": mode}
        op = {"kind": "delete-trash" if mode == "trash" else "delete-permanent", "paths": paths}
    return kind, where, maybe_break(rng, body), op


def body_of(body, keys):
    """Fill in this side's modification time of the file."""
    def make(side):
        value = dict(body) if isinstance(body, dict) else body
        if isinstance(value, dict):
            stamp = value.get("expectedMtime")
            if isinstance(stamp, str) and stamp.startswith("@mtime:"):
                try:
                    st = os.stat(os.path.join(W.project(side), side.fill(stamp[7:])))
                    value["expectedMtime"] = st.st_mtime_ns // 1_000_000_000 * 1e3 + (st.st_mtime_ns % 1_000_000_000) / 1e6
                except (OSError, ValueError):
                    value["expectedMtime"] = 2
            return json.dumps(value, ensure_ascii=False)
        return value
    return make


def token_headers(rng, keys):
    def make(side):
        value = side.tokens.get(rng_choice)
        return value
    rng_choice = keys
    return make


class TokenReq(harness.Req):
    """A request that sends a token this side was given earlier."""

    def __init__(self, *args, slot=None, **kw):
        super().__init__(*args, **kw)
        self.slot = slot

    def render(self, side):
        path_, headers, body = super().render(side)
        if self.slot is not None:
            headers.append(("x-marvin-confirmed", side.tokens.get(self.slot, "never-minted")))
        return path_, headers, body


def learn(diff, answers, slot):
    for side, (status, headers, body) in zip((diff.a, diff.b), answers):
        found = re.search(rb'"token":"([A-Za-z0-9_-]+)"', body)
        if found:
            side.tokens[slot] = found.group(1).decode()


def boundary_body(rng, where, dest):
    boundary = rng.choice(["x", "----WebKitFormBoundaryAb12", "b-" + "y" * 40, "a b"])
    crlf = "\r\n"

    def part(name, value, filename=None, extra=""):
        head = f'Content-Disposition: form-data; name="{name}"'
        if filename is not None:
            head += f'; filename="{filename}"'
        return head.encode() + extra.encode() + b"\r\n\r\n" + value

    parts = []
    if rng.random() < 0.97:
        parts.append(part("cwd", where.encode()))
    if rng.random() < 0.96:
        parts.append(part("destDir", dest.encode()))
    count = rng.choice([1, 1, 1, 2, 3, 0]) if rng.random() < 0.985 else rng.choice([50, 51])
    for i in range(count):
        name = rng.choice(["a.txt", "b.bin", ".env", "id_rsa", "new.png", "main.ts", "é.txt", "A.TXT",
                           "..", ".", "", "a/b.txt", "../up.txt", "x\\y", "%22q%22", "%0a%0D", "ü%41",
                           f"u{rng.randrange(20)}", "x" * 300, "trail/", ".git", "node_modules"])
        data = rng.choice([b"", b"x", b"\0\1\2\xff", b"line\r\n", b"\r\n\r\n", b"--x", os.urandom(0),
                           b"z" * 100_000])
        extra = rng.choice(["", "", "\r\nContent-Type: image/png", "\r\nContent-Type: text/plain; charset=utf-8",
                            "\r\ncontent-transfer-encoding: base64", "\r\nX-Other: 1"])
        field = "file" if rng.random() < 0.95 else rng.choice(["files", "cwd", "File"])
        parts.append(part(field, data, name if rng.random() < 0.95 else None, extra))
    if rng.random() < 0.03:
        rng.shuffle(parts)
    delimiter = ("--" + boundary).encode()
    body = b"".join(delimiter + b"\r\n" + p + b"\r\n" for p in parts) + delimiter + b"--\r\n"
    content_type = rng.choice([f"multipart/form-data; boundary={boundary}"] * 8 +
                              [f'multipart/form-data; boundary="{boundary}"',
                               f"Multipart/Form-Data ; charset=utf-8; BOUNDARY={boundary}"])
    if " " in boundary:
        content_type = f'multipart/form-data; boundary="{boundary}"'
    # Damaged in some way.
    roll = rng.random()
    if roll < 0.02:
        body = body[:rng.randrange(len(body) + 1)]
    elif roll < 0.03:
        body = b"\r\n" + body
    elif roll < 0.035:
        body = body + rng.choice([b"\r\n", b"junk", b"\r\n\r\n"])
    elif roll < 0.04:
        body = b"preamble\r\n" + body
    elif roll < 0.05:
        at = rng.randrange(len(body))
        body = body[:at] + rng.choice([b"", b"\n", b"\r", b'"', b":"]) + body[at + 1:]
    elif roll < 0.055:
        content_type = rng.choice(["multipart/form-data", "text/plain", "application/json", "",
                                   "multipart/mixed; boundary=x"])
    elif roll < 0.065:
        content_type = "application/x-www-form-urlencoded"
        body = f"cwd={where}&destDir={dest}&file=a".encode()
    return content_type, body


def upload(rng):
    where = cwd(rng)
    dest = rng.choice([".", "src", "emptydir", "names", "{R}/work/proj", "missing", "src/main.ts",
                       "locked/dir", "nox/dir", "link-out-dir", ".git", "..", "w"])
    seed = rng.randrange(1 << 30)
    headers = [h for h in csrf_headers(rng) if h[0] != "content-type"]
    content_type, _ = boundary_body(random.Random(seed), "", "")

    def body(side):
        return boundary_body(random.Random(seed), side.fill(where), side.fill(dest))[1]

    headers.append(("content-type", content_type))
    return harness.Req("POST", "/api/files/write/upload", headers=headers, body=body, note=f"seed={seed}")


def restore(diff, rng):
    """Put back what deletes and moves took, the same on both sides."""
    for side in (diff.a, diff.b):
        harness.clean(side.root + "/work")
        harness.clean(side.root + "/outside")
        harness.clean(side.root + "/tmp")
        os.makedirs(side.work)
        os.makedirs(side.root + "/tmp")
        W.build(side, mtimes=False)


def compare(diff, label):
    for top in ("work/proj", "outside", "work/plain", "work/proj-other", "work/unlisted"):
        a = harness.snapshot(diff.a, os.path.join(diff.a.root, top))
        b = harness.snapshot(diff.b, os.path.join(diff.b.root, top))
        # git's own files and the worktree link hold what differs per build.
        for side in (a, b):
            side.pop(".marvin/worktrees.json", None)
        if a != b:
            keys = sorted(k for k in set(a) | set(b) if a.get(k) != b.get(k))[:4]
            diff.same(f"{top} {label}", {k: a.get(k) for k in keys}, {k: b.get(k) for k in keys})
            return False
    return True


diff_dirty = []


def guard_refusal(req, original, rust):
    """The front door reads multipart for its own guard (RUST-002) and refuses
    what it cannot, before any route, ported or not."""
    if (req.path.endswith("/upload") and rust[0] == 400 and rust[1]["vary"] == b""
            and rust[2] == b'{"error":"invalid multipart body"}'):
        diff_dirty.append(1)
        ctype = dict(req.headers).get("content-type", "")
        return "multipart the front door's guard cannot read: " + ctype[:60]


def run(diff, rng, count):
    slots = {}
    since = 0
    while diff.count < count:
        since += 1
        if since > 250 or (not os.path.isdir(W.project(diff.a) + "/src") and since > 5):
            restore(diff, rng)
            since = 0
        roll = rng.random()
        if roll < 0.14:
            diff.send(upload(rng), explain=guard_refusal)
        elif roll < 0.16:
            diff.send(harness.Req(rng.choice(["GET", "PUT", "DELETE", "OPTIONS", "HEAD"]),
                                  "/api/files/write/" + rng.choice(
                                      ["confirm", "create", "save", "rename", "move", "delete", "upload"]),
                                  headers=csrf_headers(rng)))
        else:
            kind, where, body, op = op_and_call(rng)
            route = "/api/files/write/" + kind
            trash = kind == "delete" and isinstance(body, dict) and body.get("mode") == "trash"
            slot = rng.randrange(6)
            flow = rng.random()
            if flow < 0.45 and not trash:
                # Ask for a token, then use it: straight, twice, or for something else.
                if rng.random() < 0.15:
                    op[rng.choice(list(op))] = rng.choice([1, "src/main.ts", ["src"], None, "x", True])
                asked = harness.Req("POST", "/api/files/write/confirm", headers=csrf_headers(rng),
                                    body=maybe_break(rng, {"cwd": where, "op": op}))
                learn(diff, diff.send(asked), slot)
                use_route, use_body = route, body
                if rng.random() < 0.08:
                    use_route_kind, _, use_body, _ = op_and_call(rng)
                    use_route = "/api/files/write/" + use_route_kind
                    if isinstance(use_body, dict) and use_body.get("mode") == "trash":
                        use_body["mode"] = "permanent"
                for _ in range(rng.choice([1, 1, 1, 2])):
                    diff.send(TokenReq("POST", use_route, headers=csrf_headers(rng),
                                       body=body_of(use_body, None), slot=slot))
            else:
                if trash:
                    # Only refusals: a name that is not there.
                    body = dict(body, paths=["not-there-" + str(rng.randrange(9))])
                diff.send(TokenReq("POST", route, headers=csrf_headers(rng), body=body_of(body, None),
                                   slot=slot if rng.random() < 0.1 else None))
        if diff_dirty:
            # The original took what was refused here: level the two again.
            diff_dirty.clear()
            restore(diff, rng)
            since = 0
        if since % 10 == 0 and not compare(diff, f"after request {diff.count}"):
            restore(diff, rng)
    compare(diff, "at the end")

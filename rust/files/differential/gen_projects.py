import os

import harness
from common import csrf_headers

DIRS = ["alpha", "beta", "Gamma Delta", "é-nfc", "e\u0301-nfd2", "Ünï/inner", "zz", "a_b", "a-b",
        "100", "9", "_x", ".hidden"]
NAMES = [None, "", "   ", "Plain", "  padded  ", "zoë", "名前", 7, True, {}, "x" * 300, "\u00a0x\u00a0"]


def world(side):
    for d in DIRS:
        os.makedirs(os.path.join(side.work, d))
    open(os.path.join(side.work, "file.txt"), "w").write("x")
    os.symlink("alpha", os.path.join(side.work, "link"))
    os.symlink("nowhere", os.path.join(side.work, "dangling"))


def folder(rng):
    base = "{R}/work/"
    pick = rng.choice(DIRS + DIRS + ["file.txt", "missing", "link", "dangling"])
    form = rng.randrange(10)
    if form == 0:
        return base + pick + "/"
    if form == 1:
        return base + "./" + pick
    if form == 2:
        return "  " + base + pick + "  "
    if form == 3:
        return base + pick + "/../" + pick
    if form == 4:
        return base + pick.upper()
    return base + pick


def pid(rng):
    return harness_slug + "-work-" + harness.slug(rng.choice(DIRS)) if rng.random() < 0.85 else \
        rng.choice(["nope", "", "default", "{S}"])


harness_slug = "{S}"

BAD = ["", "{", "null", "[]", "7", '"x"', '{"workDir":1}', '{"workDir":null}', '{"id":',
       '\ufeff{"workDir":"{R}/work/zz"}', '{"id":1}', '{"id":{}}', '{"id":""}', '{"id":false}',
       '{"workDir":"{R}/work/alpha","workDir":"{R}/work/beta"}', '{"workDir":"  "}',
       '{"workDir":["a"]}', "NaN"]


def one(rng):
    kind = rng.randrange(100)
    if kind < 10:
        return harness.Req("GET", "/api/projects")
    if kind < 18:
        return harness.Req("GET", "/api/projects/active")
    if kind < 30:
        q = [] if rng.random() < 0.05 else [("path", rng.choice(
            [folder(rng), "relative/x", "", "/", "..", "{R}/work/dangling", "a\0b"]))]
        return harness.Req("GET", "/api/projects/verify", q)
    if kind < 55:
        body = {"workDir": folder(rng)}
        name = rng.choice(NAMES)
        if name is not None:
            body["name"] = name
        if rng.random() < 0.4:
            body["setActive"] = rng.choice([True, False, 1, "", "yes", None])
        if rng.random() < 0.08:
            body = rng.choice(BAD)
        return harness.Req("POST", "/api/projects", headers=csrf_headers(rng), body=body)
    if kind < 70:
        q = [] if rng.random() < 0.05 else [("id", pid(rng))]
        return harness.Req("DELETE", "/api/projects", q, headers=csrf_headers(rng))
    if kind < 90:
        body = {"id": rng.choice([pid(rng), pid(rng), None])}
        if rng.random() < 0.15:
            body = rng.choice(BAD)
        return harness.Req("PUT", "/api/projects/active", headers=csrf_headers(rng), body=body)
    if kind < 95:
        return harness.Req(rng.choice(["GET", "POST", "PUT", "DELETE", "PATCH", "HEAD", "OPTIONS"]),
                           rng.choice(["/api/projects", "/api/projects/active", "/api/projects/verify",
                                       "/api/projects/", "/api/Projects"]), headers=csrf_headers(rng))
    return harness.Req("GET", "/api/projects", [("x", "1")])


def files(side):
    out = {}
    for name in ("projects.json", "active-project.json"):
        path = os.path.join(side.data, name)
        if os.path.exists(path):
            out[name] = (os.stat(path).st_mode & 0o7777, side.scrub(open(path, "rb").read()))
    out["mode"] = os.stat(side.data).st_mode & 0o7777
    return out


def run(diff, rng, count):
    for i in range(count):
        if rng.random() < 0.004:
            # A file another writer left, readable or not.
            content = rng.choice([
                "", "not json", "[]", '{"projects":{}}', '{"projects":[]}', "\ufeff{}",
                '{"projects":[null]}', '{"projects":[{"id":"q"}]}', '{"projects":[null,{}]}',
                '{"projects":[{"id":1,"workDir":"{R}/work/zz","createdAt":"b"},'
                '{"id":"n","workDir":"rel","createdAt":"a","lastUsedAt":"c"}],"other":{"2":1,"b":2,"1":3}}',
            ])
            name = rng.choice(["projects.json", "projects.json", "active-project.json"])
            for side in (diff.a, diff.b):
                open(os.path.join(side.data, name), "w").write(side.fill(content))
        diff.send(one(rng))
        if i % 25 == 0:
            diff.same(f"data files after request {i}", files(diff.a), files(diff.b))

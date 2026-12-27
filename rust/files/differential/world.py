"""An invented project with every kind of awkward entry."""

import json
import os
import subprocess

NAMES = ["a.txt", "B.txt", "b.md", "A.md", "zeta", "Zeta2", "_under", "-dash", ".dot", "10", "9",
         "a b.txt", 'q"uote.ts', "back\\slash", "tab\there", "é.txt", "e\u0301\u0301.txt", "ë.md",
         "ǎ.ts", "ß.txt", "ss.txt", "名前.txt", "ファイル", "Привет.txt", "привет2.txt", "αβγ", "😀.png",
         "æ.txt", "ø.txt", "az", "a-z", "a_z", "a.z", "A1", "a1", "new\nline", "x#y", "%41", "a+b",
         "[id]", "{a,b}", "~tilde", "$d", "Makefile", "..hidden", "...", "x.PNG", "y.Jpeg", "z.svg", "a*", "q?", "..notes"]

PNG = bytes.fromhex("89504e470d0a1a0a0000000d49484452")


def write(path, data=b"x\n", mode=None):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(data if isinstance(data, bytes) else data.encode())
    if mode is not None:
        os.chmod(path, mode)


def project(side):
    return os.path.join(side.work, "proj")


def build(side, mtimes=True):
    w = side.work
    p = project(side)
    for i, name in enumerate(NAMES):
        write(os.path.join(p, "names", name), f"needle {i}\nsecond Needle line\n")
    write(p + "/src/main.ts", "export const needle = 1;\n// NEEDLE needle\nneedles\n")
    write(p + "/src/deep/er/est/f.txt", "needle deep\r\nwindows\r\n")
    write(p + "/src/no-newline", "needle")
    write(p + "/src/bom.txt", b"\xef\xbb\xbfneedle\n")
    write(p + "/src/latin1.txt", b"caf\xe9 needle\n\xff\xfe\n")
    write(p + "/src/cut.txt", b"ok \xe2\x82 \xf0\x9f\x98 \xed\xa0\x80 \xc0\xaf end")
    write(p + "/src/nul.bin", b"abc\0def needle")
    write(p + "/src/ctl.bin", bytes(range(32)) * 4)
    write(p + "/src/ctl-few.txt", b"\x01\x02" + b"a" * 20)
    write(p + "/src/late-nul.txt", b"a" * 5000 + b"\0tail")
    write(p + "/src/empty", b"")
    write(p + "/src/seps.txt", "needle\u2028para\u2029x\x7f\u0085\n")
    write(p + "/img/a.png", PNG)
    write(p + "/img/A2.PNG", PNG)
    write(p + "/img/doc.pdf", b"%PDF-1.4\n")
    write(p + "/img/v.svg", "<svg/>")
    write(p + "/img/.png", PNG)
    write(p + "/img/noext", PNG)
    write(p + "/img/i.ico", b"\0\0\1\0")
    write(p + "/img/big.png", PNG + b"\0" * (10 * 1024 * 1024))
    write(p + "/img/edge.png", b"\0" * (10 * 1024 * 1024))
    write(p + "/big/over.txt", b"abcdefghij\n" * 400_000)
    write(p + "/big/edge.txt", b"a" * (4 * 1024 * 1024))
    write(p + "/locked/secret.txt", "needle locked\n", 0o000)
    write(p + "/locked/secret.png", PNG, 0o000)
    write(p + "/locked/ro.txt", "needle ro\n", 0o444)
    write(p + "/locked/dir/inner", "needle\n")
    os.chmod(p + "/locked/dir", 0o000)
    write(p + "/nox/dir/inner", "needle\n")
    os.chmod(p + "/nox/dir", 0o600)
    for i in range(30):
        write(p + f"/many/f{i:03}.log", "manyx\n" * 60)
    write(p + "/node_modules/m/i.js", "needle")
    write(p + "/graphify-out/graph.json", "{}")
    write(p + "/graphify-out/cache/c", "needle")
    write(p + "/.marvin/memory.md", "needle")
    write(p + "/.marvin/plugins-stage/x", "needle")
    write(p + "/.gitignore", "ignored/\n*.tmp\n")
    write(p + "/ignored/x", "needle")
    write(p + "/x.tmp", "needle")
    os.mkdir(p + "/emptydir")
    os.mkfifo(p + "/fifo")
    os.symlink("src", p + "/link-in-dir")
    os.symlink("src/main.ts", p + "/link-in-file")
    os.symlink(side.root + "/outside", p + "/link-out-dir")
    os.symlink(side.root + "/outside/secret.png", p + "/link-out.png")
    os.symlink("nowhere", p + "/dangling")
    os.symlink("loop2", p + "/loop1")
    os.symlink("loop1", p + "/loop2")
    write(side.root + "/outside/secret.png", PNG)
    write(side.root + "/outside/o.txt", "needle outside\n")
    write(side.root + "/tmp/shot.png", PNG)
    os.symlink(side.root + "/outside/o.txt", side.root + "/tmp/link.txt")
    os.symlink(project(side), side.work + "/proj-link")
    write(w + "/plain/a.txt", "needle plain\n")
    write(w + "/proj-other/a.txt", "needle other\n")
    write(w + "/unlisted/a.txt", "needle unlisted\n")

    side.git(w, "init", "-q", "--bare", "remote.git")
    side.git(p, "init", "-q")
    side.git(p, "add", "src", "names", "img/a.png", ".gitignore")
    side.git(p, "commit", "-qm", "one")
    side.git(p, "remote", "add", "origin", w + "/remote.git")
    side.git(p, "push", "-qu", "origin", "main")
    side.git(p, "commit", "-qm", "two", "--allow-empty")
    # A registered worktree, as MARVIN records one, and records that are not.
    wt = p + "/.marvin/worktrees/tab-one"
    side.git(p, "worktree", "add", "-q", "-b", "marvin/tab/one", wt)
    write(wt + "/only-here.txt", "needle tab\n")
    write(p + "/.marvin/worktrees/stale/a.txt", "needle stale\n")
    write(p + "/.marvin/worktrees/unrecorded/a.txt", "needle\n")
    write(p + "/.marvin/worktrees.json", json.dumps({"worktrees": [
        {"path": wt, "branch": "marvin/tab/one"},
        {"path": p + "/.marvin/worktrees/stale"},
        {"path": p + "/.marvin/worktrees/missing"},
    ]}))
    # Changes of every kind the status shows.
    write(p + "/src/main.ts", "export const needle = 2;\n")
    side.git(p, "mv", "src/no-newline", "src/renamed")
    side.git(p, "rm", "-q", "src/empty")
    write(p + "/src/added.ts", "new\n")
    side.git(p, "add", "src/added.ts")
    write(p + "/untracked dir/x", "u")
    write(p + "/src/é new.txt", "u")

    projects = [{"id": i, "name": i, "workDir": d, "createdAt": "2026-01-01T00:00:00.000Z",
                 "lastUsedAt": None} for i, d in [
        ("proj", p), ("plain", w + "/plain"), ("gone", w + "/gone"), ("linked", w + "/proj-link"),
        ("other", w + "/proj-other/"), ("afile", w + "/plain/a.txt")]]
    write(side.data + "/projects.json", json.dumps({"projects": projects}))

    if mtimes:
        side.keep_mtime = True
        stamp = 0
        for folder, dirs, files in os.walk(side.root):
            for name in sorted(dirs) + sorted(files):
                full = os.path.join(folder, name)
                stamp += 1
                try:
                    os.utime(full, ns=(1_700_000_000_000_000_000 + stamp * 1_234_567_891,) * 2,
                             follow_symlinks=False)
                except PermissionError:
                    pass


CWDS = ["{R}/work/proj"] * 14 + [
    "{R}/work/proj/", "{R}/work/proj/.", "{R}/work/plain", "{R}/work/gone", "{R}/work/proj-link",
    "{R}/work/proj-other", "{R}/work/plain/a.txt", "{R}/work/unlisted", "{R}/work", "{R}/work/Proj",
    "{R}/work/proj/src", "{R}/work/proj/../proj", "work/proj", "", "{R}/work/pro", "/",
    "{R}/work/proj/.marvin/worktrees/tab-one", "{R}/work/proj/.marvin/worktrees/tab-one/",
    "{R}/work/proj/.marvin/worktrees/TAB-ONE", "{R}/work/proj/.marvin/worktrees/stale",
    "{R}/work/proj/.marvin/worktrees/missing", "{R}/work/proj/.marvin/worktrees/unrecorded",
    "{R}/work/proj/.marvin/worktrees/tab-one/src", "{R}/work/proj\0", "{R}/work/proj/link-in-dir"]

FILES = ["names/" + n for n in NAMES] + [
    "src/main.ts", "src/deep/er/est/f.txt", "src/no-newline", "src/bom.txt", "src/latin1.txt",
    "src/cut.txt", "src/nul.bin", "src/ctl.bin", "src/ctl-few.txt", "src/late-nul.txt", "src/empty",
    "src/seps.txt", "src/renamed", "img/a.png", "img/A2.PNG", "img/doc.pdf", "img/v.svg", "img/.png",
    "img/noext", "img/i.ico", "img/big.png", "img/edge.png", "big/over.txt", "big/edge.txt",
    "locked/secret.txt", "locked/secret.png", "locked/ro.txt", "locked/dir/inner", "locked/dir",
    "nox/dir/inner", "nox/dir", "emptydir", "fifo", "link-in-dir", "link-in-dir/main.ts",
    "link-in-file", "link-out-dir", "link-out-dir/secret.png", "link-out-dir/o.txt", "link-out.png",
    "dangling", "dangling/x", "loop1", "loop1/x", "src", "names", "only-here.txt", "missing",
    "missing/deep/x.png", "src/MAIN.TS", "SRC/main.ts", "names/e\u0301.txt", "names/E\u0301.TXT"]

ODD = ["..", ".", "", "../..", "../plain/a.txt", "../proj/src/main.ts", "../proj-other/a.txt",
       "..x", "..x/y", "src/..", "src/../..", "/etc/hosts", "/etc", "/", "//", "/tmp", "/dev/null",
       "{R}/outside/o.txt", "{R}/outside/secret.png", "{R}/tmp/shot.png", "{R}/tmp/link.txt",
       "{R}/tmp/missing.png", "{R}/tmp", "{R}/work/proj/src/main.ts", "{R}/work/proj",
       "{R}/work/Proj/src/main.ts", "a\0b", "x" * 1025, "é" * 513, "x" * 300, "a/" * 200,
       "src/main.ts/x", "src//main.ts", "src/./main.ts", "src/main.ts/", "src/main.ts/.."]


def target(rng):
    roll = rng.random()
    if roll < 0.72:
        return rng.choice(FILES)
    if roll < 0.9:
        return rng.choice(ODD)
    parts = [rng.choice(["..", ".", "src", "names", "link-in-dir", "link-out-dir", "", "a.txt",
                         "locked", "dir", "main.ts", "proj", "work"]) for _ in range(rng.randrange(1, 5))]
    return rng.choice(["", "", "/", "{R}/work/proj/", "{R}/"]) + "/".join(parts)

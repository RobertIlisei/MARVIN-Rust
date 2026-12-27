#!/usr/bin/env python3
r"""Copies the texts the hooks show from the TypeScript original into Rust.

    python3 -I rust/hooks/gen_texts.py            # rewrite both texts.rs
    python3 -I rust/hooks/gen_texts.py --check    # fail when they are stale

A text is one `"a" + `b ${x}` + ...` expression, found by a piece of it that
only it holds. Each `${...}` becomes a \u{1} mark that `fill` replaces.
"""
import json
import os
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
RUNTIME = ROOT / "sidecar/packages/runtime/src"


def lex(src, i, end_brace, out):
    """Tokens of `src` from `i`; with `end_brace`, up to the closing brace."""
    depth = 0
    n = len(src)
    pending = []  # tokens inside `${...}`, kept out of the chain that holds them
    last = ""  # last significant character, to tell a regex from a division
    while i < n:
        c = src[i]
        if c.isspace():
            i += 1
            continue
        if src.startswith("//", i):
            i = src.index("\n", i)
            continue
        if src.startswith("/*", i):
            i = src.index("*/", i) + 2
            continue
        if c in "\"'":
            i, text = quoted(src, i)
            out.append(("str", [text]))
            last = "a"
            continue
        if c == "`":
            nested = []
            i, parts = template(src, i, nested)
            out.append(("str", parts))
            pending.extend(nested)
            last = "a"
            continue
        if c == "/" and (last == "" or last in "(=,:[!&|?{};+-*<>~^%" or src[:i].rstrip().endswith("return")):
            i += 1
            cls = False
            while src[i] != "/" or cls:
                if src[i] == "\\":
                    i += 1
                elif src[i] == "[":
                    cls = True
                elif src[i] == "]":
                    cls = False
                i += 1
            i += 1
            out.append(("other", "regex"))
            last = "a"
            continue
        if c == "{":
            depth += 1
        elif c == "}":
            if end_brace and depth == 0:
                out.extend(pending)
                return i + 1
            depth -= 1
        if c != "+" and pending:
            out.append(("other", "${"))
            out.extend(pending)
            out.append(("other", "}"))
            pending.clear()
        out.append(("plus" if c == "+" else "other", c))
        last = "a" if (c.isalnum() or c in ")]_$") else c
        i += 1
    out.extend(pending)
    return i


ESCAPES = {"n": "\n", "t": "\t", "r": "\r"}


def escape(src, i):
    c = src[i + 1]
    if c == "u":
        if src[i + 2] == "{":
            j = src.index("}", i)
            return j + 1, chr(int(src[i + 3 : j], 16))
        return i + 6, chr(int(src[i + 2 : i + 6], 16))
    if c == "\n":
        return i + 2, ""
    return i + 2, ESCAPES.get(c, c)


def quoted(src, i):
    q = src[i]
    i += 1
    text = []
    while src[i] != q:
        if src[i] == "\\":
            i, c = escape(src, i)
            text.append(c)
        else:
            text.append(src[i])
            i += 1
    return i + 1, "".join(text)


def template(src, i, out):
    i += 1
    parts = [""]
    while src[i] != "`":
        if src[i] == "\\":
            i, c = escape(src, i)
            parts[-1] += c
        elif src.startswith("${", i):
            inner = [("other", "${")]
            i = lex(src, i + 2, True, inner)
            inner.append(("other", "}"))
            out.extend(inner)
            parts.append("")
        else:
            parts[-1] += src[i]
            i += 1
    return i + 1, parts


def expressions(path):
    """Every maximal `str (+ str)*` of a file, as a list of literal parts."""
    tokens = []
    lex(path.read_text(encoding="utf-8"), 0, False, tokens)
    found = []
    i = 0
    while i < len(tokens):
        kind, value = tokens[i]
        if kind != "str":
            i += 1
            continue
        parts = list(value)
        i += 1
        while i + 1 < len(tokens) and tokens[i][0] == "plus" and tokens[i + 1][0] == "str":
            more = tokens[i + 1][1]
            parts[-1] += more[0]
            parts.extend(more[1:])
            i += 2
        found.append(parts)
    return found


def constants(table):
    cache = {}
    out = []
    for name, file, anchor in table:
        if file not in cache:
            cache[file] = expressions(RUNTIME / file)
        hits = [p for p in cache[file] if anchor in "\u0001".join(p)]
        same = {"\u0001".join(p) for p in hits}
        exact = [s for s in same if s == anchor]
        if exact:
            same = set(exact)
        if len(same) != 1:
            sys.exit(f"{name}: {len(same)} texts in {file} hold {anchor!r}")
        out.append((name, same.pop()))
    return out


def rust_string(s):
    body = json.dumps(s, ensure_ascii=False)[1:-1]
    body = body.replace("\\u0001", "\\u{1}")
    assert "\\u0" not in body and "\\f" not in body and "\\b" not in body.replace("\\\\b", ""), body
    return f'"{body}"'


def render(table):
    lines = [
        "//! Copied from the original by `rust/hooks/gen_texts.py`. Do not edit.",
        "",
    ]
    for name, text in constants(table):
        lines.append(f"pub(crate) const {name}: &str = {rust_string(text)};")
    done = subprocess.run(
        [os.environ.get("RUSTFMT", "rustfmt"), "--edition", "2024", "--emit", "stdout", "--quiet"],
        input="\n".join(lines) + "\n",
        capture_output=True,
        text=True,
        check=True,
    )
    return done.stdout


def main():
    tables = json.loads((ROOT / "rust/hooks/texts.json").read_text(encoding="utf-8"))
    stale = []
    for target, table in tables.items():
        text = render(table)
        path = ROOT / target
        if "--check" in sys.argv:
            if not path.exists() or path.read_text(encoding="utf-8") != text:
                stale.append(target)
        else:
            path.write_text(text, encoding="utf-8")
    if stale:
        sys.exit("stale: " + ", ".join(stale))


if __name__ == "__main__":
    main()

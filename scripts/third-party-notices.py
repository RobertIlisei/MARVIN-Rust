#!/usr/bin/env python3
"""Write the licences of everything from others that is in the built MARVIN.app.

    scripts/third-party-notices.py --engine <marvin-engine> \\
        --packages <derived data>/SourcePackages --out <file> [--draft]

Where the parts come from:
  - the crates of the engine: `cargo tree` for its target, without build,
    test and macro crates; the texts are in cargo's registry
  - Rust's standard library and the crates inside it: the toolchain's own list
  - the Swift packages: the checkouts Xcode built from
  - the grammars in macos/Vendored: LICENSE and SOURCE.md beside them
  - everything else, and a library that ships no text: packaging/licenses/

It works offline, and the same sources give the same bytes. It names every part
whose text is missing, whose licence is not in ALLOWED or is copyleft, and every
crate in the engine's symbols that is not in the list. Then it writes nothing and
ends with 1. With --draft it writes the file all the same and says so in it: for
a build that stays on this Mac.
"""
import argparse
import html
import json
import os
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
RESOLVED = ROOT / "macos/MARVIN.xcodeproj/project.xcworkspace/xcshareddata/swiftpm/Package.resolved"
TARGET = "aarch64-apple-darwin"
RUST = "Rust standard library"

# The allowed licences, and words that only their text has (in lower case).
ALLOWED = {
    "MIT": "to any person obtaining a copy of this software and associated documentation files",
    "Apache-2.0": "apache license version 2.0, january 2004",
    "Apache-2.0 WITH LLVM-exception": "llvm exceptions to the apache 2.0 license",
    "BSD-3-Clause": "may be used to endorse or promote products derived from this software",
    "BSL-1.0": "boost software license - version 1.0",
    "CDLA-Permissive-2.0": "community data license agreement - permissive - version 2.0",
    "ISC": "permission to use, copy, modify, and/or distribute this software for any purpose",
    "Unicode-3.0": "unicode license v3",
    "Unicode-DFS-2016": "obtaining a copy of the unicode data files",
    "Unlicense": "this is free and unencumbered software released into the public domain",
    "Zlib": "altered source versions must be plainly marked as such",
}
COPYLEFT = re.compile(
    r"gnu (lesser |affero |library )?general public license|mozilla public license"
    r"|eclipse public license|common development and distribution license"
    r"|european union public licen[cs]e|attribution-sharealike"
)
# Packages that Xcode fetches and that are not in the app, with the reason.
NOT_IN_APP = {"swift-argument-parser": "only for SwiftTerm's own command line programs"}
# Crates of the standard library itself, which its own entry covers.
RUST_OWN = {"alloc", "compiler_builtins", "core", "panic_abort", "panic_unwind", "std", "std_detect", "unwind"}

LICENCE_FILE = re.compile(r"(?i)^((un)?licen[cs]e|copying|copyright|notice)(?!.*\.(rs|c|h|swift)$)")
NOT_COMPILED = {"tests", "test", "examples", "benches", "docs", "tools"}


class Part:
    def __init__(self, name, version, source, licence, texts, crate=None):
        self.name, self.version, self.source = name, version, source
        self.crate = crate or name.replace("-", "_")
        self.texts = [tidy(t) for t in texts]
        each = [licences_of(t) for t in self.texts]
        self.found = set().union(*each)
        self.copyleft = COPYLEFT.search(plain("\n".join(self.texts)))
        # A package without a declared licence has the ones its texts are, if all are known.
        self.licence = licence or (" AND ".join(sorted(self.found)) if all(each) else "")

    def wrong(self):
        if self.copyleft:
            return f"its licence is copyleft ({self.copyleft[0]})"
        if not self.texts:
            return "it has no licence text"
        if not self.licence:
            return "a licence text of it is none of the allowed ones"
        if not holds(self.licence, ALLOWED):
            return f"its licence is not allowed: {self.licence}"
        if not holds(self.licence, self.found):
            return f"it has no licence text for {self.licence}"
        return None


def plain(text):
    """One line of lower case words, also of a text that is a source comment."""
    return " ".join(re.sub(r"(?m)^\s*(//|#+|\*)", "", text).lower().split())


def licences_of(text):
    words = plain(text)
    return {name for name, mark in ALLOWED.items() if mark in words}


def holds(expression, licences):
    """Whether these licences are enough for an SPDX expression."""
    words = re.findall(r"[()]|[^\s()]+(?: WITH [^\s()]+)?", expression.replace("/", " OR "))
    return eval(" ".join(w.lower() if w in ("AND", "OR", "(", ")") else str(w in licences) for w in words))


def tidy(text):
    lines = [line.rstrip() for line in text.replace("\f", "\n").splitlines()]
    return "\n".join(lines).strip("\n")


def read(path):
    return path.read_text(encoding="utf-8", errors="replace")


def texts_in(folder):
    """The licence texts of a package, without those of its tests or of a submodule."""
    found = []
    for here, folders, files in os.walk(folder):
        here = pathlib.Path(here)
        folders[:] = sorted(
            f for f in folders
            if f.lower() not in NOT_COMPILED and not f.startswith(".") and not (here / f / ".git").exists()
        )
        found += [read(here / f) for f in sorted(files) if LICENCE_FILE.match(f)]
    return found


def run(*command):
    done = subprocess.run(command, cwd=ROOT / "rust", stdout=subprocess.PIPE, text=True)
    if done.returncode:
        sys.exit(f"third-party-notices: {' '.join(command[:2])} failed")
    return done.stdout


def crates():
    of_engine = ["--offline", "--locked"]
    tree = run("cargo", "tree", *of_engine, "-p", "marvin-engine", "--target", TARGET,
               "-e", "normal,no-proc-macro", "--prefix", "none", "-f", "{p}")
    linked = {tuple(line.split()[:2]) for line in tree.splitlines() if line.strip()}
    known = json.loads(run("cargo", "metadata", *of_engine, "--format-version", "1", "--filter-platform", TARGET))
    for p in known["packages"]:
        if p["source"] and (p["name"], "v" + p["version"]) in linked:
            source = p["repository"] or f"https://crates.io/crates/{p['name']}"
            # Its symbols have the name of its library, which can be another one.
            crate = next((t["name"].replace("-", "_") for t in p["targets"] if "lib" in t["kind"]), None)
            yield Part(p["name"], p["version"], source, p["license"],
                       texts_in(pathlib.Path(p["manifest_path"]).parent), crate)


def crates_in(engine):
    """The names of the crates that have a symbol in the engine."""
    names = set()
    for symbol in re.findall(rb"_R[0-9A-Za-z_]{8,}", engine.read_bytes()):
        for at in re.finditer(rb"Cs[0-9A-Za-z]*_(\d+)_?", symbol):
            name = symbol[at.end():at.end() + int(at[1])]
            if len(name) == int(at[1]):
                names.add(name.decode())
    return names


def rust_library(names, extra):
    """The standard library, and the crates inside it that the engine has."""
    top = pathlib.Path(run("rustc", "--print", "sysroot").strip())
    doc = top / "share/doc/rust"
    try:
        page = read(doc / "COPYRIGHT-library.html")
        own = [read(doc / "licenses" / f"{name}.txt") for name in ("Apache-2.0", "LLVM-exception", "Unicode-3.0")]
    except FileNotFoundError as e:
        yield Part(RUST, "", "", None, [])
        print(f"third-party-notices: the Rust toolchain has no {pathlib.Path(e.filename).name}", file=sys.stderr)
        return
    in_tree = page.split('<h2 id="in-tree-files">')[1].split("<h2 ")[0]
    lines = [" ".join(line.split()) for line in html.unescape(re.sub(r"<[^>]+>", "", in_tree)).splitlines()]
    yield Part(RUST, run("rustc", "--version").split()[1], "https://github.com/rust-lang/rust",
               "(MIT OR Apache-2.0) AND Apache-2.0 WITH LLVM-exception AND Unicode-3.0",
               ["\n".join(line for line in lines if line), *own])

    sections = {}
    for section in page.split("<h3>")[1:]:
        name, version = re.match(r"\W*(\S+?)-(\d[^<]*)</h3>", section).groups()
        sections.setdefault(name.replace("-", "_"), {})[version] = section
    libraries = sorted((top / "lib/rustlib" / TARGET / "lib").glob("lib*.rlib"))
    std = b"".join(f.read_bytes() for f in libraries if f.name.startswith("libstd-"))
    for library in libraries:
        crate = library.name[3:].rsplit("-", 1)[0]
        if crate in RUST_OWN or crate in extra or crate not in names:
            continue
        # The list can name other versions than the compiled one. That one is in the
        # paths of the library, sometimes with more digits behind it.
        path = rb"/" + crate.replace("_", "[-_]").encode() + rb"-(\d+\.\d+\.\d+)"
        built = re.findall(path, library.read_bytes() + std)
        listed = sections.get(crate, {})
        version = min(built, key=len).decode() if built else max(listed, default="")
        section = listed.get(version) or listed.get(max(listed, default=""), "")
        licence = re.search(r"<b>License:</b> ([^<]*)</p>", section)
        name = crate.replace("_", "-")
        yield Part(name, version, f"https://crates.io/crates/{name}", licence and licence[1].strip(),
                   [html.unescape(t) for t in re.findall(r"<pre>(.*?)</pre>", section, re.S)])


def swift_packages(folder):
    # The list Xcode wrote for this build. The checkouts can hold packages of an earlier one.
    for p in json.loads(read(RESOLVED))["pins"]:
        if p["identity"] not in NOT_IN_APP:
            name = p["location"].rsplit("/", 1)[-1].replace(".git", "")
            yield Part(name, p["state"].get("version") or "commit " + p["state"]["revision"][:12],
                       p["location"], None, texts_in(folder / "checkouts" / name))


def grammars():
    for folder in sorted((ROOT / "macos/Vendored").iterdir()):
        if folder.is_dir():
            about = dict(re.findall(r"^(Upstream|Commit|Tag):\s*(\S+)", read(folder / "SOURCE.md"), re.M))
            version = about.get("Tag", "").lstrip("v") or "commit " + about["Commit"][:12]
            yield Part(folder.name, version, about["Upstream"], None, texts_in(folder))


def checked_in():
    for file in sorted((ROOT / "packaging/licenses").glob("*.txt")):
        head, text = read(file).split("\n\n", 1)
        about = dict(line.split(": ", 1) for line in head.splitlines())
        yield Part(about["Name"], about["Version"], about["Source"], about["License"], [text])


def page(parts, problems):
    rule = "=" * 78
    # Texts that differ only in their line breaks are one text.
    texts, number = {}, {}
    for text in (text for part in parts for text in part.texts):
        texts.setdefault(" ".join(text.split()), text)
        number[text] = list(texts).index(" ".join(text.split())) + 1
    out = ["MARVIN: licences of the parts that others wrote", ""]
    if problems:
        out += ["DRAFT. This build must not be given to others:", *(f"  {p}" for p in problems), ""]
    out += [
        "MARVIN itself is under the MIT licence. It contains the libraries and files",
        "below. Each names its licence texts by number; the texts follow the list. With",
        "\"A OR B\" either licence may be chosen. The licences of Node.js are in node.txt",
        "beside this file.",
        "", rule,
    ]
    for part in parts:
        out += [
            "", part.name, f"  Version: {part.version}", f"  Source:  {part.source}",
            f"  Licence: {part.licence or 'see its text'}",
            "  Texts:   " + ", ".join(dict.fromkeys(str(number[t]) for t in part.texts)),
        ]
    for count, text in enumerate(texts.values(), 1):
        out += ["", rule, f"Text {count}", rule, "", text]
    return "\n".join(out) + "\n"


def main():
    args = argparse.ArgumentParser(description="The licences of what is in the built app.")
    args.add_argument("--engine", type=pathlib.Path, required=True)
    args.add_argument("--packages", type=pathlib.Path, required=True)
    args.add_argument("--out", type=pathlib.Path, required=True)
    args.add_argument("--draft", action="store_true")
    args = args.parse_args()

    names = crates_in(args.engine)
    others = list(checked_in())
    registry = list(crates())
    library = list(rust_library(names, {p.name for p in others}))
    parts = registry + library + others + list(swift_packages(args.packages)) + list(grammars())
    parts.sort(key=lambda p: (p.name.lower(), p.version))

    problems = [f"{p.name}: {why}" for p in parts if (why := p.wrong())]
    listed = {p.crate for p in parts} | RUST_OWN | {"__rustc"}
    problems += [f"{n}: it is in the engine and not in the list"
                 for n in sorted(names - listed) if not n.startswith("marvin_")]
    if "std" not in names:
        problems.append("the engine has no symbols to compare the list with")

    for problem in problems:
        print(f"third-party-notices: {problem}", file=sys.stderr)
    if problems and not args.draft:
        sys.exit(1)
    args.out.write_text(page(parts, problems), encoding="utf-8")
    print(f"{len(parts)} parts in {args.out.name}" + (", a DRAFT: this build is not for others" if problems else ""))


if __name__ == "__main__":
    main()

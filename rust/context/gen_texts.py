#!/usr/bin/env python3
r"""Copies MARVIN's prompt, skill and tool texts from the TypeScript original.

    python3 -I rust/context/gen_texts.py            # rewrite src/texts.rs and src/texts/
    python3 -I rust/context/gen_texts.py --check    # fail when they are stale

An entry is found by a piece of text that only it holds. `${...}` becomes a
\u{1} mark that `fill` replaces. Two pieces name a run of expressions, joined
with line breaks. The two scripts that are `String.raw` are copied as files.
"""
import importlib.util
import pathlib
import subprocess
import sys
import os

ROOT = pathlib.Path(__file__).resolve().parents[2]
PACKAGES = ROOT / "sidecar/packages"
OUT = ROOT / "rust/context/src"

sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("hooks_gen", ROOT / "rust/hooks/gen_texts.py")
hooks = importlib.util.module_from_spec(spec)
spec.loader.exec_module(hooks)

CTX = "project-context/src/"
RT = "runtime/src/"

TEXTS = {
    CTX + "index.ts": {
        "DUPLICATE_NOTE": "here is a near-copy of",
        "SKIPPED_NOTE": "_Rule files not loaded: ",
        "IMPORTS_HEADING": " (imports ",
        "ADR_BLOCK": "## Architecture Decision Records (",
        "ADR_SOME": " most recently changed of ",
        "ADR_ALL": ("exact", "all \u0001"),
        "MEMORY_RULES": "Curated index of DURABLE FACTS",
        "MEMORY_WHOLE": "for detail.\n\n",
        "MEMORY_MANY": "facts are recorded. Call",
        "MEMORY_NEWEST_HEAD": "Newest:\n",
        "LESSONS": "What earlier sessions learned about THIS",
        "BACKLOG": "Parked, OUT-OF-SCOPE follow-ups",
        "BACKLOG_CLIPPED": "Newest items only",
        "GRAPH": "## Knowledge graph (graphify)",
        "GRAPH_GOD": "  (id: `",
        "GRAPH_COMMUNITY": "] \u0001 nodes",
        "HEADER": "The documents below are authored",
        "HEADER_ONGOING": "# Project context (ongoing turn)",
        "LARGE_NOTE": "> **Note:** this project's context is large",
        "TAIL_MARK": ("exact", " \u2014 recent tail"),
        "NEWEST_LINE": "(`.marvin/memory/",
    },
    CTX + "workflow-health.ts": {
        "GAP_ADR": "no ADRs",
        "GAP_MEMORY": "no project memory",
        "GAP_GRAPH": "no graphify graph",
        "GAP_STALE": "d stale vs newest code",
        "GAP_IGNORE_HAS_GRAPH": "graph likely maps caches",
        "GAP_IGNORE_NO_GRAPH": "write one BEFORE",
        "HEALTH_BLOCK": ("run", "## Workflow health", "The gaps above close on disk", "missing workflow deliverables"),
    },
    CTX + "fingerprint.ts": {
        "FINGERPRINT_BLOCK": ("run", "## Project fingerprint", "These tags drive skill recommendations", "signals from this project"),
        "FINGERPRINT_GROUP": "- **\u0001** ",
        "SKILL_AUDIT_BLOCK": ("run", "## Skill audit pending", "audit and made their call", None),
    },
    CTX + "instruction-rules.ts": {
        "RULE_UNREADABLE": "unreadable or larger than",
        "RULE_OUTSIDE": "outside the project",
        "RULE_TOO_MANY": " rule files",
        "FM_OPEN": "frontmatter is not closed",
        "FM_NOT_LIST": "paths is not a list of strings",
        "FM_LIST_OPEN": "paths list is not closed",
        "FM_CONTROL": "paths contains a control character",
    },
    RT + "personality.ts": {
        "GROUND_TRUTH": "## Ground truth\n",
        "MARVIN_VOICE": "Voice: measured, slightly world-weary",
        "MARVIN_STYLE": "Moderately Advanced Robotic Virtual",
        "NEUTRAL_STYLE": "You are MARVIN \u2014 a pair-programming assistant.",
        "ULTRON_ORIGIN": "You are ULTRON. Not the one",
        "ULTRON_VOICE": "Voice: unhurried and conversational",
        "ULTRON_STYLE": "Now you pair-program with the user.",
        "CORE_BEHAVIOR": "## How you work",
        "SYSTEM_PROMPT": ("exact", "\u0001\n\n\u0001\n\n\u0001\n"),
    },
    RT + "core-skills.ts": {
        "SKILL_ADR": "---\nname: adr\n",
        "SKILL_GRAPH_TOOLS": "---\nname: graph-tools\n",
        "SKILL_BROWSER": "---\nname: browser\n",
        "SKILL_SKILL_AUDIT": "---\nname: skill-audit\n",
        "SKILL_WORKFLOW_AUDIT": "---\nname: workflow-audit\n",
        "SKILL_GREENFIELD": "---\nname: greenfield\n",
        "SKILL_INSTRUCTION_FILES": "---\nname: instruction-files\n",
        "CORE_PLUGIN_DESCRIPTION": "MARVIN's own on-demand procedures",
    },
    RT + "code-nav.ts": {"NAV_PLUGIN_DESCRIPTION": "Language servers installed on this machine"},
    RT + "project-skills-plugin.ts": {"PROJECT_PLUGIN_DESCRIPTION": "Project-local skills committed to"},
    RT + "obsidian-mcp.ts": {
        "STATUS_DESCRIPTION": "Report whether this project is an Obsidian vault",
        "INIT_DESCRIPTION": "Turn this project directory into",
        "EXPORT_GRAPH_DESCRIPTION": "Also export the code graph as notes",
        "STATUS_IS_VAULT": "This project IS an Obsidian vault",
        "STATUS_NOT_VAULT": "This project is NOT yet a vault",
        "STATUS_NOTES": " Notes MARVIN maintains here: ",
        "STATUS_GRAPH_NOTES": " Code-graph notes present.",
        "STATUS_NO_GRAPH_NOTES": " No code-graph notes yet.",
        "STATUS_HIDDEN": "WARNING: no hidden-folder plugin",
        "CANVAS_NONE": "graph canvas export produced no graph.canvas",
        "CANVAS_OK": "code graph canvas at ",
        "CANVAS_SKIPPED": "graph canvas export skipped (",
        "INIT_FAILED": "Could not set up the vault: ",
        "INIT_NOT_REQUESTED": "code-graph export skipped (not requested)",
        "INIT_CREATED": "Created the Obsidian vault for this project.",
        "INIT_EXISTED": "Vault already existed",
        "INIT_FILTERS": " ignore filter(s) so the graph view",
        "INIT_SURFACES": " It now surfaces ",
        "INIT_ITEMS": "given derived links",
        "INIT_HIDDEN": "IMPORTANT: Obsidian does not index dot-prefixed",
        "INIT_TAIL": "Tell the user to open this project directory",
    },
    RT + "obsidian-vault.ts": {
        "INDEX_NOTE": "This project directory is an Obsidian vault. The notes below",
        "INDEX_HIDDEN": "Most of these notes are invisible",
        "INDEX_CANVAS": "**Code graph canvas**",
        "INDEX_DATAVIEW": "These tables are live",
        "INDEX_NO_DATAVIEW": "community plugin and re-run",
    },
}

RAW = {
    "launcher.mjs": RT + "code-nav-launcher.ts",
    "record.mjs": RT + "browser-record-script.ts",
}


def find(expressions, name, anchor):
    if isinstance(anchor, tuple) and anchor[0] == "exact":
        hits = {"\u0001".join(p) for p in expressions if "\u0001".join(p) == anchor[1]}
    else:
        hits = {"\u0001".join(p) for p in expressions if anchor in "\u0001".join(p)}
        if anchor in hits:
            hits = {anchor}
    if len(hits) != 1:
        sys.exit(f"{name}: {len(hits)} texts hold {anchor!r}")
    return hits.pop()


def constants():
    out = []
    for file, table in TEXTS.items():
        expressions = hooks.expressions(PACKAGES / file)
        joined = ["\u0001".join(p) for p in expressions]
        for name, anchor in table.items():
            if isinstance(anchor, tuple) and anchor[0] == "run":
                first = next(i for i, t in enumerate(joined) if t.startswith(anchor[1]))
                last = next(i for i in range(first, len(joined)) if anchor[2] in joined[i])
                items = joined[first : last + 1]
                if anchor[3]:
                    # A variable is a line of the array: a blank line, then it.
                    at = next(i for i, t in enumerate(items) if anchor[3] in t) + 1
                    assert items[at] == "", name
                    items.insert(at + 1, "\u0001")
                out.append((name, "\n".join(items)))
            else:
                out.append((name, find(expressions, name, anchor)))
    return out


def texts_rs():
    lines = ["//! Copied from the original by `rust/context/gen_texts.py`. Do not edit.", ""]
    for name, text in constants():
        lines.append(f"pub(crate) const {name}: &str = {hooks.rust_string(text)};")
    done = subprocess.run(
        [os.environ.get("RUSTFMT", "rustfmt"), "--edition", "2024", "--emit", "stdout", "--quiet"],
        input="\n".join(lines) + "\n",
        capture_output=True,
        text=True,
        check=True,
    )
    return done.stdout


def raw(file):
    source = (PACKAGES / file).read_text(encoding="utf-8")
    body = source.split("= String.raw`", 1)[1]
    return body[: body.rindex("`;")]


def main():
    wanted = {OUT / "texts.rs": texts_rs()}
    wanted.update({OUT / "texts" / name: raw(file) for name, file in RAW.items()})
    stale = []
    for path, text in wanted.items():
        if "--check" in sys.argv:
            if not path.exists() or path.read_bytes() != text.encode("utf-8"):
                stale.append(path.name)
        else:
            path.write_bytes(text.encode("utf-8"))
    if stale:
        sys.exit("stale: " + ", ".join(stale))


main()

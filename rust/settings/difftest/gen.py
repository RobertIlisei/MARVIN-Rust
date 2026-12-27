"""Generated inputs shared by the two differential runs. Everything in them is
invented: no file of the machine is read."""

import json
import random

SKILLS = ["alpha", "beta", "pr-review", "security-audit", "graphify", "claude-api", "xlsx", "Ünicode", "a b", "x" * 90, "dot.name", "-lead", "Upper", "日本", "kebab-case-9"]
ROLES = ["executor", "advisor", "scout", "graphExtractor", "implementer", "auditor", "supervisor", "toString", "constructor", "__proto__", "nobody", ""]
MODELS = ["claude-opus-5-6", "claude-sonnet-5", "claude-haiku-4-5-20251001", "claude-fable-5-2", "anthropic/claude-sonnet-4.5", "off", "", "bad id", "x" * 200, "gpt-4", "claude-9[1m]", "é"]
EFFORTS = ["low", "medium", "high", "xhigh", "max", "none", "", None, 3]
TEXTS = ["", " ", "plain words", "with: colon", "\"quoted\"", "it's", "back\\slash", "line\nbreak", "été straße", "🚀 rocket", "\u00a0nbsp\u00a0", "\u2028sep", "\ufeffbom", "tab\there", "# hash", "- dash", "[list]", "{map}", "> fold", "| block", "a" * 300, "true", "null", "1e9"]


def pick(r, values):
    return r.choice(values)


def words(r, high=4):
    return " ".join(pick(r, TEXTS) for _ in range(r.randint(0, high)))


def json_value(r, depth=0):
    kind = r.randint(0, 9 if depth < 3 else 5)
    if kind == 0:
        return None
    if kind == 1:
        return r.choice([True, False])
    if kind == 2:
        return r.choice([0, 1, -1, 2.5, 100000, 9007199254740993])
    if kind <= 5:
        return r.choice(TEXTS + SKILLS)
    if kind <= 7:
        return [json_value(r, depth + 1) for _ in range(r.randint(0, 3))]
    return {r.choice(SKILLS + ["name", "version", "1", "10", "2"]): json_value(r, depth + 1) for _ in range(r.randint(0, 3))}


def damage(r, text):
    """A stored file as it may be found."""
    roll = r.random()
    if roll < 0.80:
        return text
    if roll < 0.84:
        return text[: r.randint(0, len(text))]
    if roll < 0.86:
        return "\ufeff" + text
    if roll < 0.88:
        return text.replace("\n", "\r\n") + "\r\n"
    if roll < 0.91:
        return json.dumps(json_value(r))
    if roll < 0.93:
        return "null"
    if roll < 0.95:
        return ""
    if roll < 0.97:
        return "{not json"
    return text + ",}"


def stored(r, value):
    indent = r.choice([None, 2, 4])
    return damage(r, json.dumps(value, indent=indent, ensure_ascii=False) + r.choice(["", "\n"]))


def frontmatter(r, name=None):
    """A SKILL.md, mostly well formed."""
    name = name if name is not None else r.choice(SKILLS)
    lines = []
    if r.random() < 0.85:
        value = r.choice([name, f'"{name}"', f"'{name}'", f"  {name}  ", name + " # note", "", "other-name"])
        lines.append(r.choice(["name: ", "name:", "name : ", "Name: ", "  name: "]) + value)
    if r.random() < 0.85:
        style = r.randint(0, 7)
        if style == 0:
            lines.append("description: " + words(r).replace("\n", " "))
        elif style == 1:
            lines.append('description: "' + words(r).replace("\n", " ") + '"')
        elif style == 2:
            lines.append("description: '" + words(r).replace("\n", " ") + "'")
        elif style <= 5:
            lines.append("description: " + r.choice([">", "|", ">-", "|-", ">+", "|+", "> ", "|2", ">  # c"]))
            indent = r.choice(["  ", "    ", "\t", " "])
            for _ in range(r.randint(0, 4)):
                lines.append(r.choice([indent + words(r, 3), "", indent, indent + "  deeper", "out"]))
        elif style == 6:
            lines.append("description:")
            for _ in range(r.randint(0, 3)):
                lines.append("  " + words(r, 2))
        else:
            lines.append("description: \"unterminated")
    for _ in range(r.randint(0, 3)):
        lines.insert(r.randint(0, len(lines)), r.choice(["allowed-tools: [Read]", "# comment", "", "key: value", "  - item", ": odd", "description: second", "name: second", "---x"]))
    opening = r.choice(["---"] * 20 + ["--- ", " ---", "----", "-- -", ""])
    closing = r.choice(["---"] * 20 + ["--- ", " ---", "...", ""])
    body = r.choice(["", "body", "# Title\n\ntext\n---\nmore", words(r)])
    text = "\n".join([opening, *lines, closing, "", body])
    roll = r.random()
    if roll < 0.08:
        text = text.replace("\n", "\r\n")
    elif roll < 0.10:
        text = text.replace("\n", "\r")
    elif roll < 0.13:
        text = "\ufeff" + text
    elif roll < 0.15:
        text = "\n\n" + text
    elif roll < 0.17:
        text = text[: r.randint(0, len(text))]
    return text


def skills_json(r):
    value = {}
    if r.random() < 0.8:
        value["enabled"] = r.choice([r.sample(SKILLS, r.randint(0, 4)), "alpha", [1, None, "alpha"], None, {}])
    for key in ["first", "optional", "after_last_edit", "close"]:
        if r.random() < 0.2:
            value[key] = r.choice([r.sample(SKILLS, 2), "x", [7]])
    if r.random() < 0.2:
        value["strict"] = r.choice([True, False, "true"])
    if r.random() < 0.2:
        value["allowlist"] = r.choice([True, False, "true"])
    if r.random() < 0.2:
        value["profiles"] = {"ui": {"paths": ["apps/**"], "first": ["alpha"]}}
    if r.random() < 0.1:
        value[r.choice(["unknown", "zzz", "1"])] = json_value(r)
    if r.random() < 0.3:
        value["source"] = r.choice(["user", "other"])
    keys = list(value)
    r.shuffle(keys)
    return stored(r, {k: value[k] for k in keys})

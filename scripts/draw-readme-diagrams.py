#!/usr/bin/env python3
"""Writes the two moving drawings of the README into docs/assets/.

    python3 scripts/draw-readme-diagrams.py

`gate-*.svg` shows how three tool calls are decided, `tabs-*.svg` how tabs work
side by side and are merged one by one. Light and dark come from the app's
palette in macos/MARVINLogic/UIStandard.swift. The `-still` files are for a
reader who asked for reduced motion: they show the end of the story. (A browser
does not tell a picture about that wish, so the page has to choose the file.)
"""
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PAIR = re.compile(r'static let (\w+) = UIColorPair\(light: "(\w{6})", dark: "(\w{6})"\)')
PALETTE = {
    name: {"light": f"#{light}", "dark": f"#{dark}"}
    for name, light, dark in PAIR.findall((ROOT / "macos/MARVINLogic/UIStandard.swift").read_text())
}

STYLE = """
  text { font: 14px -apple-system, "SF Pro Text", "Segoe UI", Helvetica, Arial, sans-serif; fill: $textPrimary }
  .code { font: 14px ui-monospace, "SF Mono", Menlo, Consolas, monospace }
  .quiet { fill: $textSecondary } .ok { fill: $success } .ask { fill: $warning } .no { fill: $danger }
  .end { text-anchor: end } .mid { text-anchor: middle }
"""


class Drawing:
    """Shapes, and the keyframes that lead to them."""

    def __init__(self, width, height, seconds, title, desc):
        self.width, self.height, self.seconds = width, height, seconds
        self.title, self.desc = title, desc
        self.css, self.body = [STYLE], []
        self.count = 0

    def add(self, markup):
        self.body.append("  " + markup)

    def animate(self, stops, easing="linear"):
        """A class whose keyframes are {percent: declarations}."""
        self.count += 1
        name = f"a{self.count}"
        frames = " ".join(f"{p:g}% {{ {d} }}" for p, d in stops)
        self.css.append(f"  @keyframes {name} {{ {frames} }}")
        self.css.append(f"  .{name} {{ animation: {name} {self.seconds}s {easing} infinite }}")
        return name

    def appear(self, at, until=None, over=1.2):
        """Hidden, then there from `at`; gone again at `until`."""
        stops = [(0, "opacity: 0"), (at, "opacity: 0"), (at + over, "opacity: 1")]
        if until:
            stops += [(until, "opacity: 1"), (until + over, "opacity: 0"), (100, "opacity: 0")]
        else:
            stops += [(100, "opacity: 1")]
        return self.animate(stops)

    def write(self, name):
        for scheme in ("light", "dark"):
            for still in (False, True):
                css = STYLE.rstrip() if still else "\n".join(self.css)
                text = f"""<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {self.width} {self.height}" role="img" aria-labelledby="t d">
<title id="t">{self.title}</title>
<desc id="d">{self.desc}</desc>
<style>{css}
</style>
<g class="{self.whole}">
{chr(10).join(self.body)}
</g>
</svg>
"""
                text = re.sub(r"\$(\w+)", lambda m: PALETTE[m[1]][scheme], text)
                path = ROOT / "docs/assets" / f"{name}-{scheme}{'-still' if still else ''}.svg"
                path.write_text(text)
                print(path.relative_to(ROOT), path.stat().st_size)

    def loop(self):
        """The whole drawing fades out before it starts again."""
        self.whole = self.animate(
            [(0, "opacity: 0"), (2.5, "opacity: 1"), (96, "opacity: 1"), (99, "opacity: 0"), (100, "opacity: 0")])


def gate():
    d = Drawing(760, 252, 13, "Three tool calls at the gate",
                "Reading a file runs. Editing a file waits until you allow it. A force push is refused.")
    d.loop()
    card, height, start, line, passed, stop = 300, 50, 2, 380, 458, 68
    rows = [48, 116, 184]
    d.add(f'<text class="quiet" x="{start}" y="28">Permissions: asks first</text>')
    d.add(f'<text class="mid" x="{line}" y="28">Gate</text>')
    d.add(f'<text class="quiet end" x="{passed + card}" y="28">Your project</text>')
    post = [(rows[0] - 10, 10), (rows[0] + height, 18), (rows[1] + height, 18), (rows[2] + height, 10)]
    for y, long in post:
        d.add(f'<path d="M{line} {y}v{long}" stroke="$controlBorder" stroke-width="2"/>')
    for y in rows:
        d.add(f'<rect x="{start}" y="{y}" width="{card}" height="{height}" rx="5" fill="none" stroke="$border"/>')

    move = "cubic-bezier(.3,0,.2,1)"

    def door(y, opens=None, shuts=None):
        if opens:
            c = d.animate([(0, "opacity: 1"), (opens, "opacity: 1"), (opens + 1, "opacity: 0"), (100, "opacity: 0")])
            d.add(f'<path class="{c}" opacity="0" d="M{line} {y}v{height}" stroke="$controlBorder" stroke-width="2"/>')
        else:
            c = d.animate([(0, "stroke: $controlBorder; stroke-width: 2"),
                           (shuts, "stroke: $controlBorder; stroke-width: 2"),
                           (shuts + 1, "stroke: $danger; stroke-width: 4"), (100, "stroke: $danger; stroke-width: 4")])
            d.add(f'<path class="{c}" d="M{line} {y}v{height}" stroke="$danger" stroke-width="4"/>')

    def call(y, command, stops, lines):
        """`stops` moves the card, `lines` are (class, text, from, until)."""
        rest = stops[-1][1]
        moves = d.animate([(p, f"transform: translateX({x - start}px)") for p, x in stops], move)
        d.add(f'<g class="{moves}" transform="translate({rest - start} 0)">')
        d.add(f'<rect x="{start}" y="{y}" width="{card}" height="{height}" rx="5" fill="$elevated" stroke="$controlBorder"/>')
        d.add(f'<text class="code" x="{start + 14}" y="{y + 21}">{command}</text>')
        for kind, text, since, until in lines:
            if since is None:
                c = d.animate([(0, "opacity: 1"), (until, "opacity: 1"), (until + 1, "opacity: 0"), (100, "opacity: 0")])
            else:
                c = d.appear(since, until, 1)
            hidden = ' opacity="0"' if until else ""
            d.add(f'<text class="{kind} {c}"{hidden} x="{start + 14}" y="{y + 40}">{text}</text>')
        d.add("</g>")

    door(rows[0], opens=11)
    call(rows[0], "Read UsageLedger.swift", [(0, start), (5, start), (17, passed), (100, passed)],
         [("quiet", "only reads", None, 10), ("ok", "runs", 11, None)])

    door(rows[1], opens=48)
    call(rows[1], "Edit UsageLedger.swift",
         [(0, start), (20, start), (28, stop), (47, stop), (56, passed), (100, passed)],
         [("quiet", "changes a file", None, 28), ("ask", "asks you", 29, 45), ("ok", "you allowed it, so it runs", 46, None)])
    # The question, on the far side of the gate.
    c = d.appear(30, 47, 1)
    y = rows[1]
    d.add(f'<g class="{c}" opacity="0">')
    d.add(f'<text x="{passed}" y="{y + 30}">Allow this edit?</text>')
    d.add(f'<rect x="{passed + 150}" y="{y + 10}" width="64" height="30" rx="5" fill="none" stroke="$controlBorder"/>')
    d.add(f'<text class="mid" x="{passed + 182}" y="{y + 30}">Deny</text>')
    d.add(f'<rect x="{passed + 224}" y="{y + 10}" width="64" height="30" rx="5" fill="none" stroke="$success"/>')
    pressed = d.animate([(0, "opacity: 0"), (43, "opacity: 0"), (44, "opacity: .3"), (100, "opacity: .3")])
    d.add(f'<rect class="{pressed}" x="{passed + 224}" y="{y + 10}" width="64" height="30" rx="5" fill="$success"/>')
    d.add(f'<text class="mid ok" x="{passed + 256}" y="{y + 30}">Allow</text>')
    d.add("</g>")

    door(rows[2], shuts=68)
    call(rows[2], "git push --force", [(0, start), (60, start), (68, stop), (100, stop)],
         [("quiet", "rewrites shared history", None, 67), ("no", "refused, with the reason", 68, None)])
    d.write("gate")


def tabs():
    d = Drawing(760, 240, 17, "Three tabs, merged one by one",
                "Each tab commits on its own branch. Tab A merges. Tab B conflicts with it, takes over your branch "
                "in its own folder, and then merges. Tab C merges last.")
    d.loop()
    main, lanes, left, right = 46, {"A": 108, "B": 166, "C": 224}, 104, 750

    def when(x):
        """Time runs from left to right."""
        return 4 + (x - left) / (right - left) * 76

    def stroke(path, x0, x1, color, width=2, extra=""):
        a, b = when(x0), when(x1)
        c = d.animate([(0, "stroke-dashoffset: 1.1"), (a, "stroke-dashoffset: 1.1"), (b, "stroke-dashoffset: 0"),
                       (100, "stroke-dashoffset: 0")])
        d.add(f'<path class="{c}" d="{path}" fill="none" stroke="{color}" stroke-width="{width}" '
              f'pathLength="1" stroke-dasharray="1 2"{extra}/>')

    def dot(x, y, fill, r=5, ring="$panel"):
        c = d.appear(when(x), None, .8)
        d.add(f'<circle class="{c}" cx="{x}" cy="{y}" r="{r}" fill="{fill}"/>')

    def label(x, y, text, kind="quiet", anchor="mid"):
        c = d.appear(when(x))
        d.add(f'<text class="{kind} {anchor} {c}" x="{x}" y="{y}">{text}</text>')

    d.add(f'<text x="2" y="{main + 5}">Your branch</text>')
    for name, y in lanes.items():
        d.add(f'<text class="quiet" x="2" y="{y + 5}">Tab {name}</text>')

    bend = 50

    def lane(name, commits, leaves):
        y = lanes[name]
        x = left + 20
        stroke(f"M{x} {main}C{x + 25} {main} {x + 25} {y} {x + bend} {y}", x, x + bend, "$info")
        stroke(f"M{x + bend} {y}H{leaves}", x + bend, leaves, "$info")
        for c in commits:
            dot(c, y, "$info")

    def merge(name, leaves):
        y, x = lanes[name], leaves + bend
        stroke(f"M{leaves} {y}C{leaves + 25} {y} {leaves + 25} {main} {x} {main}", leaves, x, "$success")
        dot(x, main, "$success", 7)
        label(x, main - 20, f"you merge {name}", "ok")

    stroke(f"M{left} {main}H{right}", left, right, "$controlBorder")
    lane("C", [215, 305, 415, 530, 610], 650)
    lane("B", [200, 262, 338], 530)
    lane("A", [225, 280], 305)
    merge("A", 305)

    # B is tried against the branch that now holds A.
    y = lanes["B"]
    c = d.appear(when(396), None, .8)
    d.add(f'<g class="{c}"><circle cx="396" cy="{y}" r="9" fill="$panel" stroke="$danger" stroke-width="2"/>'
          f'<path d="M392.5 {y - 3.5}l7 7m0-7l-7 7" stroke="$danger" stroke-width="2"/></g>')
    label(396, y + 26, "conflict", "no")
    stroke(f"M420 {main}C445 {main} 445 {y} 470 {y}", 420, 470, "$warning")
    dot(470, y, "$warning")
    label(470, y + 26, "sync in its own folder", "ask", "start")
    merge("B", 530)
    merge("C", 650)
    d.write("tabs")


gate()
tabs()

#!/usr/bin/env python3
"""The architecture page's hand-drawn diagrams (gen-diagrams runs it).

Each is placed by hand, not by a layout engine, and written as an SVG of its
own: its styles inside, light by default and dark where the reader's system
is dark, as the D2 diagrams beside it. Change a picture here, then run
gen-diagrams (or `python3 hand.py` in this folder).
"""

import html
from pathlib import Path

STYLE = """
svg{--bg:#faf8f4;--ink:#1d1a16;--muted:#6b6156;--line:#857a6d;--box:#f6f1ea;--band:#efe9e0;--accent:#d9581a;--accent-soft:#fdf1e9}
@media (prefers-color-scheme:dark){svg{--bg:#14120f;--ink:#e8e2d9;--muted:#b5ab9d;--line:#8a7f70;--box:#24201b;--band:#1a1714;--accent:#ff7a2f;--accent-soft:#2a1c12}}
.bg{fill:var(--bg)}
.b{fill:var(--box);stroke:var(--line);stroke-width:1.5}
.h{fill:var(--accent-soft);stroke:var(--accent);stroke-width:2}
.o{fill:var(--box);stroke:var(--accent);stroke-width:2;stroke-dasharray:5 4}
.band{fill:var(--band);stroke:var(--line);stroke-width:1}
.sock{fill:none;stroke:var(--accent);stroke-width:3}
.rail{stroke:var(--line);stroke-width:4;stroke-linecap:round}
.a,.a2,.ah,.ad{fill:none;stroke:var(--line);stroke-width:1.6}
.ah{stroke:var(--accent);stroke-dasharray:6 4;stroke-width:2}
.ad{stroke-dasharray:5 4}
.num{fill:var(--accent);stroke:none}
text{font-family:"Source Sans 3",system-ui,-apple-system,"Segoe UI",sans-serif}
.t{fill:var(--ink);font-size:14px;font-weight:700}
.tb{fill:var(--ink);font-size:18px;font-weight:700}
.s{fill:var(--muted);font-size:12.5px}
.l{fill:var(--muted);font-size:12px;font-style:italic}
.n{fill:var(--bg);font:700 12px ui-monospace,monospace}
#ah path{fill:var(--line)}
"""

DEFS = (
    '<defs><marker id="ah" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" '
    'orient="auto-start-reverse"><path d="M0,0 L10,5 L0,10 z"/></marker></defs>'
)


class Drawing:
    def __init__(self, w, h):
        self.w, self.h, self.out = w, h, []

    def box(self, x, y, w, h, lines, cls="b", r=8, big=False):
        self.out.append(f'<rect class="{cls}" x="{x}" y="{y}" width="{w}" height="{h}" rx="{r}"/>')
        self.lines(x + w / 2, y + h / 2, lines, big)

    def lines(self, cx, cy, lines, big=False, anchor="middle", cls=None):
        if isinstance(lines, str):
            lines = [lines]
        step = 17
        top = cy - (len(lines) - 1) * step / 2
        for i, line in enumerate(lines):
            c = cls or ("t" if i == 0 else "s")
            if big and i == 0:
                c = "tb"
            self.text(cx, top + i * step, line, c, anchor)

    def text(self, x, y, text, cls="s", anchor="middle"):
        self.out.append(
            f'<text class="{cls}" x="{x}" y="{y}" text-anchor="{anchor}" dominant-baseline="central">'
            f"{html.escape(text)}</text>"
        )

    def arrow(self, pts, label=None, lx=None, ly=None, cls="a", anchor="middle", both=False):
        d = "M" + " L".join(f"{x},{y}" for x, y in pts)
        start = ' marker-start="url(#ah)"' if both else ""
        self.out.append(f'<path class="{cls}" d="{d}"{start} marker-end="url(#ah)"/>')
        if label:
            if lx is None:
                (x1, y1), (x2, y2) = pts[0], pts[-1]
                lx, ly = (x1 + x2) / 2, (y1 + y2) / 2
            self.lines(lx, ly, label, cls="l", anchor=anchor)

    def curve(self, d, label=None, lx=0, ly=0, cls="a", anchor="middle"):
        self.out.append(f'<path class="{cls}" d="{d}" marker-end="url(#ah)"/>')
        if label:
            self.lines(lx, ly, label, cls="l", anchor=anchor)

    def raw(self, svg):
        self.out.append(svg)

    def svg(self, title):
        return (
            f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {self.w} {self.h}" '
            f'width="{self.w}" height="{self.h}" role="img" aria-label="{html.escape(title)}">'
            f"<style>{STYLE}</style>{DEFS}"
            f'<rect class="bg" width="{self.w}" height="{self.h}"/>' + "".join(self.out) + "</svg>\n"
        )


def overview():
    """Stithy at a glance: stithyd in the middle, what it talks to around it."""
    d = Drawing(640, 380)
    cx, cy = 320, 205
    # Each around it, and its line's label clear of the line.
    around = [
        (320, 45, ["People", "browser, phone"], ("use", 328, 115, "start")),
        (560, 130, ["Coding agents", "on runners"], ("start, watch", 446, 150, "middle")),
        (560, 310, ["The repository", "a worktree per task"], None),
        (80, 310, ["Notifications", "push, email, Slack"], ("tell", 180, 285, "middle")),
        (80, 130, ["Forges, trackers", "GitHub, GitLab, Jira"], ("issues, PRs", 194, 150, "middle")),
    ]
    for x, y, _, _ in around:
        d.raw(f'<line class="a2" x1="{cx}" y1="{cy}" x2="{x}" y2="{y}"/>')
    d.raw(f'<circle class="h" cx="{cx}" cy="{cy}" r="78"/>')
    d.lines(cx, cy, ["stithyd", "web UI · workflows", "plugins · database", "runner hub"], big=True)
    for x, y, lines, _ in around:
        d.box(x - 78, y - 27, 156, 54, lines)
    d.raw('<line class="a2" x1="560" y1="157" x2="560" y2="283" marker-end="url(#ah)"/>')
    d.text(552, 220, "edit, run, commit", "l", "end")
    for _, _, _, label in around:
        if label:
            text, x, y, anchor = label
            d.text(x, y, text, "l", anchor)
    return d.svg("Stithy at a glance")


def server():
    """Inside stithyd: bands, the live updates going back up, the runners outside."""
    d = Drawing(640, 600)
    d.box(120, 20, 180, 50, ["Browsers", "the web UI"])
    d.box(340, 20, 180, 50, ["Forges", "webhooks"])
    for x in (210, 430):
        d.arrow([(x, 72), (x, 108)])
    d.raw('<rect class="band" x="20" y="110" width="600" height="250" rx="10"/>')
    d.text(36, 128, "stithyd", "tb", "start")
    d.box(40, 145, 560, 44, ["HTTP and WebSockets (axum)", "login, the API, live updates, the web UI"], r=4)
    services = ["Projects, tasks", "Workflow engine", "Sessions", "Connections", "Notifications", "Review, story, …"]
    for i, name in enumerate(services):
        d.box(40 + (i % 3) * 190, 205 + (i // 3) * 44, 180, 36, [name], r=4)
    d.box(40, 300, 560, 44, ["Event bus", "every change, once → every open page"], "h", r=4)
    d.curve("M600,322 C630,322 630,167 602,167")
    d.text(632, 245, "live", "l", "end")
    below = [["Store", "SQLite or PostgreSQL"], ["Plugin host", "wasmtime"], ["git", "worktrees"], ["Runner hub", "the connected runners"]]
    for i, lines in enumerate(below):
        x = 20 + i * 152
        d.box(x, 420, 144, 50, lines)
        d.arrow([(x + 72, 362), (x + 72, 418)])
    d.raw('<rect class="b" x="482" y="538" width="144" height="50" rx="8"/>')
    d.raw('<rect class="b" x="476" y="532" width="144" height="50" rx="8"/>')
    d.lines(548, 557, ["Runners", "every agent runs there"])
    d.arrow([(548, 472), (548, 530)], both=True)
    d.lines(536, 501, ["one WebSocket each:", "jobs out, hooks and tools in"], cls="l", anchor="end")
    return d.svg("Inside stithyd")


def plugins():
    """Plugins as sockets: the kinds Stithy asks, the plugins in each."""
    d = Drawing(640, 398)
    d.raw('<rect class="band" x="20" y="20" width="600" height="80" rx="10"/>')
    d.lines(320, 45, ["Stithy"], big=True)
    d.text(320, 72, "asks a plugin wherever it needs something it doesn't know itself", "s")
    sockets = [
        ("Harness", ["Claude Code", "pi", "Oh My Pi", "Copilot CLI", "Demo agents"]),
        ("Tracker", ["GitHub", "GitLab", "Jira Cloud", "Jira Server/DC", "Bitbucket DC"]),
        ("App", ["Automations", "Budgets", "Knowledge", "Workflow health"]),
        ("View", ["Backlog", "Table", "Usage", "Whose turn"]),
    ]
    for i, (name, names) in enumerate(sockets):
        x = 35 + i * 150
        d.raw(f'<path class="sock" d="M{x + 25},100 v18 h70 v-18"/>')
        d.box(x, 130, 120, 34, [name], "h", r=4)
        d.raw(f'<line class="a2" x1="{x + 60}" y1="164" x2="{x + 60}" y2="{180 + len(names) * 42 - 30}"/>')
        for j, plugin in enumerate(names):
            d.box(x - 8, 180 + j * 42, 136, 30, [plugin], r=15)
    return d.svg("Plugins")


def agents():
    """How an agent runs: the runner ⊃ tmux ⊃ sandbox ⊃ agent, its hooks and tools going out."""
    d = Drawing(760, 440)
    rings = [
        (20, 20, 660, 400, "A runner · stithyd runner connect, as its account", "band"),
        (40, 60, 530, 330, "tmux session · the runner's own socket, outlives restarts", "b"),
        (60, 100, 490, 260, "Sandbox · bubblewrap, writes only where it may", "b"),
        (80, 140, 450, 180, "The coding agent · Claude Code, pi, …", "h"),
    ]
    for x, y, w, h, title, cls in rings:
        d.raw(f'<rect class="{cls}" x="{x}" y="{y}" width="{w}" height="{h}" rx="12"/>')
        d.text(x + 14, y + 18, title, "t", "start")
    d.box(115, 180, 170, 110, ["Its worktree", "the runner's checkout", "edits, runs,", "commits"], r=4)
    d.box(330, 180, 170, 48, ["stithyd hook", "hook events"], r=4)
    d.box(330, 242, 170, 48, ["stithyd mcp", "Stithy's tools"], r=4)
    d.box(585, 195, 85, 80, ["Proxy", "the", "runner's"], r=4)
    d.arrow([(500, 204), (583, 222)])
    d.arrow([(500, 266), (583, 248)])
    d.arrow([(670, 235), (755, 235)], ["WebSocket", "to stithyd"], 712, 200)
    return d.svg("How an agent runs")


def states():
    """A session's states as a cycle, Working in the middle."""
    d = Drawing(640, 420)
    d.box(20, 150, 110, 50, ["Starting"])
    d.box(250, 150, 140, 60, ["Working"], "h", big=True)
    d.box(250, 20, 140, 50, ["Waiting", "asked you"])
    d.box(250, 290, 140, 50, ["Idle", "turn ended"])
    d.box(510, 150, 110, 50, ["Exited"], "o")
    d.arrow([(130, 175), (248, 178)], ["first signal"], 190, 162)
    d.curve("M300,148 C290,110 290,95 300,72", ["asks"], 282, 110, anchor="end")
    d.curve("M340,72 C350,95 350,110 340,148", ["answered"], 358, 110, anchor="start")
    d.curve("M300,212 C290,245 290,260 300,288", ["turn ends"], 282, 250, anchor="end")
    d.curve("M340,288 C350,260 350,245 340,212", ["new prompt"], 358, 250, anchor="start")
    d.arrow([(390, 178), (508, 175)], ["ended (from any)"], 450, 162)
    d.curve("M565,200 C565,410 75,410 75,202", ["resumed"], 320, 372, cls="ad")
    return d.svg("A session's states")


def workflow():
    """A workflow run on a track: trigger, steps by outcome, gates, the next state."""
    d = Drawing(640, 330)
    d.raw('<line class="rail" x1="30" y1="120" x2="610" y2="120"/>')
    d.raw('<circle class="h" cx="70" cy="120" r="16"/>')
    d.lines(70, 165, ["Trigger", "a state, a button,", "an event, a time"])
    for x, lines in [(200, ["Step", "start an agent"]), (380, ["Step", "run a command"])]:
        d.box(x - 65, 95, 130, 50, lines)
    d.text(290, 108, "done", "l")
    d.curve("M200,147 C200,220 230,240 280,240", ["failed"], 215, 215, anchor="end")
    d.box(282, 218, 130, 44, ["Step", "tell someone"])
    d.raw('<rect class="o" x="470" y="80" width="14" height="80" rx="3"/>')
    d.text(477, 180, "gates", "l")
    d.box(510, 95, 110, 50, ["Next state", "the task moves"], "h")
    d.text(600, 60, "each outcome picks the next step", "l", "end")
    return d.svg("The workflow engine")


DIAGRAMS = {
    "overview": overview,
    "server": server,
    "plugins": plugins,
    "agents": agents,
    "states": states,
    "workflow": workflow,
}

if __name__ == "__main__":
    here = Path(__file__).resolve().parent
    for name, draw in DIAGRAMS.items():
        (here / f"{name}.svg").write_text(draw())

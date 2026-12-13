// Pulse: the board as charts. How tasks flow through the columns, how long
// each has waited in its column, what the agents are doing, and two weeks of
// tasks made and done. Plain SVG, written with Stithy's view SDK
// (docs/writing-plugins.md).
(async () => {
  const NS = "http://www.w3.org/2000/svg";
  const DAY = 86400, HOUR = 3600;
  const $ = (id) => document.getElementById(id);
  const stithy = await Stithy.connect();
  let board = null, sessions = [];

  const el = (name, attrs, text) => {
    const n = document.createElementNS(NS, name);
    for (const [k, v] of Object.entries(attrs || {})) {
      if (k === "style") Object.assign(n.style, v);
      else n.setAttribute(k, v);
    }
    if (text != null) n.textContent = text;
    return n;
  };
  const svg = (w, h, label) => el("svg", { viewBox: `0 0 ${w} ${h}`, width: w, height: h, role: "img", "aria-label": label });
  const v = (name) => `var(--stithy-${name})`;
  const now = () => Date.now() / 1000;
  // Each chart is drawn at its card's width, so its text keeps its size.
  const width = (id, least) => Math.max(least, Math.floor($(id).clientWidth));

  // A column's colour: from the backlog's grey through Stithy's ember to the
  // green of work done.
  const shade = (i, n) => {
    if (n <= 1) return v("accent");
    const t = i / (n - 1);
    if (t === 0) return v("subtle");
    if (t === 1) return v("working");
    return `color-mix(in oklab, ${v("accent")} ${Math.round(100 - t * 55)}%, ${v("waiting")})`;
  };

  async function load() {
    try {
      board = await stithy.get(`/projects/${stithy.project}/board`);
      sessions = stithy.may("agents.read") ? (await stithy.get(`/projects/${stithy.project}/sessions`)).sessions : [];
      $("msg").textContent = "";
    } catch (e) {
      $("msg").textContent = "Could not load the board: " + e.message;
      return;
    }
    draw();
  }

  const workflows = () => board.workflows || [];
  function workflowOf(task) {
    const pw = workflows().find((w) => w.id === task.workflow_id) || workflows().find((w) => w.is_default);
    return pw ? pw.workflow : board.workflow;
  }
  const isDone = (t) => { const s = workflowOf(t).states; return s[s.length - 1]?.id === t.state; };
  const live = () => sessions.filter((s) => s.state !== "exited");

  // The workflow the charts follow: the board's filter, else the one with the most tasks.
  function chosen(tasks) {
    const pick = stithy.filters?.workflow;
    const byId = (id) => workflows().find((w) => w.id === id);
    if (pick && byId(pick)) return byId(pick);
    const count = (w) => tasks.filter((t) => (t.workflow_id || workflows().find((x) => x.is_default)?.id) === w.id).length;
    return [...workflows()].sort((a, b) => count(b) - count(a))[0] || { id: board.workflow_id, workflow: board.workflow };
  }

  function draw() {
    const tasks = board.tasks.filter((t) => stithy.shown(t));
    const pw = chosen(tasks);
    const inWf = tasks.filter((t) => workflowOf(t) === pw.workflow || t.workflow_id === pw.id);
    kpis(tasks);
    flow(pw.workflow, inWf);
    agents();
    ages(pw.workflow, inWf);
    days(tasks);
  }

  function kpis(tasks) {
    const open = tasks.filter((t) => !isDone(t));
    const working = new Set(live().filter((s) => s.state === "working" || s.state === "starting").map((s) => s.task_id));
    const asks = open.filter((t) => t.question || live().some((s) => s.task_id === t.id && s.state === "waiting"));
    const week = tasks.filter((t) => isDone(t) && now() - t.state_entered_at < 7 * DAY);
    const stuck = open.filter((t) => now() - t.state_entered_at > 2 * DAY && !working.has(t.id));
    const items = [
      ["", open.length, "open tasks"],
      ["waiting", asks.length, "agents asking"],
      ["working", working.size, "tasks with an agent at work"],
      ["accent", stuck.length, "waited over two days"],
      ["", week.length, "done this week"],
    ];
    $("kpis").replaceChildren(...items.map(([cls, n, label]) => {
      const d = document.createElement("div");
      d.className = "kpi " + cls;
      d.innerHTML = `<div class="n">${n}</div><div class="l">${label}</div>`;
      return d;
    }));
  }

  // Each column a bar as tall as its tasks, joined by ribbons: where the work piles up.
  function flow(wf, tasks) {
    $("flow-name").textContent = wf.name;
    const states = wf.states;
    const W = width("flow", 300), H = 230, top = 28, bottom = 196, bw = 26;
    const mid = (top + bottom) / 2;
    const counts = states.map((st) => tasks.filter((t) => t.state === st.id).length);
    const max = Math.max(1, ...counts);
    const step = states.length > 1 ? (W - bw - 40) / (states.length - 1) : 0;
    const x = (i) => 20 + i * step;
    const h = (c) => Math.max(4, (c / max) * (bottom - top));
    const s = svg(W, H, `Tasks per column of ${wf.name}: ` + states.map((st, i) => `${counts[i]} in ${st.name}`).join(", "));
    const defs = el("defs");
    s.append(defs);
    for (let i = 1; i < states.length; i++) {
      const g = el("linearGradient", { id: `rib${i}`, x1: "0", x2: "1" });
      g.append(el("stop", { offset: "0", style: { stopColor: shade(i - 1, states.length), stopOpacity: "0.35" } }));
      g.append(el("stop", { offset: "1", style: { stopColor: shade(i, states.length), stopOpacity: "0.35" } }));
      defs.append(g);
      const [h0, h1] = [h(counts[i - 1]), h(counts[i])];
      const [x0, x1] = [x(i - 1) + bw, x(i)];
      const c = (x0 + x1) / 2;
      const [a0, a1, b0, b1] = [mid - h0 / 2, mid - h1 / 2, mid + h0 / 2, mid + h1 / 2];
      s.append(el("path", { d: `M${x0},${a0} C${c},${a0} ${c},${a1} ${x1},${a1} L${x1},${b1} C${c},${b1} ${c},${b0} ${x0},${b0} Z`, fill: `url(#rib${i})` }));
    }
    states.forEach((st, i) => {
      const hh = h(counts[i]);
      const r = el("rect", { x: x(i), y: mid - hh / 2, width: bw, height: hh, rx: 6, style: { fill: shade(i, states.length) } });
      r.append(el("title", {}, `${st.name}: ${counts[i]}`));
      s.append(r);
      s.append(el("text", { x: x(i) + bw / 2, y: mid - hh / 2 - 8, "text-anchor": "middle", class: "big", style: { fontSize: "16px" } }, String(counts[i])));
      s.append(el("text", { x: x(i) + bw / 2, y: H - 4, "text-anchor": "middle", class: "name" }, short(st.name, Math.max(6, Math.floor(step / 7)))));
    });
    $("flow").replaceChildren(s);
  }
  const short = (t, n) => (t.length > n ? t.slice(0, n - 1) + "…" : t);

  // The agents by state, as a ring with the count of those alive inside.
  function agents() {
    const kinds = [["working", "Working", v("working")], ["waiting", "Asking", v("waiting")], ["idle", "Idle", v("line-strong")], ["starting", "Starting", v("accent")]];
    const counts = kinds.map(([k]) => live().filter((s) => s.state === k).length);
    const total = counts.reduce((a, b) => a + b, 0);
    const R = 60, C = 2 * Math.PI * R;
    const s = svg(150, 150, `${total} agents: ` + kinds.map(([, l], i) => `${counts[i]} ${l.toLowerCase()}`).join(", "));
    s.append(el("circle", { cx: 75, cy: 75, r: R, fill: "none", "stroke-width": 16, style: { stroke: v("surface-2") } }));
    let at = 0;
    kinds.forEach(([, , color], i) => {
      if (!counts[i]) return;
      const len = (counts[i] / total) * C;
      s.append(el("circle", {
        cx: 75, cy: 75, r: R, fill: "none", "stroke-width": 16, "stroke-linecap": "butt",
        "stroke-dasharray": `${Math.max(0, len - 3)} ${C}`, "stroke-dashoffset": -at, transform: "rotate(-90 75 75)", style: { stroke: color },
      }));
      at += len;
    });
    s.append(el("text", { x: 75, y: 80, "text-anchor": "middle", class: "big" }, String(total)));
    s.append(el("text", { x: 75, y: 98, "text-anchor": "middle" }, total === 1 ? "agent" : "agents"));
    const legend = document.createElement("div");
    legend.className = "legend";
    kinds.forEach(([, label, color], i) => {
      const row = document.createElement("div");
      row.innerHTML = `<i style="background:${color}"></i><b>${counts[i]}</b> ${label.toLowerCase()}`;
      legend.append(row);
    });
    $("agents").replaceChildren(s, legend);
  }

  // A lane per open column, each task a dot by how long it has been there
  // (a log scale: an hour, a day, a week). Over two days without an agent: ringed.
  function ages(wf, tasks) {
    const states = wf.states.slice(0, -1).filter((st) => tasks.some((t) => t.state === st.id));
    const W = width("ages", 300), lane = 34, left = 110, right = 16, top = 8;
    const H = top + Math.max(1, states.length) * lane + 26;
    const s = svg(W, H, "How long each open task has been in its column");
    const lo = Math.log(60), hi = Math.log(30 * DAY);
    const px = (sec) => left + ((Math.log(Math.max(60, Math.min(30 * DAY, sec))) - lo) / (hi - lo)) * (W - left - right);
    for (const [label, sec] of [["1 min", 60], ["1 h", HOUR], ["1 day", DAY], ["1 week", 7 * DAY], ["30 days", 30 * DAY]]) {
      s.append(el("line", { x1: px(sec), x2: px(sec), y1: top, y2: H - 22, class: "grid-line" }));
      s.append(el("text", { x: px(sec), y: H - 6, "text-anchor": "middle" }, label));
    }
    if (!states.length) s.append(el("text", { x: left, y: top + 22 }, "No open tasks."));
    const all = wf.states.length;
    states.forEach((st, row) => {
      const cy = top + row * lane + lane / 2;
      s.append(el("text", { x: left - 10, y: cy + 4, "text-anchor": "end", class: "name" }, short(st.name, 16)));
      s.append(el("line", { x1: left, x2: W - right, y1: cy, y2: cy, class: "grid-line", style: { strokeDasharray: "2 4" } }));
      const color = shade(wf.states.findIndex((x) => x.id === st.id), all);
      // Dots too close to each other step up and down, a small beeswarm.
      const placed = [];
      for (const t of tasks.filter((x) => x.state === st.id).sort((a, b) => b.state_entered_at - a.state_entered_at)) {
        const age = now() - t.state_entered_at;
        const cx = px(age);
        let dy = 0;
        for (const k of [0, -1, 1, -2, 2]) {
          dy = k * 7;
          if (!placed.some((p) => Math.hypot(p[0] - cx, p[1] - dy) < 12)) break;
        }
        placed.push([cx, dy]);
        const busy = live().some((x) => x.task_id === t.id && x.state === "working");
        const stuck = age > 2 * DAY && !busy;
        if (stuck) s.append(el("circle", { cx, cy: cy + dy, r: 10, fill: "none", "stroke-width": 2, style: { stroke: v("danger") } }));
        const dot = el("circle", { cx, cy: cy + dy, r: 6, class: "dot", tabindex: 0, role: "button", "aria-label": `#${t.number} ${t.title}`, style: { fill: color, stroke: v("panel"), strokeWidth: "1.5" } });
        dot.append(el("title", {}, `#${t.number} ${t.title}: ${since(age)} in ${st.name}${busy ? ", an agent at work" : ""}`));
        dot.addEventListener("click", () => stithy.open(t));
        dot.addEventListener("keydown", (e) => { if (e.key === "Enter" || e.key === " ") stithy.open(t); });
        s.append(dot);
      }
    });
    $("ages").replaceChildren(s);
  }
  const since = (sec) => sec < HOUR ? `${Math.round(sec / 60)} min` : sec < DAY ? `${Math.round(sec / HOUR)} h` : `${Math.round(sec / DAY)} days`;

  // Tasks made per day as bars, and done per day in front of them.
  function days(tasks) {
    const W = width("days", 260), H = 200, bottom = 22, top = 10, n = 14;
    const start = new Date(); start.setHours(0, 0, 0, 0);
    const day0 = start.getTime() / 1000 - (n - 1) * DAY;
    const bucket = (ts) => Math.floor((ts - day0) / DAY);
    const made = Array(n).fill(0), done = Array(n).fill(0);
    for (const t of tasks) {
      const m = bucket(t.created_at);
      if (m >= 0 && m < n) made[m]++;
      if (isDone(t)) { const d = bucket(t.state_entered_at); if (d >= 0 && d < n) done[d]++; }
    }
    const max = Math.max(1, ...made, ...done);
    const bw = (W - 20) / n;
    const y = (c) => H - bottom - (c / max) * (H - bottom - top);
    const s = svg(W, H, `Tasks made and done per day over the last ${n} days`);
    for (let k = 0; k <= max; k += Math.max(1, Math.ceil(max / 4))) {
      s.append(el("line", { x1: 0, x2: W, y1: y(k), y2: y(k), class: "grid-line" }));
      s.append(el("text", { x: W, y: y(k) - 3, "text-anchor": "end" }, String(k)));
    }
    for (let i = 0; i < n; i++) {
      const x = 4 + i * bw;
      s.append(el("rect", { x, y: y(made[i]), width: bw - 6, height: H - bottom - y(made[i]), rx: 3, style: { fill: v("line-strong") } }, null));
      if (done[i]) s.append(el("rect", { x: x + (bw - 6) / 4, y: y(done[i]), width: (bw - 6) / 2, height: H - bottom - y(done[i]), rx: 2, style: { fill: v("working") } }));
      const d = new Date((day0 + i * DAY) * 1000);
      if (i % 2 === 1 || i === n - 1) s.append(el("text", { x: x + (bw - 6) / 2, y: H - 6, "text-anchor": "middle" }, i === n - 1 ? "today" : `${d.getDate()}.${d.getMonth() + 1}.`));
    }
    $("days").replaceChildren(s);
  }

  await load();
  stithy.on("filters", () => board && draw());
  let again = null;
  const soon = () => { clearTimeout(again); again = setTimeout(load, 400); };
  stithy.on("task", soon);
  stithy.on("task_removed", soon);
  stithy.on("session", soon);
  stithy.on("session_removed", soon);
  stithy.on("workflow_changed", soon);
  setInterval(() => board && draw(), 60_000);
  let wide = innerWidth;
  addEventListener("resize", () => { if (innerWidth !== wide && board) { wide = innerWidth; draw(); } });
})();

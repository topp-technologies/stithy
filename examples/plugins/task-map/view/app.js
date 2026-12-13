// Task map: the project's tasks as a tree of tasks and sub-tasks, coloured by
// where they are in their workflow, marked where an agent works on them.
// Written with Stithy's view SDK (docs/writing-plugins.md).
(async () => {
  const NW = 168, NH = 40, GX = 56, GY = 12, PAD = 12;
  const NS = "http://www.w3.org/2000/svg";
  const $ = (id) => document.getElementById(id);
  const stithy = await Stithy.connect();
  const tasks = new Map();
  const sessions = new Map();
  let board = null, selected = null;

  const el = (name, attrs, text) => {
    const n = document.createElementNS(NS, name);
    for (const [k, v] of Object.entries(attrs || {})) n.setAttribute(k, v);
    if (text != null) n.textContent = text;
    return n;
  };
  const color = (kind) => ({ todo: "var(--stithy-subtle)", active: "var(--stithy-accent)", done: "var(--stithy-working)" })[kind];

  async function load() {
    try {
      board = await stithy.get(`/projects/${stithy.project}/board`);
      tasks.clear();
      for (const t of board.tasks) tasks.set(t.id, t);
    } catch (e) { $("msg").textContent = "Could not load tasks: " + e.message; return; }
    sessions.clear();
    if (stithy.may("agents.read")) {
      try {
        const list = await stithy.get(`/projects/${stithy.project}/sessions`);
        for (const s of list.sessions) sessions.set(s.id, s);
      } catch (e) { $("msg").textContent = "Agents unavailable: " + e.message; }
    }
    draw();
  }

  function workflowOf(task) {
    const all = board.workflows || [];
    const id = task.workflow_id;
    const pw = (id && all.find((w) => w.id === id)) || all.find((w) => w.is_default);
    return pw ? { id: pw.id, wf: pw.workflow } : { id: board.workflow_id, wf: board.workflow };
  }
  // First state: to do; last: done (as Stithy has it); between: in progress.
  function kindOf(task) {
    const { wf } = workflowOf(task);
    const ids = wf.states.map((s) => s.id);
    const i = ids.indexOf(task.state);
    if (i <= 0) return "todo";
    if (i === ids.length - 1) return "done";
    return "active";
  }
  function stateName(task) {
    const s = workflowOf(task).wf.states.find((x) => x.id === task.state);
    return s ? s.name : task.state;
  }
  function agentsOf(task) {
    return [...sessions.values()].filter((s) => s.task_id === task.id && s.state !== "exited");
  }
  function draw() {
    const visible = new Set();
    const shown = new Set();
    for (const t of tasks.values()) if (stithy.shown(t)) { visible.add(t.id); shown.add(t.id); }
    for (const id of visible) { // keep ancestors (dimmed) so the tree stays connected
      let p = tasks.get(id)?.parent_id, n = 0;
      while (p && tasks.has(p) && n++ < 50) { shown.add(p); p = tasks.get(p).parent_id; }
    }
    const kids = new Map(), roots = [];
    const order = (a, b) => a.number - b.number;
    for (const id of shown) {
      const t = tasks.get(id);
      if (t.parent_id && shown.has(t.parent_id)) {
        if (!kids.has(t.parent_id)) kids.set(t.parent_id, []);
        kids.get(t.parent_id).push(t);
      } else roots.push(t);
    }
    roots.sort(order);
    for (const l of kids.values()) l.sort(order);
    // Layered layout: x by depth, y by leaf order, a parent centred on its children.
    const pos = new Map();
    let row = 0, maxDepth = 0;
    const seen = new Set();
    const place = (t, d) => {
      seen.add(t.id);
      maxDepth = Math.max(maxDepth, d);
      const cs = (kids.get(t.id) || []).filter((c) => !seen.has(c.id));
      let y;
      if (!cs.length) { y = row++; } else {
        const ys = cs.map((c) => place(c, d + 1));
        y = (ys[0] + ys[ys.length - 1]) / 2;
      }
      pos.set(t.id, { d, y });
      return y;
    };
    for (const r of roots) place(r, 0);
    const W = PAD * 2 + (maxDepth + 1) * NW + maxDepth * GX, H = PAD * 2 + Math.max(row, 1) * (NH + GY);
    const svg = el("svg", { width: W, height: H, viewBox: `0 0 ${W} ${H}`, role: "img" });
    const X = (d) => PAD + d * (NW + GX), Y = (y) => PAD + y * (NH + GY);
    for (const [id, p] of pos) {
      const t = tasks.get(id);
      if (t.parent_id && pos.has(t.parent_id)) {
        const q = pos.get(t.parent_id);
        const x1 = X(q.d) + NW, y1 = Y(q.y) + NH / 2, x2 = X(p.d), y2 = Y(p.y) + NH / 2, mx = (x1 + x2) / 2;
        svg.appendChild(el("path", { class: "edge", d: `M${x1} ${y1}C${mx} ${y1} ${mx} ${y2} ${x2} ${y2}` }));
      }
    }
    for (const [id, p] of pos) {
      const t = tasks.get(id), agents = agentsOf(t);
      const g = el("g", { class: "node" + (visible.has(id) ? "" : " dim") + (id === selected ? " sel" : ""), tabindex: 0, role: "button", transform: `translate(${X(p.d)} ${Y(p.y)})` });
      g.appendChild(el("title", {}, `#${t.number} ${t.title} (${stateName(t)})`));
      g.appendChild(el("rect", { class: "box", width: NW, height: NH, rx: 8, stroke: agents.length ? "var(--stithy-waiting)" : "var(--stithy-line-strong)", "stroke-dasharray": agents.length ? "5 3" : "0" }));
      g.appendChild(el("rect", { x: 0, y: 0, width: 4, height: NH, rx: 2, fill: color(kindOf(t)) }));
      const title = t.title.length > 21 ? t.title.slice(0, 20) + "…" : t.title;
      g.appendChild(el("text", { x: 12, y: 17, class: "title" }, `#${t.number} ${title}`));
      g.appendChild(el("text", { x: 12, y: 32, class: "state" }, stateName(t).slice(0, 22)));
      if (agents.length) {
        g.appendChild(el("circle", { cx: NW - 12, cy: 12, r: 6, fill: agents.some((a) => a.state === "waiting") ? "var(--stithy-waiting)" : "var(--stithy-fg)" }));
        g.appendChild(el("text", { x: NW - 12, y: 16, "text-anchor": "middle", style: "font-size:9px;fill:var(--stithy-bg)" }, agents.length));
      }
      const pick = () => { selected = id; draw(); };
      g.addEventListener("click", pick);
      g.addEventListener("keydown", (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); pick(); } });
      svg.appendChild(g);
    }
    const c = $("canvas");
    c.replaceChildren(svg);
    $("msg").textContent = pos.size ? "" : "No tasks match the filters.";
    legend();
    panel();
  }

  function legend() {
    const l = $("legend");
    l.replaceChildren();
    for (const [k, label] of [["todo", "To do"], ["active", "In progress"], ["done", "Done"]]) {
      const chip = document.createElement("span");
      chip.className = "stithy-chip";
      const d = document.createElement("span");
      d.className = "dot";
      d.style.background = color(k);
      chip.append(d, label);
      l.appendChild(chip);
    }
    const a = document.createElement("span");
    a.className = "stithy-chip";
    a.textContent = "Dashed outline: an agent is working on it";
    l.appendChild(a);
  }

  function panel() {
    const p = $("panel"), t = tasks.get(selected);
    if (!t) { p.hidden = true; return; }
    p.hidden = false;
    p.replaceChildren();
    const add = (tag, text, cls) => { const n = document.createElement(tag); n.textContent = text; if (cls) n.className = cls; p.appendChild(n); return n; };
    add("h2", `#${t.number} ${t.title}`);
    add("p", `State: ${stateName(t)} (${workflowOf(t).wf.name})`);
    if (t.stage) add("p", `Stage: ${t.stage}`);
    const parent = t.parent_id && tasks.get(t.parent_id);
    if (parent) add("p", `Sub-task of #${parent.number} ${parent.title}`);
    const n = [...tasks.values()].filter((x) => x.parent_id === t.id).length;
    if (n) add("p", `${n} sub-task${n > 1 ? "s" : ""}`);
    if (t.labels.length) add("p", "Labels: " + t.labels.join(", "), "stithy-muted");
    if (t.question) add("p", "An agent is asking a question.", "stithy-danger");
    const ag = agentsOf(t);
    if (ag.length) {
      add("h3", "Agents");
      for (const s of ag) add("p", `#${s.number} ${s.title} · ${s.state}${s.activity ? " · " + s.activity : ""}`, "stithy-muted");
    }
    const open = add("button", "Open the task");
    open.className = "stithy-primary";
    open.addEventListener("click", () => stithy.open(t));
    const close = add("button", "Close");
    close.addEventListener("click", () => { selected = null; draw(); });
  }

  let timer = null;
  const later = () => { clearTimeout(timer); timer = setTimeout(draw, 50); };
  stithy.on("task", (e) => { if (e.task) { tasks.set(e.task.id, e.task); later(); } });
  stithy.on("task_removed", (e) => { tasks.delete(e.task_id); if (selected === e.task_id) selected = null; later(); });
  stithy.on("session", (e) => { if (e.session) { sessions.set(e.session.id, e.session); later(); } });
  stithy.on("session_removed", (e) => { sessions.delete(e.session_id); later(); });
  stithy.on("workflow_changed", load);
  stithy.on("filters", later); // the board's filters: stithy.shown follows them

  await load();
})();

/* SPDX-License-Identifier: MIT OR Apache-2.0 (Copyright 2026 Thomas Topp) */
/* Stithy's SDK for plugin views (docs/plugins.md, "Writing views").
   <script src="/plugin-sdk/stithy.js"></script>, then:
   const stithy = await Stithy.connect();
   const board = await stithy.get(`/projects/${stithy.project}/board`); */
(() => {
  "use strict";

  let next = 0;
  const waiting = new Map();
  const listeners = new Map();
  let subscribed = null;
  let filters = null;
  let pressed = null;

  addEventListener("message", (e) => {
    const d = e.data;
    if (e.source !== parent || !d || d.stithy !== 1) return;
    if (d.event) {
      if (d.event.type === "filters") filters = d.event.filters;
      if (d.event.type === "bar") {
        if (pressed) pressed(d.event.id);
        return;
      }
      for (const key of [d.event.type, "*"]) for (const fn of listeners.get(key) || []) fn(d.event);
      return;
    }
    const w = waiting.get(d.id);
    if (!w) return;
    waiting.delete(d.id);
    if (d.error) {
      const error = new Error(d.error.message);
      error.code = d.error.code;
      error.status = d.error.status || 0;
      w.no(error);
    } else {
      w.ok(d.result);
    }
  });

  function call(name, fields) {
    next += 1;
    const id = next;
    return new Promise((ok, no) => {
      waiting.set(id, { ok, no });
      parent.postMessage(Object.assign({}, fields, { stithy: 1, id, call: name }), "*");
    });
  }

  function applyTheme(theme, place) {
    const root = document.documentElement;
    for (const [name, value] of Object.entries(theme || {})) if (value) root.style.setProperty(`--stithy-${name}`, value);
    root.dataset.stithyPlace = place;
  }

  let connected = null;

  // In a task's tab or a project's settings the frame is as tall as what it
  // shows, an open popover (a dropdown's list) included: it grows to fit
  // one rather than cut it off (`data-stithy-fit` says so to the view). In a
  // task's details it is as tall as its content, which may be nothing: then
  // the section is hidden.
  function fitHeight(place) {
    let last = -1;
    const root = document.documentElement;
    root.dataset.stithyFit = "1";
    const content = () => {
      let bottom = 0;
      for (const child of document.body.children) {
        const box = child.getBoundingClientRect();
        if (box.height > 0) bottom = Math.max(bottom, box.bottom + window.scrollY);
      }
      return bottom;
    };
    const tell = () => {
      let height = place === "task_details" ? content() : root.scrollHeight;
      for (const open of document.querySelectorAll(":popover-open")) {
        height = Math.max(height, open.getBoundingClientRect().bottom + window.scrollY + 8);
      }
      height = Math.ceil(height);
      if (height !== last) {
        last = height;
        call("resize", { height }).catch(() => {});
      }
    };
    const sizes = new ResizeObserver(tell);
    sizes.observe(root);
    sizes.observe(document.body);
    for (const child of document.body.children) sizes.observe(child);
    // A popover opening or closing (its toggle doesn't bubble), after it's placed.
    document.addEventListener("toggle", () => requestAnimationFrame(tell), true);
    tell();
  }

  /** Says hello to the page (once): where the view is, what it may use, the theme. */
  function connect() {
    if (connected) return connected;
    connected = call("hello").then((hello) => {
      applyTheme(hello.theme, hello.place);
      filters = hello.filters || null;
      let at = hello.at || null;
      const kept = Object.assign(Object.create(null), hello.kept || {});
      if (hello.fit) fitHeight(hello.place);
      const api = (method, path, body) => call("api", { method, path, body });
      return Object.freeze({
        project: hello.project,
        task: hello.task || null,
        place: hello.place,
        view: hello.view,
        origin: hello.origin || "",
        person: hello.person || null,
        get at() {
          return at;
        },
        scopes: hello.api || [],
        theme: hello.theme || {},
        links: Object.freeze(hello.links || []),
        get filters() {
          return filters;
        },
        may: (scope) => {
          const scopes = hello.api || [];
          const area = scope.split(".")[0];
          return scopes.includes(scope) || (scope.endsWith(".read") && scopes.some((s) => s.startsWith(area + ".")));
        },
        api,
        get: (path) => api("GET", path),
        post: (path, body) => api("POST", path, body),
        put: (path, body) => api("PUT", path, body),
        patch: (path, body) => api("PATCH", path, body),
        delete: (path, body) => api("DELETE", path, body),
        plugin: (name, args) => call("plugin", { name, args: args === undefined ? null : args }),
        open: (task) => call("open", { task: typeof task === "string" ? task : task.id }),
        delegate: (scopes) => call("delegate", { scopes }),
        go: (path) => call("go", { path }),
        setAt: (value) => {
          at = value || null;
          return call("at", { at });
        },
        startAgent: (prompt) => call("start_agent", { prompt }),
        dialog: ({ plugin, view, at, title }) => call("dialog", { plugin, view, at: at || null, title: title || null }),
        close: () => call("close"),
        bar: (buttons, onPress) => {
          pressed = onPress || null;
          return call("bar", { buttons: buttons || [] });
        },
        kept: (key) => (key in kept ? kept[key] : null),
        keep: (key, value) => {
          if (value === null || value === undefined) delete kept[key];
          else kept[key] = String(value);
          return call("keep", { key, value: value === null || value === undefined ? null : String(value) });
        },
        shown: (task) => !filters || filters.tasks.includes(typeof task === "string" ? task : task.id),
        on(type, fn) {
          if (!subscribed) {
            subscribed = call("subscribe");
            subscribed.catch((e) => console.warn("Stithy: events can't be heard:", e.message));
          }
          if (!listeners.has(type)) listeners.set(type, new Set());
          listeners.get(type).add(fn);
          return () => listeners.get(type).delete(fn);
        },
      });
    });
    return connected;
  }

  window.Stithy = Object.freeze({ connect });
})();

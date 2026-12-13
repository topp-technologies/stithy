/* SPDX-License-Identifier: MIT OR Apache-2.0 (Copyright 2026 Thomas Topp) */
/* Stithy's components for plugin views, optional (docs/plugins.md, "Writing views"):
   <script src="/plugin-sdk/components.js"></script>, then use the elements:

   <stithy-markdown>        Markdown as Stithy shows it (text inside, or .text = "…"); no HTML passes
   <stithy-status state="working">   an agent's or task's state as a pill (working, waiting, idle, done, failed)
   <stithy-empty heading="No notes yet">Add one with the button above.</stithy-empty>
   <stithy-tabs> with <button value="a">…</button> inside: one chosen (.value, a "change" event)
   <stithy-dialog heading="…">…</stithy-dialog>    .open() / .close(), Escape closes
   <stithy-time at="1765000000">   a Unix time as "3 min ago", the full time on hover

   They use the page's theme (stithy.css, which Stithy adds to every view). */
(() => {
  "use strict";

  const css = (text) => {
    const sheet = new CSSStyleSheet();
    sheet.replaceSync(text);
    return sheet;
  };

  const escape = (s) => s.replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);

  /** Markdown to HTML: headings, paragraphs, lists, quotes, code, tables, links, emphasis. Everything is escaped first. */
  function markdown(source) {
    const lines = String(source).replace(/\r\n?/g, "\n").split("\n");
    const out = [];
    const inline = (text) =>
      escape(text)
        .replace(/`([^`]+)`/g, "<code>$1</code>")
        .replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>")
        .replace(/(^|[^*])\*([^*\s][^*]*)\*/g, "$1<em>$2</em>")
        .replace(/\[([^\]]+)\]\(([^)\s]+)\)/g, (m, label, href) => (/^(https?:|mailto:|#|\/)/i.test(href) ? `<a href="${href}" target="_blank" rel="noopener noreferrer">${label}</a>` : label));
    let i = 0;
    while (i < lines.length) {
      const line = lines[i];
      const fence = line.match(/^```\s*([\w-]*)/);
      if (fence) {
        const code = [];
        i += 1;
        while (i < lines.length && !/^```/.test(lines[i])) code.push(lines[i++]);
        i += 1;
        out.push(`<pre><code${fence[1] ? ` data-lang="${escape(fence[1])}"` : ""}>${escape(code.join("\n"))}</code></pre>`);
        continue;
      }
      const heading = line.match(/^(#{1,6})\s+(.*)$/);
      if (heading) {
        const level = heading[1].length;
        out.push(`<h${level}>${inline(heading[2])}</h${level}>`);
        i += 1;
        continue;
      }
      if (/^\s*[-*+]\s+/.test(line) || /^\s*\d+[.)]\s+/.test(line)) {
        const ordered = /^\s*\d/.test(line);
        const items = [];
        while (i < lines.length && (ordered ? /^\s*\d+[.)]\s+/ : /^\s*[-*+]\s+/).test(lines[i])) {
          const item = lines[i].replace(/^\s*(?:[-*+]|\d+[.)])\s+/, "");
          const task = item.match(/^\[([ xX])\]\s+(.*)$/);
          items.push(task ? `<li><input type="checkbox" disabled${task[1] === " " ? "" : " checked"}> ${inline(task[2])}</li>` : `<li>${inline(item)}</li>`);
          i += 1;
        }
        out.push(ordered ? `<ol>${items.join("")}</ol>` : `<ul>${items.join("")}</ul>`);
        continue;
      }
      if (/^>\s?/.test(line)) {
        const quote = [];
        while (i < lines.length && /^>\s?/.test(lines[i])) quote.push(lines[i++].replace(/^>\s?/, ""));
        out.push(`<blockquote>${markdown(quote.join("\n"))}</blockquote>`);
        continue;
      }
      if (/^\|.*\|\s*$/.test(line) && i + 1 < lines.length && /^\|[\s:|-]+\|\s*$/.test(lines[i + 1])) {
        const cells = (row) => row.trim().replace(/^\||\|$/g, "").split("|").map((c) => c.trim());
        const head = cells(line);
        i += 2;
        const rows = [];
        while (i < lines.length && /^\|.*\|\s*$/.test(lines[i])) rows.push(cells(lines[i++]));
        out.push(`<table><thead><tr>${head.map((c) => `<th>${inline(c)}</th>`).join("")}</tr></thead><tbody>${rows.map((r) => `<tr>${r.map((c) => `<td>${inline(c)}</td>`).join("")}</tr>`).join("")}</tbody></table>`);
        continue;
      }
      if (/^(-{3,}|\*{3,})\s*$/.test(line)) {
        out.push("<hr>");
        i += 1;
        continue;
      }
      if (!line.trim()) {
        i += 1;
        continue;
      }
      const para = [];
      while (i < lines.length && lines[i].trim() && !/^(#{1,6}\s|```|>\s?|\s*[-*+]\s+|\s*\d+[.)]\s+|\|)/.test(lines[i])) para.push(lines[i++]);
      if (para.length === 0) para.push(lines[i++]);
      out.push(`<p>${para.map(inline).join("<br>")}</p>`);
    }
    return out.join("\n");
  }

  const markdownSheet = css(`
    :host { display: block; line-height: 1.6; overflow-wrap: anywhere; }
    h1, h2, h3, h4, h5, h6 { margin: 1em 0 .4em; line-height: 1.25; font-weight: 600; }
    h1 { font-size: 1.4em; } h2 { font-size: 1.2em; } h3 { font-size: 1.05em; }
    :first-child { margin-top: 0; }
    p, ul, ol, blockquote, pre, table { margin: 0 0 .8em; }
    ul, ol { padding-left: 1.4em; }
    a { color: var(--stithy-accent); }
    code { font-family: var(--stithy-mono); font-size: .9em; background: var(--stithy-surface-2); border-radius: 5px; padding: 1px 5px; }
    pre { background: var(--stithy-surface); border: 1px solid var(--stithy-line); border-radius: 8px; padding: 10px 12px; overflow-x: auto; }
    pre code { background: none; padding: 0; }
    blockquote { border-left: 3px solid var(--stithy-line-strong); margin-left: 0; padding-left: 12px; color: var(--stithy-muted); }
    table { border-collapse: collapse; display: block; overflow-x: auto; }
    th, td { border: 1px solid var(--stithy-line); padding: 5px 9px; text-align: left; }
    th { color: var(--stithy-subtle); font-weight: 500; }
    hr { border: 0; border-top: 1px solid var(--stithy-line); margin: 1em 0; }
  `);

  class StithyMarkdown extends HTMLElement {
    #text = null;
    connectedCallback() {
      if (!this.shadowRoot) {
        this.attachShadow({ mode: "open" }).adoptedStyleSheets = [markdownSheet];
      }
      this.#render();
    }
    get text() {
      return this.#text ?? this.textContent;
    }
    set text(value) {
      this.#text = value == null ? "" : String(value);
      this.#render();
    }
    #render() {
      if (this.shadowRoot) this.shadowRoot.innerHTML = markdown(this.text);
    }
  }

  const statusSheet = css(`
    :host { display: inline-flex; align-items: center; gap: 6px; border-radius: 99px; padding: 2px 9px; font-size: 12px;
      border: 1px solid var(--stithy-line-strong); color: var(--stithy-fg-2); white-space: nowrap; }
    :host::before { content: ""; width: 7px; height: 7px; border-radius: 50%; background: var(--dot, var(--stithy-subtle)); }
    :host([state="working"]) { --dot: var(--stithy-working); }
    :host([state="waiting"]) { --dot: var(--stithy-waiting); color: var(--stithy-waiting); }
    :host([state="done"]) { --dot: var(--stithy-working); }
    :host([state="failed"]) { --dot: var(--stithy-danger); color: var(--stithy-danger); }
  `);
  const STATE_WORDS = { working: "Working", waiting: "Waiting for you", idle: "Idle", done: "Done", failed: "Failed", starting: "Starting", exited: "Ended" };

  class StithyStatus extends HTMLElement {
    static observedAttributes = ["state"];
    connectedCallback() {
      if (!this.shadowRoot) {
        const root = this.attachShadow({ mode: "open" });
        root.adoptedStyleSheets = [statusSheet];
        root.innerHTML = "<slot></slot>";
      }
      this.#fill();
    }
    attributeChangedCallback() {
      this.#fill();
    }
    #fill() {
      if (!this.childNodes.length || this.dataset.filled) {
        this.textContent = STATE_WORDS[this.getAttribute("state")] ?? this.getAttribute("state") ?? "";
        this.dataset.filled = "1";
      }
    }
  }

  const emptySheet = css(`
    :host { display: flex; flex-direction: column; align-items: center; gap: 6px; text-align: center;
      border: 1px dashed var(--stithy-line-strong); border-radius: 12px; padding: 28px 16px; color: var(--stithy-muted); }
    b { color: var(--stithy-fg); font-weight: 600; font-size: 15px; }
  `);

  class StithyEmpty extends HTMLElement {
    static observedAttributes = ["heading"];
    connectedCallback() {
      if (!this.shadowRoot) {
        const root = this.attachShadow({ mode: "open" });
        root.adoptedStyleSheets = [emptySheet];
        root.innerHTML = "<b></b><slot></slot>";
      }
      this.attributeChangedCallback();
    }
    attributeChangedCallback() {
      const b = this.shadowRoot?.querySelector("b");
      if (b) b.textContent = this.getAttribute("heading") ?? "";
    }
  }

  const tabsSheet = css(`
    :host { display: flex; gap: 4px; overflow-x: auto; border-bottom: 1px solid var(--stithy-line); }
    ::slotted(button) { border: 0 !important; border-radius: 0 !important; background: none !important; min-height: 36px;
      padding: 6px 10px !important; color: var(--stithy-muted) !important; border-bottom: 2px solid transparent !important; white-space: nowrap; }
    ::slotted(button[aria-selected="true"]) { color: var(--stithy-fg) !important; border-bottom-color: var(--stithy-accent) !important; }
  `);

  class StithyTabs extends HTMLElement {
    connectedCallback() {
      if (!this.shadowRoot) {
        const root = this.attachShadow({ mode: "open" });
        root.adoptedStyleSheets = [tabsSheet];
        root.innerHTML = "<slot></slot>";
        this.setAttribute("role", "tablist");
        this.addEventListener("click", (e) => {
          const button = e.target.closest("button");
          if (!button || button.parentElement !== this) return;
          this.value = button.value;
          this.dispatchEvent(new Event("change", { bubbles: true }));
        });
      }
      this.value = this.getAttribute("value") ?? this.querySelector("button")?.value ?? "";
    }
    get value() {
      return this.getAttribute("value") ?? "";
    }
    set value(v) {
      this.setAttribute("value", v);
      for (const b of this.querySelectorAll(":scope > button")) {
        b.setAttribute("role", "tab");
        b.setAttribute("aria-selected", String(b.value === v));
      }
    }
  }

  const dialogSheet = css(`
    dialog { width: min(520px, calc(100vw - 32px)); max-height: calc(100vh - 32px); background: var(--stithy-panel); color: var(--stithy-fg);
      border: 1px solid var(--stithy-line-strong); border-radius: 14px; padding: 16px; }
    dialog::backdrop { background: rgb(0 0 0 / .55); }
    header { display: flex; align-items: center; justify-content: space-between; gap: 12px; margin-bottom: 12px; }
    h2 { margin: 0; font-size: 16px; font-weight: 600; }
    button { font: inherit; color: var(--stithy-muted); background: none; border: 0; min-width: 36px; min-height: 36px; cursor: pointer; border-radius: 8px; }
  `);

  class StithyDialog extends HTMLElement {
    static observedAttributes = ["heading"];
    connectedCallback() {
      if (!this.shadowRoot) {
        const root = this.attachShadow({ mode: "open" });
        root.adoptedStyleSheets = [dialogSheet];
        root.innerHTML = `<dialog><header><h2></h2><button aria-label="Close">✕</button></header><slot></slot></dialog>`;
        root.querySelector("button").addEventListener("click", () => this.close());
        root.querySelector("dialog").addEventListener("close", () => this.dispatchEvent(new Event("close")));
      }
      this.attributeChangedCallback();
    }
    attributeChangedCallback() {
      const h = this.shadowRoot?.querySelector("h2");
      if (h) h.textContent = this.getAttribute("heading") ?? "";
    }
    open() {
      this.shadowRoot?.querySelector("dialog")?.showModal();
    }
    close() {
      this.shadowRoot?.querySelector("dialog")?.close();
    }
  }

  const ago = (seconds) => {
    const s = Math.round(Date.now() / 1000 - seconds);
    if (s < 45) return "just now";
    if (s < 3600) return `${Math.round(s / 60)} min ago`;
    if (s < 86400) return `${Math.round(s / 3600)} h ago`;
    if (s < 86400 * 30) return `${Math.round(s / 86400)} d ago`;
    return new Date(seconds * 1000).toLocaleDateString();
  };

  class StithyTime extends HTMLElement {
    static observedAttributes = ["at"];
    connectedCallback() {
      this.attributeChangedCallback();
    }
    attributeChangedCallback() {
      const at = Number(this.getAttribute("at"));
      if (!Number.isFinite(at) || at <= 0) return;
      this.textContent = ago(at);
      this.title = new Date(at * 1000).toLocaleString();
    }
  }

  const define = (name, cls) => customElements.get(name) || customElements.define(name, cls);
  define("stithy-markdown", StithyMarkdown);
  define("stithy-status", StithyStatus);
  define("stithy-empty", StithyEmpty);
  define("stithy-tabs", StithyTabs);
  define("stithy-dialog", StithyDialog);
  define("stithy-time", StithyTime);

  window.StithyComponents = Object.freeze({ markdown });
})();

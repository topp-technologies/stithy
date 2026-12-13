import { PNG, attach, expect, isPhone, test, noWebgl } from "./fixtures";

// Sessions run e2e/fake-harness/claude, which echoes what it is sent and reports
// Claude Code's hook events, so no real agent (or API key) is needed. They
// run in its terminal, which is what these are about (claude-chat.spec.ts: the chat).

interface Session {
  id: string;
  state: string;
}

test.beforeEach(async ({ page }) => {
  // Without WebGL xterm.js renders rows as DOM text the test can read.
  await page.addInitScript(noWebgl);
});

test("start a session, attach to its terminal and type into it", async ({ page, project, api, shot }) => {
  await page.goto(`/p/${project.id}/sessions`);
  await page.getByRole("button", { name: "New session" }).first().click();
  const dialog = page.getByRole("dialog", { name: "New session" });
  await expect(dialog.getByLabel("Harness")).toHaveText("Claude Code");
  // Long choices (the Mode's default) are cut, not the dialog: every field fits the screen.
  const width = page.viewportSize()!.width;

  for (const field of await dialog.getByRole("combobox").all()) {
    const box = (await field.boundingBox())!;

    expect(box.x + box.width).toBeLessThanOrEqual(width);
  }

  // Claude Code runs as a chat by default; this is about its terminal.
  await dialog.getByLabel("Runs as").click();
  await page.getByRole("option", { name: "A terminal" }).click();
  await dialog.getByLabel("Prompt (optional)").fill("first words");
  await dialog.getByRole("button", { name: "Start session" }).click();
  await expect(page).toHaveURL(/\/sessions\/[^/]+$/);
  const sessionId = page.url().split("/").pop()!;

  // The harness's hooks reach the daemon: it goes idle after the first answer.
  await expect.poll(async () => (await api.call<Session>("GET", `/sessions/${sessionId}`)).state).toBe("idle");

  // The prompt box sends text into the terminal.
  await page.getByLabel("Prompt", { exact: true }).fill("from the prompt box");
  await page.getByRole("button", { name: "Send prompt" }).click();

  await page.getByRole("button", { name: "Terminal" }).click();
  const screen = page.locator(".xterm-rows");
  await expect(screen).toContainText("Fake Claude ready.");
  await expect(screen).toContainText("echo: first words");
  await expect(screen).toContainText("echo: from the prompt box");

  // Typing goes straight to the agent; phones press Enter on the key bar.
  await page.locator(".xterm").click();
  await page.keyboard.type("typed in the terminal");

  if (isPhone(page)) await page.getByRole("toolbar", { name: "Terminal keys" }).getByRole("button", { name: "Enter" }).click();
  else await page.keyboard.press("Enter");
  await expect(screen).toContainText("echo: typed in the terminal");
  await shot("session-terminal");

  await expect.poll(async () => (await api.call<Session>("GET", `/sessions/${sessionId}`)).state).toBe("idle");
  // Idle, Stop is still a button of its own, and says it stopped.
  await page.getByRole("toolbar", { name: "Session actions" }).getByRole("button", { name: "Stop" }).click();
  await expect.poll(async () => (await api.call<Session>("GET", `/sessions/${sessionId}`)).state).toBe("exited");
  // Right after, it can be undone: Resume says so, on a phone too.
  await expect(page.getByRole("toolbar", { name: "Session actions" }).getByRole("status")).toHaveText("Stopped");
  await shot("session-stopped-undo");
  await page.getByRole("button", { name: "Undo" }).click();
  await expect.poll(async () => (await api.call<Session>("GET", `/sessions/${sessionId}`)).state, { timeout: 20_000 }).not.toBe("exited");
  await expect(page.getByRole("toolbar", { name: "Session actions" }).getByRole("button", { name: "Stop" })).toBeVisible();
});

test("phone: swipe the terminal to scroll back", async ({ page, project, api }) => {
  test.skip(!isPhone(page), "phones only");
  const worktrees = await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${project.id}/worktrees`);

  const started = await api.call<Session>("POST", `/projects/${project.id}/sessions`, {
    worktree_id: worktrees.find((w) => w.is_main)!.id,
    harness: "claude",
    terminal: true,
    prompt: Array.from({ length: 80 }, (_, i) => `row ${i + 1}`).join("\n"),
  });

  await expect.poll(async () => (await api.call<Session>("GET", `/sessions/${started.id}`)).state).toBe("idle");
  await page.goto(`/p/${project.id}/sessions/${started.id}`);
  await page.getByRole("button", { name: "Terminal" }).click();
  const screen = page.locator(".xterm-rows");
  await expect(screen).toContainText("row 80");
  const topRow = async () => Math.min(...[...(await screen.innerText()).matchAll(/row (\d+)/g)].map((m) => Number(m[1])));
  const before = await topRow();
  expect(before).toBeGreaterThan(10);

  // Swipes are the terminal's: the browser doesn't pull to refresh or pan.
  await expect(page.locator(".xterm").locator("..")).toHaveCSS("touch-action", "none");

  // Drag a finger slowly down the terminal by `lines` rows: earlier lines come
  // into view, as many as the finger moved (no glide after a slow drag).
  // Negative `lines` drags up (back towards the newest output).
  const drag = (lines: number) =>
    page.locator(".xterm").evaluate(async (el, lines) => {
      const r = el.getBoundingClientRect();
      const lineHeight = r.height / el.querySelectorAll(".xterm-rows > div").length;
      const touch = (y: number) => new Touch({ identifier: 1, target: el, clientX: r.left + r.width / 2, clientY: y });

      const fire = (type: string, y: number, active: boolean) =>
        el.dispatchEvent(
          new TouchEvent(type, { touches: active ? [touch(y)] : [], changedTouches: [touch(y)], bubbles: true, cancelable: true }),
        );

      let y = lines < 0 ? r.bottom - 40 : r.top + 40;
      fire("touchstart", y, true);
      // Past the 8px a tap may wobble, then a line at a time.
      fire("touchmove", (y += Math.sign(lines) * 9), true);

      for (let i = 0; i < Math.abs(lines); i++) {
        await new Promise((done) => setTimeout(done, 120));
        fire("touchmove", (y += Math.sign(lines) * lineHeight), true);
      }

      await new Promise((done) => setTimeout(done, 150));
      fire("touchend", y, false);
    }, lines);

  await drag(6);

  // tmux scrolls a line per line moved.
  await expect.poll(topRow).toBe(before - 6);
  await drag(4);
  await expect.poll(topRow).toBe(before - 10);

  // Back at the bottom; then a full-screen agent that takes the mouse (like
  // Claude Code and pi) gets plain wheel events, one per three lines.
  await drag(-12);
  await expect.poll(topRow).toBe(before);
  await api.call("POST", `/sessions/${started.id}/prompt`, { text: "fullscreen" });
  await expect(screen).toContainText("wheel up 0 down 0 shifted 0");
  await drag(6);
  await expect(screen).toContainText("wheel up 2 down 0 shifted 0");
  await drag(-3);
  await expect(screen).toContainText("wheel up 2 down 1 shifted 0");
});

test("reconnect a dropped terminal", async ({ page, project, api }) => {
  const worktrees = await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${project.id}/worktrees`);

  const started = await api.call<Session>("POST", `/projects/${project.id}/sessions`, {
    worktree_id: worktrees.find((w) => w.is_main)!.id,
    harness: "claude",
    terminal: true,
    prompt: "still here",
  });

  await expect.poll(async () => (await api.call<Session>("GET", `/sessions/${started.id}`)).state).toBe("idle");
  // The first connection gets dropped, as when the phone sleeps or the network changes.
  const sockets: { close: () => Promise<void> }[] = [];
  await page.routeWebSocket(/\/terminal/, (ws) => {
    ws.connectToServer();
    sockets.push(ws);
  });
  await page.goto(`/p/${project.id}/sessions/${started.id}`);
  await page.getByRole("button", { name: "Terminal" }).click();
  const screen = page.locator(".xterm-rows");
  await expect(screen).toContainText("echo: still here");
  const disconnected = page.getByText(/Disconnected from the terminal/);
  await sockets[0]!.close();
  await expect(disconnected).toBeVisible();
  await page.getByRole("button", { name: "Reconnect now" }).click();
  await expect(disconnected).toBeHidden();
  await expect(screen).toContainText("echo: still here");
  // (It may also have reconnected by itself just before the click.)
  expect(sockets.length).toBeGreaterThan(1);

  // Without a click it comes back by itself.
  const count = sockets.length;
  await sockets[count - 1]!.close();
  await expect(disconnected).toBeVisible();
  await expect(disconnected).toBeHidden({ timeout: 10_000 });
  expect(sockets.length).toBeGreaterThan(count);

  // A session stopped meanwhile offers to resume instead.
  await api.call("POST", `/sessions/${started.id}/stop`);
  await expect(page.getByRole("button", { name: "Resume" })).toBeVisible();
  await expect(disconnected).toBeHidden();
});

test("attach a picture and a file to a prompt", async ({ page, project, api, shot }) => {
  const worktrees = await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${project.id}/worktrees`);

  const started = await api.call<Session>("POST", `/projects/${project.id}/sessions`, {
    worktree_id: worktrees.find((w) => w.is_main)!.id,
    harness: "claude",
    terminal: true,
    prompt: "hello",
  });

  await expect.poll(async () => (await api.call<Session>("GET", `/sessions/${started.id}`)).state).toBe("idle");
  await page.goto(`/p/${project.id}/sessions/${started.id}`);

  await attach(page, [{ name: "screen shot.png", mimeType: "image/png", buffer: PNG }], "Photos");
  const notes = { name: "notes.txt", mimeType: "text/plain", buffer: Buffer.from("line one\n") };

  if (isPhone(page)) {
    await attach(page, [notes], "File");
  } else {
    // Desktop: pasted files are attached too.
    await page.getByLabel("Prompt", { exact: true }).evaluate((el) => {
      const data = new DataTransfer();
      data.items.add(new File(["line one\n"], "notes.txt", { type: "text/plain" }));
      el.dispatchEvent(new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }));
    });
  }

  const attachments = page.getByRole("list", { name: "Attachments" });
  await expect(attachments.getByRole("listitem")).toHaveCount(2);
  await expect(attachments).toContainText("screen shot.png");
  await expect(attachments).toContainText("notes.txt");
  await expect(attachments).toContainText("9 B");
  await page.getByLabel("Prompt", { exact: true }).fill("what is in these?");
  await shot("prompt-attachments");
  await page.getByRole("button", { name: "Send prompt" }).click();
  await expect(attachments).toHaveCount(0);

  // The picture went in as an image (pasted into Claude's input), the text
  // file as a path below the prompt.
  const log = page.getByRole("log", { name: "Conversation" });
  await expect(log).toContainText("echo: what is in these?");
  // (The prompt is shown as Markdown: the list of files as a list.)
  // The prompt's files show by name; the full path is the chip's title.
  const chip = log.getByRole("list", { name: "Attached files" }).getByRole("listitem").filter({ hasText: /^notes\.txt$/ }).first();
  await expect(chip).toHaveAttribute("title", /\/attachments\/\w+\/\w+-notes\.txt$/);
  await expect(log).toContainText("-notes.txt (1 image)");
  const image = log.getByRole("img", { name: "Image 1" });
  await expect(image).toBeVisible();
  await expect.poll(() => image.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBe(64);
  await shot("chat-image");
});

for (const browser of ["visual viewport", "VirtualKeyboard API"]) {
  test(`phone: the newest message stays in view when the keyboard opens (${browser})`, async ({ page, project, api }) => {
    test.skip(!isPhone(page), "phones only");
    const keyboardApi = browser === "VirtualKeyboard API";

    if (keyboardApi) {
      // Chromium on Android (Chrome, Brave): the keyboard overlays the page and reports its size.
      await page.addInitScript(() => {
        const keyboard = Object.assign(new EventTarget(), { overlaysContent: false, boundingRect: new DOMRect(0, 0, 0, 0) });
        Object.defineProperty(Navigator.prototype, "virtualKeyboard", { get: () => keyboard });
        // The test opens the keyboard with this event, its height as the detail.
        window.addEventListener("stithy-test-keyboard", (e) => {
          const h = e instanceof CustomEvent ? Number(e.detail) : 0;
          keyboard.boundingRect = new DOMRect(0, window.innerHeight - h, window.innerWidth, h);
          keyboard.dispatchEvent(new Event("geometrychange"));
        });
      });
    }

    const worktrees = await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${project.id}/worktrees`);

    const started = await api.call<Session>("POST", `/projects/${project.id}/sessions`, {
      worktree_id: worktrees.find((w) => w.is_main)!.id,
      harness: "claude",
      terminal: true,
      prompt: "message 1",
    });

    await expect.poll(async () => (await api.call<Session>("GET", `/sessions/${started.id}`)).state).toBe("idle");

    for (let i = 2; i <= 12; i++) {
      await api.call("POST", `/sessions/${started.id}/prompt`, { text: `message ${i}` });
    }

    await page.goto(`/p/${project.id}/sessions/${started.id}`);
    const log = page.getByRole("log", { name: "Conversation" });
    const newest = log.getByText("echo: message 12");
    await expect(newest).toBeInViewport();

    // The keyboard takes the lower half.
    const prompt = page.getByLabel("Prompt", { exact: true });
    await prompt.focus();

    if (keyboardApi) await page.evaluate(() => window.dispatchEvent(new CustomEvent("stithy-test-keyboard", { detail: 424 })));
    else await page.setViewportSize({ width: 390, height: 420 });

    // Right away, not just after the next refetch (which scrolls down too).
    const scrolledToEnd = await log.evaluate(async (el) => {
      await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));

      return el.scrollHeight - el.scrollTop - el.clientHeight < 2;
    });

    expect(scrolledToEnd).toBe(true);
    await expect(newest).toBeInViewport();
    // The prompt box sits right above the keyboard.
    const box = (await prompt.boundingBox())!;
    expect(box.y + box.height).toBeLessThanOrEqual(420);
    expect(box.y + box.height).toBeGreaterThan(300);
  });
}

test("commands in the conversation", async ({ page, project, api, shot }) => {
  const worktrees = await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${project.id}/worktrees`);

  const started = await api.call<Session>("POST", `/projects/${project.id}/sessions`, {
    worktree_id: worktrees.find((w) => w.is_main)!.id,
    harness: "claude",
    terminal: true,
    prompt: "run Count the tracked files: git ls-files | wc -l && echo 'done here'",
  });

  await expect.poll(async () => (await api.call<Session>("GET", `/sessions/${started.id}`)).state).toBe("idle");
  await api.call("POST", `/sessions/${started.id}/prompt`, { text: "run Look for a missing file: ls does-not-exist" });
  await page.goto(`/p/${project.id}/sessions/${started.id}`);
  const log = page.getByRole("log", { name: "Conversation" });

  // What it is for, then the command after a prompt sign, highlighted.
  const count = log.getByRole("group", { name: "Command: Count the tracked files" });
  await expect(count).toContainText("Count the tracked files");
  await expect(count.locator("code")).toHaveText("git ls-files | wc -l && echo 'done here'");
  await expect(count.locator("code .hljs-string")).toHaveText("'done here'");
  const failed = log.getByRole("group", { name: "Command: Look for a missing file" });
  await expect(failed).toContainText("failed");
  await shot("chat-commands");

  // Opened: the output.
  await count.locator("summary").click();
  await expect(count.locator("pre")).toContainText("done here");
  await failed.locator("summary").click();
  await expect(failed.locator("pre")).toContainText("does-not-exist");
  await shot("chat-commands-open");
});

test("file reads, writes and edits in the conversation", async ({ page, project, api, shot }) => {
  const worktrees = await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${project.id}/worktrees`);
  const main = worktrees.find((w) => w.is_main)!;

  // Read by its whole path, in the runner's checkout of the worktree.
  const started = await api.call<Session>("POST", `/projects/${project.id}/sessions`, {
    worktree_id: main.id,
    harness: "claude",
    terminal: true,
    prompt: "read greet.py",
  });

  const idle = () => expect.poll(async () => (await api.call<Session>("GET", `/sessions/${started.id}`)).state).toBe("idle");
  await idle();

  for (const text of ["edit greet.py Hello => Hi there", "write todo.md - [ ] ship it"]) {
    await api.call("POST", `/sessions/${started.id}/prompt`, { text });
    await idle();
  }

  await page.goto(`/p/${project.id}/sessions/${started.id}`);
  const log = page.getByRole("log", { name: "Conversation" });

  // The file name first, then its folder.
  const read = log.getByRole("group", { name: /^Read \/.+\/greet\.py$/ });
  await expect(read.locator("summary")).toContainText(/Read\s*greet\.py\W*\/\S+/);
  const edit = log.getByRole("group", { name: "Edit greet.py" });
  await expect(edit.locator("summary")).toContainText("+1 −1");
  const write = log.getByRole("group", { name: "Write todo.md" });
  await expect(write.locator("summary")).toContainText("+1");
  await shot("chat-files");

  // Opened: the numbered, highlighted lines read; the change; the content written.
  await read.locator("summary").click();
  const contents = read.getByRole("region", { name: /^Contents of \/.+\/greet\.py$/ });
  await expect(contents).toContainText("def greet(name):");
  await expect(contents.locator(".hljs-keyword").first()).toHaveText("def");
  await expect(contents.locator("> div").nth(1)).toContainText(/2\s*return/);
  await edit.locator("summary").click();
  const change = edit.getByRole("region", { name: "Change to greet.py" });
  await expect(change.locator("> div").nth(0)).toHaveText(/−\s*Hello/);
  await expect(change.locator("> div").nth(1)).toHaveText(/\+\s*Hi there/);
  await write.locator("summary").click();
  await expect(write.getByRole("region", { name: "Contents of todo.md" })).toContainText("- [ ] ship it");
  await shot("chat-files-open");
});

test("other tools in the conversation: MCP, tool search, todo list", async ({ page, project, api, shot }) => {
  const worktrees = await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${project.id}/worktrees`);

  const started = await api.call<Session>("POST", `/projects/${project.id}/sessions`, {
    worktree_id: worktrees.find((w) => w.is_main)!.id,
    harness: "claude",
    terminal: true,
    prompt: 'tool mcp__stithy__list_tasks {"state":"backlog","limit":5} => {"tasks":[{"number":3,"title":"Fix login"}]}',
  });

  const idle = () => expect.poll(async () => (await api.call<Session>("GET", `/sessions/${started.id}`)).state).toBe("idle");
  await idle();

  const todos = [
    { content: "Read the code", status: "completed", activeForm: "Reading the code" },
    { content: "Fix the bug", status: "in_progress", activeForm: "Fixing the bug" },
    { content: "Run the tests", status: "pending", activeForm: "Running the tests" },
  ];

  for (const text of [
    'tool ToolSearch {"query":"select:Read,Edit","max_results":2} => Found 2 tools',
    `tool TodoWrite ${JSON.stringify({ todos })} => ok`,
  ]) {
    await api.call("POST", `/sessions/${started.id}/prompt`, { text });
    await idle();
  }

  await page.goto(`/p/${project.id}/sessions/${started.id}`);
  const log = page.getByRole("log", { name: "Conversation" });

  // MCP: the server as a badge, the tool's name readable; input as fields, JSON output highlighted.
  const mcp = log.getByRole("group", { name: "Tool: list tasks" });
  await expect(mcp.locator("summary")).toContainText(/stithy\s*list tasks/);
  await mcp.locator("summary").click();
  const input = mcp.getByRole("definition");
  // (The daemon passes the input on with its keys sorted.)
  await expect(mcp.getByRole("term")).toHaveText(["limit", "state"]);
  await expect(input).toHaveText(["5", "backlog"]);
  await expect(mcp.getByLabel("Output")).toContainText('"title": "Fix login"');
  await expect(mcp.getByLabel("Output").locator(".hljs-string").first()).toBeVisible();

  const search = log.getByRole("group", { name: "Tool: Tool search" });
  await expect(search.locator("summary")).toContainText("select:Read,Edit");

  // The todo list as a checklist.
  const list = log.getByRole("group", { name: "Tool: Todo list" });
  await expect(list.locator("summary")).toContainText("1 of 3 done");
  await list.locator("summary").click();
  const items = list.getByRole("list", { name: "Todos" }).getByRole("listitem");
  await expect(items).toHaveText(["Read the code", "Fixing the bug", "Run the tests"]);
  await expect(items.nth(0).getByLabel("done")).toBeVisible();
  await shot("chat-tools");
});

test("Markdown in the conversation: prompts, Stithy's tools, and a preview while typing", async ({ page, project, api, shot }) => {
  const worktrees = await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${project.id}/worktrees`);

  const started = await api.call<Session>("POST", `/projects/${project.id}/sessions`, {
    worktree_id: worktrees.find((w) => w.is_main)!.id,
    harness: "claude",
    terminal: true,
    prompt: "Review the **changes**:\n\n- the `div` function\n- its tests",
  });

  const idle = () => expect.poll(async () => (await api.call<Session>("GET", `/sessions/${started.id}`)).state).toBe("idle");
  await idle();
  const review = { button: "request_changes", input: "Two problems:\n\n1. **Division by zero** isn't handled\n2. No tests" };
  await api.call("POST", `/sessions/${started.id}/prompt`, { text: `tool mcp__stithy__press_task_button ${JSON.stringify(review)} => ok` });
  await idle();
  await page.goto(`/p/${project.id}/sessions/${started.id}`);
  const log = page.getByRole("log", { name: "Conversation" });

  // The prompt as Markdown.
  await expect(log.locator("strong", { hasText: "changes" }).first()).toBeVisible();
  await expect(log.locator("li code", { hasText: "div" }).first()).toBeVisible();
  // A review handed to Stithy's tool: its text as Markdown too, short values as they are.
  const tool = log.getByRole("group", { name: "Tool: press task button" });
  await tool.locator("summary").click();
  await expect(tool.locator("ol strong", { hasText: "Division by zero" })).toBeVisible();
  await expect(tool.getByRole("definition").first()).toHaveText("request_changes");

  // Typing: Preview shows what the agent will get; Write goes back to the text.
  const box = page.getByLabel("Prompt", { exact: true });
  await box.fill("## Next\n\nAdd **tests**");
  await page.getByRole("button", { name: "Preview" }).click();
  const preview = page.getByRole("region", { name: "Preview" });
  await expect(preview.getByRole("heading", { name: "Next" })).toBeVisible();
  await expect(preview.locator("strong", { hasText: "tests" })).toBeVisible();
  await shot("chat-markdown");
  await page.getByRole("button", { name: "Back to writing" }).click();
  await expect(box).toHaveValue("## Next\n\nAdd **tests**");
});

test("switch the agent's mode, start in one, and change it from a workflow", async ({ page, project, api, shot }) => {
  const worktrees = await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${project.id}/worktrees`);
  const main = worktrees.find((w) => w.is_main)!.id;

  const started = await api.call<Session>("POST", `/projects/${project.id}/sessions`, {
    worktree_id: main,
    harness: "claude",
    terminal: true,
    prompt: "hello",
  });

  const mode = async (id: string) => (await api.call<Session & { permission_mode: string | null }>("GET", `/sessions/${id}`)).permission_mode;
  await expect.poll(async () => (await api.call<Session>("GET", `/sessions/${started.id}`)).state).toBe("idle");
  await page.goto(`/p/${project.id}/sessions/${started.id}`);

  // The agent's hooks report its mode; the chip below the prompt shows it.
  const chip = page.getByRole("button", { name: /^Mode:/ });
  await expect(chip).toHaveText("Mode: Manual");
  await chip.click();
  const menu = page.getByRole("menu", { name: "Mode" });
  await expect(menu.getByRole("menuitemradio")).toHaveText([/Manual/, /Accept edits/, /Plan/, /Auto/]);
  await expect(menu.getByRole("menuitemradio", { name: /Manual/ })).toHaveAttribute("aria-checked", "true");
  await shot("mode-picker");

  if (isPhone(page)) {
    // Tapping the dimmed page above the sheet closes it.
    await page.touchscreen.tap(195, 120);
    await expect(menu).toBeHidden();
    await expect(chip).toHaveText("Mode: Manual");
    await chip.click();
  }

  // Switched with Shift+Tab in the terminal, as a user would.
  await menu.getByRole("menuitemradio", { name: /Plan/ }).click();
  await expect(chip).toHaveText("Mode: Plan");
  expect(await mode(started.id)).toBe("plan");
  await page.getByRole("button", { name: "Terminal" }).click();
  await expect(page.locator(".xterm-rows")).toContainText("plan mode on");

  // Started in a mode.
  const auto = await api.call<Session>("POST", `/projects/${project.id}/sessions`, {
    worktree_id: main,
    harness: "claude",
    terminal: true,
    prompt: "hello",
    permission_mode: "auto",
  });

  expect(await mode(auto.id)).toBe("auto");

  // A workflow button that switches the task's agent.
  await api.call("PUT", `/projects/${project.id}/workflow`, {
    name: "Modes",
    states: [{ id: "todo", name: "To do" }],
    initial: "todo",
    free_moves: true,
    nodes: [
      { id: "build", state: "todo", label: "Build it", x: 0, y: 0, type: "button", by: "people" },
      { id: "build_1", state: "todo", x: 240, y: 0, type: "set_mode", mode: "acceptEdits" },
    ],
    edges: [{ from: "build", to: "build_1" }],
  });
  const task = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Mode task" });
  const agent = await api.call<Session>("POST", `/tasks/${task.id}/sessions`, { harness: "claude", terminal: true, worktree_id: main, prompt: "hi" });
  await expect.poll(async () => (await api.call<Session>("GET", `/sessions/${agent.id}`)).state).toBe("idle");
  await api.call("POST", `/tasks/${task.id}/buttons/build`, {});
  await expect.poll(() => mode(agent.id)).toBe("acceptEdits");
});

test("start a session with a picture", async ({ page, project }) => {
  await page.goto(`/p/${project.id}/sessions`);
  await page.getByRole("button", { name: "New session" }).first().click();
  const dialog = page.getByRole("dialog", { name: "New session" });
  await dialog.getByLabel("Prompt (optional)").fill("look at this");
  await attach(page, [{ name: "shot.png", mimeType: "image/png", buffer: PNG }], "Camera");
  await expect(dialog.getByRole("list", { name: "Attachments" })).toContainText("5 KB");
  await dialog.getByRole("button", { name: "Start session" }).click();
  await expect(page).toHaveURL(/\/sessions\/[^/]+$/);
  // The first prompt names the file; the harness reads it.
  await expect(page.getByRole("log", { name: "Conversation" })).toContainText(/look at this\s*Attached files:\s*\/\S+-shot\.png/);
});

test("answer a permission prompt from the agent list", async ({ page, project, api }) => {
  const worktrees = await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${project.id}/worktrees`);

  const started = await api.call<Session>("POST", `/projects/${project.id}/sessions`, {
    worktree_id: worktrees[0]!.id,
    harness: "claude",
    terminal: true,
    title: "Asks first",
  });

  await expect.poll(async () => (await api.call<Session>("GET", `/sessions/${started.id}`)).state).toBe("idle");

  // The fake harness takes Enter as "yes" and Escape as "no"; either ends the turn.
  for (const reply of ["Allow once", "Deny"]) {
    await api.call("POST", `/sessions/${started.id}/prompt`, { text: "ask npm install sharp" });
    await expect.poll(async () => (await api.call<Session>("GET", `/sessions/${started.id}`)).state).toBe("waiting");

    await page.goto(`/p/${project.id}/board`);
    await page.getByRole("button", { name: /^Agents:/ }).first().click();
    // Other tests' agents may wait too: pick this project's.
    const row = page.getByRole("dialog", { name: "Agents" }).getByRole("listitem").filter({ hasText: project.name });
    await expect(row.getByText(/Permission: Bash: npm install sharp/)).toBeVisible();
    await row.getByRole("button", { name: reply }).click();
    await expect.poll(async () => (await api.call<Session>("GET", `/sessions/${started.id}`)).state).toBe("idle");
    await expect(row).toHaveCount(0);
  }
});

test("an agent that shows no sign of progress is marked as quiet", async ({ page, project, api }) => {
  const worktrees = await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${project.id}/worktrees`);

  // Reports one step, then nothing more while it "works".
  const started = await api.call<Session>("POST", `/projects/${project.id}/sessions`, {
    worktree_id: worktrees.find((w) => w.is_main)!.id,
    harness: "claude",
    terminal: true,
    prompt: "work Bash sleep 600",
  });

  const get = () => api.call<Session & { quiet_since: number | null; activity: string | null }>("GET", `/sessions/${started.id}`);
  await expect.poll(async () => (await get()).state).toBe("working");
  await page.goto(`/p/${project.id}/sessions/${started.id}`);
  const banner = page.getByRole("status").filter({ hasText: "No sign of progress" });
  await expect(banner).toBeHidden();

  // The e2e daemon marks it after 20 s (STITHY_QUIET_AFTER_SECS).
  await expect.poll(async () => (await get()).quiet_since, { timeout: 45_000 }).not.toBeNull();
  await expect(banner).toContainText("No sign of progress for 1 min. It may be stuck, or running something long and quiet (Bash: sleep 600).");
  expect((await get()).state).toBe("working");

  // The next sign of progress clears it.
  await api.call("POST", `/sessions/${started.id}/prompt`, { text: "work Edit src/a.rs" });
  await expect.poll(async () => (await get()).quiet_since).toBeNull();
  await expect(banner).toBeHidden();
});

test("the chat shows context use and the plan's limits", async ({ page, project, api, shot }) => {
  // The user's own status line (here from a profile) still shows in Claude Code.
  const profile = await api.call<{ id: string; name: string }>("POST", "/profiles", {
    name: `Status ${Date.now()}`,
    harness: "claude",
    terminal: true,
    model: null,
    permission_mode: null,
    thinking: null,
    settings: { statusLine: { type: "command", command: "echo my own status" } },
    args: [],
  });

  const worktrees = await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${project.id}/worktrees`);

  const started = await api.call<Session>("POST", `/projects/${project.id}/sessions`, {
    worktree_id: worktrees.find((w) => w.is_main)!.id,
    harness: "claude",
    terminal: true,
    profile_id: profile.id,
    prompt: "hello",
  });

  await expect.poll(async () => (await api.call<{ usage: unknown }>("GET", `/sessions/${started.id}`)).usage).not.toBeNull();
  await page.goto(`/p/${project.id}/sessions/${started.id}`);

  // The fake Claude Code reports 46k of 200k tokens, 34.5% of the session limit and 12% of the week.
  const usage = page.getByRole("list", { name: "Usage" });
  await expect(usage.getByRole("listitem")).toHaveText([/^Context\s*23%/, /^Session\s*35%/, /^Week\s*12%/]);
  await expect(usage.getByRole("listitem").nth(1)).toHaveAttribute("title", /Session limit: 35% used, resets/);
  await shot("chat-usage");
  // What they mean, where there are no tooltips (a phone) too.
  await page.getByRole("button", { name: "What these numbers say" }).click();
  const meaning = page.getByRole("dialog", { name: "What these numbers say" });
  await expect(meaning).toContainText("five-hour limit");
  await expect(meaning).toContainText("Session limit: 35% used, resets");
  await shot("usage-explained");
  await page.keyboard.press("Escape");
  await expect(meaning).toBeHidden();

  // Each turn updates it.
  await api.call("POST", `/sessions/${started.id}/prompt`, { text: "more" });
  await expect(usage.getByRole("listitem").first()).toHaveText(/^Context\s*24%/);

  await page.getByRole("button", { name: "Terminal" }).click();
  await expect(page.locator(".xterm-rows")).toContainText("my own status");
  await api.call("DELETE", `/profiles/${profile.id}`).catch(() => {});
});

test("an agent that dies shows its exit code and last output", async ({ page, project, api, shot }) => {
  const worktrees = await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${project.id}/worktrees`);

  const started = await api.call<Session>("POST", `/projects/${project.id}/sessions`, {
    worktree_id: worktrees.find((w) => w.is_main)!.id,
    harness: "claude",
    terminal: true,
    prompt: "hello",
  });

  await expect.poll(async () => (await api.call<Session>("GET", `/sessions/${started.id}`)).state).toBe("idle");
  await api.call("POST", `/sessions/${started.id}/prompt`, { text: "crash" });
  await page.goto(`/p/${project.id}/sessions/${started.id}`);

  // The daemon reads the ended agent's screen within a few seconds.
  const notice = page.getByRole("status").filter({ hasText: "exit code" });
  await expect(notice).toContainText("The agent stopped with exit code 3", { timeout: 30_000 });
  await expect(notice.locator("pre")).toContainText("Error: the fake agent crashed");
  await expect(page.getByText("This session has exited.")).toBeVisible();
  await shot("session-exit-code");
});

test("starting an agent on a task in the first column offers to move it on", async ({ page, project, api }) => {
  test.skip(isPhone(page), "the task's side panel is the wide layout");
  const task = await api.call<{ id: string; state: string }>("POST", `/projects/${project.id}/tasks`, { title: "Begin here" });
  expect(task.state).toBe("backlog");
  await page.goto(`/p/${project.id}/tasks/${task.id}`);
  await page.getByRole("button", { name: "+ New" }).click();
  const dialog = page.getByRole("dialog", { name: "Start a session for this task" });
  const moveOn = dialog.getByRole("checkbox", { name: "Move the task to In progress too" });
  await expect(moveOn).toBeChecked();
  await dialog.getByRole("button", { name: "Start session" }).click();
  await expect(page).toHaveURL(/\/sessions\//);
  await expect.poll(async () => (await api.call<{ state: string }>("GET", `/tasks/${task.id}`)).state).toBe("in_progress");
});

test("on a phone, a tap on the dimmed page closes the agents sheet", async ({ page, project }) => {
  test.skip(!isPhone(page), "a sheet only on phones");
  await page.goto(`/p/${project.id}/board`);
  await page.getByRole("button", { name: /^Agents:/ }).first().click();
  const sheet = page.getByRole("dialog", { name: "Agents" });
  await expect(sheet).toBeVisible();
  // Above the sheet, on the dimmed page.
  await page.getByTestId("agents-backdrop").click({ position: { x: 195, y: 60 } });
  await expect(sheet).toHaveCount(0);
});

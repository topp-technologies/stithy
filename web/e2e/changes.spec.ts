import { writeFileSync } from "node:fs";
import { join } from "node:path";

import { choose, expect, isPhone, test } from "./fixtures";
import { git } from "./repos";

test("review shows the diff of a file changed in the worktree", async ({ page, project, shot }) => {
  writeFileSync(
    join(project.path, "greet.py"),
    'def greet(name):\n    return f"Hello, {name}!"\n\n\ndef farewell(name):\n    return f"Goodbye, {name}!"\n',
  );

  await page.goto(`/p/${project.id}/code`);
  // The project's own checkout: only its uncommitted work.
  await expect(page.getByRole("group", { name: "Compare" })).toHaveCount(0);
  const files = page.getByRole("navigation", { name: "Changed files" });
  await expect(files.getByRole("button", { name: /greet\.py/ })).toBeVisible();
  await expect(page.getByText("+4", { exact: true }).first()).toBeVisible();

  if (isPhone(page)) {
    // The list alone says what to do with it.
    await expect(files.getByText("Pick a file to see its changes, then a line number to comment on it.")).toBeVisible();
    await files.getByRole("button", { name: /greet\.py/ }).click();
    await expect(page.getByRole("button", { name: "Back to the files" })).toBeVisible();
  } else await expect(files.getByText("Pick a line number to comment on it.")).toBeVisible();

  await expect(page.getByText('return f"Goodbye, {name}!"')).toBeVisible();
  await shot("review-diff");
});

test("split diff on desktop, previous and next file on phones", async ({ page, project }) => {
  writeFileSync(join(project.path, "a.txt"), "one\n");
  writeFileSync(join(project.path, "b.txt"), "two\n");
  await page.goto(`/p/${project.id}/code`);
  // The project's own checkout: only its uncommitted work.
  await expect(page.getByRole("group", { name: "Compare" })).toHaveCount(0);
  const files = page.getByRole("navigation", { name: "Changed files" });

  if (isPhone(page)) {
    await files.getByRole("button", { name: /a\.txt/ }).click();
    await expect(page.getByText("1 of 2 files")).toBeVisible();
    await page.getByRole("button", { name: "Next file" }).click();
    await expect(page.getByText("2 of 2 files")).toBeVisible();
    await expect(page.getByRole("button", { name: "Next file" })).toBeDisabled();

    return;
  }

  await files.getByRole("button", { name: /a\.txt/ }).click();
  await page.getByRole("button", { name: "Split", exact: true }).click();
  await expect(page.getByRole("button", { name: "Split", exact: true })).toHaveAttribute("aria-pressed", "true");
  // Removals and additions sit side by side: four cells per row.
  await expect(page.locator("tbody tr.group").first().locator("td")).toHaveCount(4);
  await page.reload();
  await expect(page.getByRole("button", { name: "Split", exact: true })).toHaveAttribute("aria-pressed", "true");
});

test("expand context, comment on a range of lines, ask an agent", async ({ page, project, api }) => {
  const lines = Array.from({ length: 60 }, (_, i) => `value_${i + 1} = ${i + 1}`);
  writeFileSync(join(project.path, "big.py"), `${lines.join("\n")}\n`);
  git(project.path, "add", "-A");
  git(project.path, "commit", "-q", "-m", "Add big.py");
  lines[29] = "value_30 = 300";
  writeFileSync(join(project.path, "big.py"), `${lines.join("\n")}\n`);

  await page.goto(`/p/${project.id}/code`);
  // The project's own checkout: only its uncommitted work.
  await expect(page.getByRole("group", { name: "Compare" })).toHaveCount(0);
  await page.getByRole("navigation", { name: "Changed files" }).getByRole("button", { name: /big\.py/ }).click();
  await expect(page.getByText("value_30 = 300")).toBeVisible();

  // The 26 lines above the change are hidden; show the 20 closest to it.
  await expect(page.getByText("value_20 = 20", { exact: true })).toHaveCount(0);
  await page.getByRole("button", { name: "Show 20 more lines above" }).click();
  await expect(page.getByText("value_20 = 20", { exact: true })).toBeVisible();
  await expect(page.getByText("value_6 = 6", { exact: true })).toHaveCount(0);

  // Select lines 28–31 by their numbers: shift-click with a mouse, a second tap on phones.
  if (isPhone(page)) {
    await page.getByRole("button", { name: "Select line 28" }).tap();
    await page.getByRole("button", { name: "Select line 31" }).tap();
  } else {
    await page.getByRole("button", { name: "Select line 28" }).click();
    await page.getByRole("button", { name: "Select line 31" }).click({ modifiers: ["Shift"] });
  }

  await expect(page.getByText("Lines 28–31", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Comment", exact: true }).click();
  await page.getByRole("textbox", { name: "Comment" }).fill("Make these a list.");
  await page.getByRole("button", { name: "Add comment" }).click();
  await expect(page.getByText("Make these a list.")).toBeVisible();
  const worktrees = await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${project.id}/worktrees`);
  const main = worktrees.find((w) => w.is_main)!.id;

  // The comment shows before its save is answered: wait for it there.
  await expect
    .poll(() => api.call<{ line: number; end_line: number | null; line_text: string }[]>("GET", `/projects/${project.id}/worktrees/${main}/comments`))
    .toMatchObject([{ line: 28, end_line: 31, line_text: "value_28 = 28\nvalue_29 = 29\nvalue_30 = 300\nvalue_31 = 31" }]);

  // Ask a new agent about one line.
  await page.getByRole("button", { name: "Select line 30" }).click();
  await page.getByRole("button", { name: "Ask an agent" }).click();
  await choose(page.getByRole("combobox", { name: "Ask" }), "New Claude Code session");
  await page.getByRole("textbox", { name: "Question" }).fill("Why 300?");
  await page.getByRole("button", { name: "Ask", exact: true }).click();
  // The answer shows up right there, and a follow-up goes to the same agent.
  const answer = page.getByRole("log", { name: "Agent's answer" });
  // The fake agent echoes the prompt: the place, the code and the question.
  await expect(answer).toContainText("echo: Question about big.py, line 30:");
  await expect(answer).toContainText("Why 300?");
  await page.getByRole("textbox", { name: "Follow-up" }).fill("and 301?");
  await page.getByRole("button", { name: "Send", exact: true }).click();
  await expect(answer).toContainText("echo: and 301?");
  const { sessions } = await api.call<{ sessions: { title: string }[] }>("GET", `/projects/${project.id}/sessions`);
  expect(sessions.map((s) => s.title)).toContain("Question about big.py");
});

test("drag over line numbers to select a range in the file viewer", async ({ page, project }) => {
  test.skip(isPhone(page), "dragging is for mice; phones tap twice");
  const lines = Array.from({ length: 12 }, (_, i) => `row_${i + 1} = ${i + 1}`);
  writeFileSync(join(project.path, "rows.py"), `${lines.join("\n")}\n`);
  await page.goto(`/p/${project.id}/code?view=files&path=rows.py`);
  const from = await page.getByRole("button", { name: "Select line 3", exact: true }).boundingBox();
  const to = await page.getByRole("button", { name: "Select line 6", exact: true }).boundingBox();
  await page.mouse.move(from!.x + from!.width / 2, from!.y + from!.height / 2);
  await page.mouse.down();
  await page.mouse.move(to!.x + to!.width / 2, to!.y + to!.height / 2, { steps: 6 });
  await page.mouse.up();
  await expect(page.getByText("Lines 3–6", { exact: true })).toBeVisible();
});

test("a comment follows its code, and turns outdated when that code changes", async ({ page, project, api, shot }) => {
  const file = join(project.path, "calc.py");
  writeFileSync(file, "def div(a, b):\n    return a / b\n");
  const worktrees = await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${project.id}/worktrees`);
  const comments = `/projects/${project.id}/worktrees/${worktrees.find((w) => w.is_main)!.id}/comments`;
  await api.call("POST", comments, { path: "calc.py", side: "new", line: 2, line_text: "    return a / b", body: "Handle b == 0" });

  type Comment = { line: number; code_changed_at: number | null };

  const comment = async () => (await api.call<Comment[]>("GET", comments))[0]!;

  // Lines added above: the comment moves with its line.
  writeFileSync(file, "# Arithmetic\n\ndef div(a, b):\n    return a / b\n");
  await expect.poll(async () => (await comment()).line, { timeout: 10_000 }).toBe(4);
  await page.goto(`/p/${project.id}/code`);
  // The project's own checkout: only its uncommitted work.
  await expect(page.getByRole("group", { name: "Compare" })).toHaveCount(0);

  if (isPhone(page)) await page.getByRole("navigation", { name: "Changed files" }).getByRole("button", { name: /calc\.py/ }).click();
  await expect(page.getByText("Handle b == 0")).toBeVisible();
  await expect(page.getByText("Outdated: the code changed since")).toHaveCount(0);

  // The line itself changes: the comment keeps the code it was about.
  writeFileSync(file, "# Arithmetic\n\ndef div(a, b):\n    return a / b if b else 0\n");
  await expect.poll(async () => (await comment()).code_changed_at, { timeout: 10_000 }).not.toBeNull();
  await expect(page.getByText("Outdated: the code changed since")).toBeVisible();
  await expect(page.getByText(/on code that changed since/)).toBeVisible();
  await shot("comment-outdated");

  // Changed back: it is current again.
  writeFileSync(file, "# Arithmetic\n\ndef div(a, b):\n    return a / b\n");
  await expect.poll(async () => (await comment()).code_changed_at, { timeout: 10_000 }).toBeNull();
});

test("a sent comment is a thread: you reply, resolve and reopen it", async ({ page, project, api, shot }) => {
  writeFileSync(join(project.path, "calc.py"), "def div(a, b):\n    return a / b\n");
  const worktree = (await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${project.id}/worktrees`)).find((w) => w.is_main)!.id;
  const comments = `/projects/${project.id}/worktrees/${worktree}/comments`;
  await api.call("POST", comments, { path: "calc.py", side: "new", line: 2, line_text: "    return a / b", body: "Handle b == 0" });
  // Sent to an agent: from then on it is a thread.
  const session = await api.call<{ id: string }>("POST", `/projects/${project.id}/sessions`, { worktree_id: worktree, harness: "claude", prompt: "hi" });
  await expect.poll(async () => (await api.call<{ state: string }>("GET", `/sessions/${session.id}`)).state).toBe("idle");
  await api.call("POST", `${comments}/send`, { session_id: session.id });

  await page.goto(`/p/${project.id}/code`);

  if (isPhone(page)) await page.getByRole("navigation", { name: "Changed files" }).getByRole("button", { name: /calc\.py/ }).click();
  await expect(page.getByText("Handle b == 0")).toBeVisible();
  await expect(page.getByText("1 open thread")).toBeVisible();
  await expect(page.getByText("· Open", { exact: true })).toBeVisible();

  await page.getByRole("button", { name: "Reply", exact: true }).click();
  await page.getByRole("textbox", { name: "Reply" }).fill("On second thought, raise ValueError.");
  await page.getByRole("button", { name: "Reply", exact: true }).click();
  const replies = page.getByRole("list", { name: "Replies" });
  await expect(replies).toContainText("You");
  await expect(replies).toContainText("On second thought, raise ValueError.");
  await shot("comment-thread");

  // Resolved: folded to its first line, nothing open any more.
  await page.getByRole("button", { name: "Resolve" }).click();
  await expect(page.getByText("· Resolved by you")).toBeVisible();
  await expect(replies).toHaveCount(0);
  await expect(page.getByText("1 open thread")).toHaveCount(0);
  const [resolved] = await api.call<{ resolved_at: number | null }[]>("GET", comments);
  expect(resolved!.resolved_at).not.toBeNull();

  // Unfolded and opened again.
  await page.getByRole("button", { name: "Show" }).click();
  await expect(replies).toBeVisible();
  await page.getByRole("button", { name: "Reopen" }).click();
  await expect(page.getByText("· Open", { exact: true })).toBeVisible();
  await expect(page.getByText("1 open thread")).toBeVisible();
});

test("the Code tab: worktrees in the picker, Changes and Files of the chosen one", async ({ page, project, api, shot }) => {
  await page.goto(`/p/${project.id}/code`);
  await page.getByRole("button", { name: "Worktrees" }).click();
  await page.getByRole("menuitem", { name: "New worktree" }).click();
  const dialog = page.getByRole("dialog", { name: "New worktree" });
  await dialog.getByLabel("Name").fill("ws-code");
  await dialog.getByRole("button", { name: "Create worktree" }).click();
  await expect(dialog).toBeHidden();

  const worktrees = await api.call<{ id: string; name: string; path: string; branch: string | null }[]>("GET", `/projects/${project.id}/worktrees`);
  const made = worktrees.find((w) => w.name === "ws-code")!;

  // The new worktree is the one shown.
  await expect(page).toHaveURL(new RegExp(`worktree=${made.id}`));
  writeFileSync(join(made.path, "notes.md"), "# Notes\n");
  writeFileSync(join(made.path, "config.toml"), "[server]\nport = 8080\n");
  writeFileSync(join(made.path, "long.py"), Array.from({ length: 80 }, (_, i) => `line_${i + 1} = ${i + 1}`).join("\n"));

  // Files: the new file is marked; its diff is one click away.
  await page.getByRole("tab", { name: "Files" }).click();
  await page.getByRole("navigation", { name: "Files" }).getByRole("button", { name: /notes\.md/ }).click();
  await expect(page.getByText("# Notes")).toBeVisible();
  // Highlighted, in a colour that stands out from the plain text.
  const heading = page.locator("pre.hljs .hljs-section").first();
  await expect(heading).toHaveText("# Notes");
  const colours = await heading.evaluate((e) => [getComputedStyle(e).color, getComputedStyle(e.closest("pre")!).color]);
  expect(colours[0]).not.toBe(colours[1]);
  await shot("code-files");

  // A TOML file is called so, though coloured as INI (on a phone, back to the list first).
  const pick = async (name: RegExp) => {
    if (isPhone(page)) await page.getByRole("button", { name: "Back to the files" }).click();
    await page.getByRole("navigation", { name: "Files" }).getByRole("button", { name }).click();
  };

  await pick(/config\.toml/);
  await expect(page.getByText(/· toml$/)).toBeVisible();

  // A line picked: what to do with it sits at the foot of the view, the lines under it stay in sight.
  await pick(/long\.py/);
  await page.getByRole("button", { name: "Select line 2", exact: true }).click();
  await expect(page.getByRole("button", { name: "Ask an agent" })).toBeVisible();
  // Line 3's row, just right of its number: the code, not the bar.
  const row = (await page.getByRole("button", { name: "Select line 3", exact: true }).boundingBox())!;
  const code = (await page.locator("pre").filter({ visible: true }).first().boundingBox())!;
  const covered = await page.evaluate(([x, y]) => !document.elementFromPoint(x!, y!)?.closest("pre"), [code.x + 4, row.y + row.height / 2]);
  expect(covered).toBe(false);

  await pick(/notes\.md/);
  await page.getByRole("button", { name: "Show diff" }).click();
  await expect(page.getByRole("tab", { name: "Changes" })).toHaveAttribute("aria-selected", "true");
  await page.getByRole("button", { name: "Uncommitted", exact: true }).click();
  await expect(page.getByRole("navigation", { name: "Changed files" }).getByRole("button", { name: /notes\.md/ })).toBeVisible();

  // Removing it from the picker's menu; it had changes, so it asks first.
  await page.getByRole("button", { name: "Worktrees" }).click();
  await page.getByRole("menuitem", { name: "Remove ws-code" }).click();
  // Its branch goes too when asked: the box isn't ticked by itself.
  const removing = page.getByRole("dialog", { name: /Remove worktree ws-code and its uncommitted changes/ });
  const box = removing.getByRole("checkbox", { name: `Delete the branch ${made.branch} too` });
  await expect(box).not.toBeChecked();
  await box.check();
  await removing.getByRole("button", { name: "Remove" }).click();
  await expect.poll(async () => (await api.call<{ name: string }[]>("GET", `/projects/${project.id}/worktrees`)).map((w) => w.name)).not.toContain("ws-code");
  expect(git(project.path, "branch", "--list", made.branch!).trim()).toBe("");
  await expect(page).not.toHaveURL(/worktree=/);
});

test("drafts go out with one button that names how many, to the agent picked beside it", async ({ page, project, api, shot }) => {
  writeFileSync(join(project.path, "calc.py"), "def div(a, b):\n    return a / b\n");
  const worktree = (await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${project.id}/worktrees`)).find((w) => w.is_main)!.id;
  const comments = `/projects/${project.id}/worktrees/${worktree}/comments`;

  await api.call("POST", comments, { path: "calc.py", side: "new", line: 1, line_text: "def div(a, b):", body: "Add types" });
  await api.call("POST", comments, { path: "calc.py", side: "new", line: 2, line_text: "    return a / b", body: "Handle b == 0" });

  const start = async () => {
    const s = await api.call<{ id: string; number: number }>("POST", `/projects/${project.id}/sessions`, { worktree_id: worktree, harness: "claude", prompt: "hi" });
    await expect.poll(async () => (await api.call<{ state: string }>("GET", `/sessions/${s.id}`)).state).toBe("idle");

    return s;
  };

  await start();
  const second = await start();

  await page.goto(`/p/${project.id}/code`);
  const send = page.getByRole("button", { name: "Send 2 comments", exact: true });
  await expect(send).toBeVisible();

  // The agent it goes to, by number; the list has their titles.
  const to = page.getByRole("combobox", { name: "Send to" });
  await to.click();
  await page.getByRole("listbox").getByRole("option", { name: new RegExp(`^#${second.number} `) }).click();
  await expect(to).toHaveText(`#${second.number}`);
  await expect(send).toHaveAttribute("title", new RegExp(`^To #${second.number} `));

  // Side by side with the count of files, not a line of its own.
  const [a, b] = [await page.getByText(/^1 file/).boundingBox(), await send.boundingBox()];

  if (!isPhone(page)) expect(Math.abs(a!.y + a!.height / 2 - (b!.y + b!.height / 2))).toBeLessThan(4);
  await shot("send-comments");

  await send.click();
  await expect(send).toHaveCount(0);
  await expect(page.getByText("2 open threads")).toBeVisible();
});

test("the lines a comment is on are marked, and tinted while pointing at it", async ({ page, project, api, shot }) => {
  writeFileSync(join(project.path, "calc.py"), "def div(a, b):\n    return a / b\n\nprint(div(4, 2))\n");
  const worktree = (await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${project.id}/worktrees`)).find((w) => w.is_main)!.id;

  await api.call("POST", `/projects/${project.id}/worktrees/${worktree}/comments`, {
    path: "calc.py",
    side: "new",
    line: 1,
    end_line: 2,
    line_text: "def div(a, b):\n    return a / b",
    body: "Handle b == 0",
  });
  await page.goto(`/p/${project.id}/code`);

  if (isPhone(page)) await page.getByRole("navigation", { name: "Changed files" }).getByRole("button", { name: /calc\.py/ }).click();
  await expect(page.getByText("Handle b == 0")).toBeVisible();
  // Lines 1 and 2, not 3 and 4.
  const marked = page.locator("tr[data-commented]");
  await expect(marked).toHaveCount(2);
  await expect(marked.first()).toContainText("def div");

  if (!isPhone(page)) {
    await page.getByText("Handle b == 0").hover();
    await expect(page.locator('tr[data-commented="hot"]')).toHaveCount(2);
  }

  await shot("comment-lines");
});

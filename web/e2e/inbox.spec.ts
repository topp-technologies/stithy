import { expect, isPhone, test } from "./fixtures";

// What Stithy tells a person is in the app too (the bell; on a phone under
// More), whether or not push or email told them: each leads to its task.

type Inbox = { items: { key: string; title: string; body: string; url: string; read: boolean }[]; unread: number };

test("a step that waits for you is in the notifications, and opens its task", async ({ page, project, api, shot }) => {
  await api.call("PUT", `/projects/${project.id}/workflow`, await api.compose("plan", "review"));
  const title = `Told in the app ${isPhone(page) ? "phone" : "desktop"}`;
  const task = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title });
  await api.call("POST", `/tasks/${task.id}/buttons/start`, {});
  await expect.poll(async () => (await api.call<{ state: string }>("GET", `/tasks/${task.id}`)).state, { timeout: 20_000 }).toBe("plan_review");
  const mine = (inbox: Inbox) => inbox.items.find((i) => i.title.includes("waits for you") && i.body.includes(title));
  await expect.poll(async () => mine(await api.call<Inbox>("GET", "/inbox"))?.read, { timeout: 10_000 }).toBe(false);

  await page.goto(`/p/${project.id}/board`);

  if (isPhone(page)) {
    await page.getByRole("button", { name: /^More/ }).click();
    await page.getByRole("dialog", { name: "More" }).getByRole("button", { name: /Notifications/ }).click();
  } else {
    await page.getByRole("button", { name: /^Notifications/ }).click();
  }

  const list = page.getByRole("dialog", { name: "Notifications" });
  const item = list.getByRole("button", { name: new RegExp(`waits for you.*${title}`) });
  await expect(item).toContainText("(unread)");
  await shot("inbox");

  // It leads to the task, and counts as read.
  await item.click();
  await expect(page).toHaveURL(new RegExp(`/tasks/${task.id}`));
  await expect(list).toBeHidden();
  await expect.poll(async () => mine(await api.call<Inbox>("GET", "/inbox"))?.read).toBe(true);
});

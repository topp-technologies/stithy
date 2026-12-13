import assert from "node:assert/strict";
import { test } from "node:test";

import { addItem, countLabel, remaining, remove, toggle } from "../todo.js";

test("adds items and ignores empty ones", () => {
  const items = addItem(addItem([], "Buy milk"), "   ");
  assert.equal(items.length, 1);
  assert.equal(items[0].text, "Buy milk");
});

test("toggles and removes items", () => {
  let items = addItem([], "Water the plants");
  items = toggle(items, items[0].id);
  assert.equal(items[0].done, true);
  assert.deepEqual(remove(items, items[0].id), []);
});

test("counts only the items still to do", () => {
  let items = addItem(addItem([], "Write tests"), "Fix the counter");
  items = toggle(items, items[0].id);
  assert.equal(remaining(items), 1);
});

test("labels the count", () => {
  assert.equal(countLabel(1), "1 item left");
  assert.equal(countLabel(3), "3 items left");
});

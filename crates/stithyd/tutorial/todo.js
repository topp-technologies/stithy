// The to-do list's logic, kept apart from the page so that it can be tested
// (`node --test`). Items are { id, text, done }; every function returns a new list.

export function addItem(items, text) {
  const trimmed = text.trim();
  if (!trimmed) return items;
  return [...items, { id: crypto.randomUUID(), text: trimmed, done: false }];
}

export function toggle(items, id) {
  return items.map((item) => (item.id === id ? { ...item, done: !item.done } : item));
}

export function remove(items, id) {
  return items.filter((item) => item.id !== id);
}

/** How many items are still to do. */
export function remaining(items) {
  return items.length;
}

export function countLabel(n) {
  return n === 1 ? "1 item left" : `${n} items left`;
}

// The page: shows the list, saves it in the browser, and wires up the form.
import { addItem, countLabel, remaining, remove, toggle } from "./todo.js";

const list = document.getElementById("list");
const count = document.getElementById("count");
let items = JSON.parse(localStorage.getItem("todo") ?? "[]");

function render() {
  localStorage.setItem("todo", JSON.stringify(items));
  list.replaceChildren(
    ...items.map((item) => {
      const li = document.createElement("li");
      li.className = item.done ? "done" : "";
      const box = document.createElement("input");
      box.type = "checkbox";
      box.checked = item.done;
      box.addEventListener("change", () => update(toggle(items, item.id)));
      const text = document.createElement("span");
      text.textContent = item.text;
      const del = document.createElement("button");
      del.textContent = "×";
      del.title = "Delete";
      del.addEventListener("click", () => update(remove(items, item.id)));
      li.append(box, text, del);
      return li;
    }),
  );
  count.textContent = countLabel(remaining(items));
}

function update(next) {
  items = next;
  render();
}

document.getElementById("new").addEventListener("submit", (event) => {
  event.preventDefault();
  const input = document.getElementById("text");
  update(addItem(items, input.value));
  input.value = "";
});

render();

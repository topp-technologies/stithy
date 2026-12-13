/**
 * Copies text. Browsers give `navigator.clipboard` only to https and
 * localhost; over plain http on the network (a phone opening the server's
 * address) a selected textarea and `execCommand` still work.
 */
export async function copyText(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard && window.isSecureContext) {
      await navigator.clipboard.writeText(text);

      return true;
    }
  } catch {
    // Fall through to the old way.
  }

  const area = document.createElement("textarea");
  area.value = text;
  area.setAttribute("readonly", "");
  area.style.position = "fixed";
  area.style.opacity = "0";
  // A dialog that is open makes the rest of the page inert: copy from inside it.
  (document.querySelector("dialog[open]") ?? document.body).appendChild(area);
  area.select();
  area.setSelectionRange(0, text.length);
  let done = false;

  try {
    done = document.execCommand("copy");
  } catch {
    done = false;
  }

  area.remove();

  return done;
}

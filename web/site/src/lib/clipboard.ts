// Putting text on the clipboard, in the browser. The site's two copiers share
// it: the button of a hand-written page (src/components/copy-button.tsx) and
// the one listener of a docs page (src/components/copy-commands.tsx).

/**
 * Puts `text` on the clipboard and says whether it got there. The clipboard of
 * today first; where there is none or it refuses (a page not served over
 * https, a frame without the permission, an old browser), the older way: a
 * field off the screen that holds the text, selected, and the browser's own
 * "copy".
 */
export async function copyText(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return copyFromField(text);
  }
}

function copyFromField(text: string): boolean {
  const field = document.createElement("textarea");
  field.value = text;
  field.readOnly = true;
  field.setAttribute("aria-hidden", "true");
  field.tabIndex = -1;
  // In place and unseen: a field out of the page would scroll the page to itself when it takes the focus.
  field.style.cssText = "position:fixed;top:0;left:0;width:1px;height:1px;padding:0;border:0;opacity:0;pointer-events:none;font-size:16px";
  const focused = document.activeElement;
  document.body.append(field);
  let done = false;
  try {
    field.select();
    done = document.execCommand("copy");
  } catch {
    done = false;
  }
  field.remove();
  if (focused instanceof HTMLElement) focused.focus({ preventScroll: true });
  return done;
}

/** Selects what `node` holds, so that the keys every browser knows (Ctrl+C, Cmd+C on a Mac) copy it. */
export function selectText(node: Node): void {
  const selection = window.getSelection();
  if (!selection) return;
  const range = document.createRange();
  range.selectNodeContents(node);
  selection.removeAllRanges();
  selection.addRange(range);
}

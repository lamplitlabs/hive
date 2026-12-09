// Putting text on the clipboard, with a way back for a page the browser gives
// no clipboard: navigator.clipboard exists only on https and on this machine's
// own address, so the console opened over plain http from another machine has
// none, and a web view may refuse the call. Then the old way: a hidden text
// box, selected and copied.
//
// `env` is the page (window); tests hand in a stand-in.

type Box = {
  value: string;
  style: Record<string, string>;
  setAttribute(name: string, value: string): void;
  select(): void;
};

type Page = {
  navigator?: { clipboard?: { writeText?: (text: string) => Promise<void> } };
  document?: {
    createElement(tag: "textarea"): Box;
    body: { appendChild(node: Box): unknown; removeChild(node: Box): unknown };
    execCommand(command: "copy"): boolean;
    activeElement?: { focus?: () => void } | null;
  };
};

/** Copies with a hidden text box. False when the browser refused or there is no page. */
function copyWithBox(text: string, document: Page["document"]): boolean {
  if (!document?.body) return false;
  // Selecting the box takes the focus; whoever had it gets it back, so a keyboard stays where it was.
  const focused = document.activeElement;
  const box = document.createElement("textarea");
  box.value = text;
  box.setAttribute("readonly", "");
  box.setAttribute("aria-hidden", "true");
  box.style.position = "fixed";
  box.style.top = "0";
  box.style.left = "0";
  box.style.opacity = "0";
  document.body.appendChild(box);
  let ok = false;
  try {
    box.select();
    ok = document.execCommand("copy");
  } catch {
    ok = false;
  }
  document.body.removeChild(box);
  focused?.focus?.();
  return ok;
}

/** Puts `text` on the clipboard, or throws when the browser allows neither way. */
export async function copyText(text: string, env: Page = globalThis as unknown as Page): Promise<void> {
  const clipboard = env.navigator?.clipboard;
  if (clipboard?.writeText) {
    try {
      await clipboard.writeText(text);
      return;
    } catch {
      // Refused (no permission, the page not in front): the old way may still work.
    }
  }
  if (!copyWithBox(text, env.document)) throw new Error("the browser refused");
}

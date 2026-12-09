"use client";

// What makes the commands of a docs page copy with one click. The page is
// plain HTML written at build time (src/lib/doc-copy.ts): every control in it
// carries what it copies in `data-copy`. This is the one listener for all of
// them, so a page with a hundred commands runs one small script, and a page
// without it still shows every command to select.
import { useEffect, useRef } from "react";
import { copyText, selectText } from "@/lib/clipboard";

/** How long a control says "copied". */
const SHOWN_MS = 1800;

/** The control a click or a key was meant for, if any. */
function controlOf(target: EventTarget | null): HTMLElement | null {
  return target instanceof Element ? target.closest<HTMLElement>("[data-copy]") : null;
}

/** A command inside a sentence is a <code> that copies wherever it is clicked; the rest are buttons. */
const isButton = (control: HTMLElement) => control.tagName === "BUTTON";

/**
 * From a button to the text on the page it stands for: up to the box it
 * belongs to, then down to the text. This is the markup of src/lib/doc-copy.ts
 * (a corner button stands beside its <pre>, not inside it), and
 * doc-copy.test.mjs holds the two together.
 */
const SHOWN: [kind: string, box: string, text: string][] = [
  ["copy-all", ".copy-block", ".copy-rows"],
  ["copy-corner", ".copy-code", "pre code"],
  ["copy-one", ".copy-row", ".copy-text"],
];

/** The text on the page a control stands for: what to select when the clipboard cannot be written. */
function shownText(control: HTMLElement): Node {
  // A command inside a sentence is its own text.
  if (!isButton(control)) return control;
  for (const [kind, box, text] of SHOWN) {
    if (control.classList.contains(kind)) return control.closest(box)?.querySelector(text) ?? control;
  }
  return control;
}

export function CopyCommands() {
  const status = useRef<HTMLSpanElement>(null);

  useEffect(() => {
    const shown = new Map<HTMLElement, ReturnType<typeof setTimeout>>();
    let said: ReturnType<typeof setTimeout> | undefined;

    const say = (words: string) => {
      const line = status.current;
      if (!line) return;
      // Emptied first: a screen reader says the same words again only when they are new.
      line.textContent = "";
      clearTimeout(said);
      said = setTimeout(() => {
        line.textContent = words;
        said = setTimeout(() => (line.textContent = ""), SHOWN_MS);
      }, 30);
    };

    const copy = async (control: HTMLElement) => {
      const text = control.dataset.copy ?? "";
      if (!text) return;
      if (!(await copyText(text))) {
        // A check still showing from a copy a moment ago would say this one worked too.
        clearTimeout(shown.get(control));
        shown.delete(control);
        control.removeAttribute("data-copied");
        // No clipboard to write to: the text is selected, one key press from copied.
        selectText(shownText(control));
        say("Could not copy. The text is selected: press Ctrl+C, or Command+C on a Mac.");
        return;
      }
      control.setAttribute("data-copied", "");
      clearTimeout(shown.get(control));
      shown.set(
        control,
        setTimeout(() => {
          control.removeAttribute("data-copied");
          shown.delete(control);
        }, SHOWN_MS),
      );
      say("Copied to the clipboard.");
    };

    const onClick = (event: MouseEvent) => {
      const control = controlOf(event.target);
      if (!control) return;
      // The command inside a sentence is text too: a click that ends a selection drawn over it is not a wish to copy it.
      // Its small button is a button like the others: the keyboard's way, and it always copies.
      if (!isButton(control) && !(event.target instanceof Element && event.target.closest("button"))) {
        const selection = window.getSelection();
        if (selection && !selection.isCollapsed && selection.toString() !== "" && selection.containsNode(control, true)) return;
      }
      void copy(control);
    };

    document.addEventListener("click", onClick);
    return () => {
      document.removeEventListener("click", onClick);
      clearTimeout(said);
      for (const [control, timer] of shown) {
        clearTimeout(timer);
        control.removeAttribute("data-copied");
      }
    };
  }, []);

  return <span ref={status} role="status" className="sr-only" />;
}

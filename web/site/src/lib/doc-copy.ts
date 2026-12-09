// Copying from a docs page, as markup. src/lib/markdown.ts finds each fenced
// block and each piece of code inside a sentence and hands it here;
// src/lib/copy.ts says what the block is and what a click takes from it;
// src/app/docs-copy.css draws it, and src/components/copy-commands.tsx, the one
// listener of a docs page, puts the text on the clipboard. Pure, so the node
// tests import it as it is.
//
// Every control carries what it copies in `data-copy`: what the page shows
// and what a click takes are two things (a comment is shown and not copied).
// The signs (copy, done, terminal) are drawn by the stylesheet, so a page with
// a hundred commands carries no hundred drawings.
import type { Element, ElementContent } from "hast";
import { commandText, isCommand, readBlock, signSplit, terminalOf } from "./copy.ts";
import type { Row } from "./copy.ts";

const el = (tagName: string, properties: Element["properties"], children: ElementContent[] = []): Element => ({ type: "element", tagName, properties, children });
const words = (value: string): ElementContent => ({ type: "text", value });

/** Colours one piece of code: the highlighter of src/lib/markdown.ts, handed in so this file needs nothing of it. */
export type Highlight = (code: string, lang: string) => ElementContent[];

/** The longest command a button says whole in its name; a longer one is cut at a word. */
const NAME_MAX = 80;

/** A button's name for a screen reader: what it does and the command it does it to, on one line. */
export function copyName(command: string): string {
  const line = command.replace(/\s+/g, " ").trim();
  if (line.length <= NAME_MAX) return `Copy the command ${line}`;
  const head = line.slice(0, NAME_MAX);
  const at = head.lastIndexOf(" ");
  return `Copy the command ${(at > NAME_MAX / 2 ? head.slice(0, at) : head).trimEnd()}…`;
}

/**
 * A real button that copies `copy`. With `word` it says so in words ("Copy",
 * and "Copied" once it has: both are in the markup, laid one over the other, so
 * the button keeps its width); without, it is the sign alone.
 */
function button(kind: string, copy: string, name: string, word?: string): Element {
  const properties: Element["properties"] = { type: "button", className: ["copy-button", kind], dataCopy: copy, ariaLabel: name };
  if (!word) return el("button", { ...properties, title: "Copy" });
  return el("button", properties, [el("span", { className: ["copy-words"] }, [el("span", { className: ["copy-word"] }, [words(word)]), el("span", { className: ["copy-done"] }, [words("Copied")])])]);
}

type Run = { text: string; classes: string[][] };

/** Highlighted code as runs of text, each with the classes of the spans around it, outermost first. */
function runsOf(nodes: readonly ElementContent[], classes: string[][], into: Run[]): Run[] {
  for (const node of nodes) {
    if (node.type === "text") into.push({ text: node.value, classes });
    else if (node.type === "element") runsOf(node.children, [...classes, Array.isArray(node.properties.className) ? node.properties.className.map(String) : []], into);
  }
  return into;
}

const spanned = (run: Run): ElementContent => run.classes.reduceRight<ElementContent>((inner, className) => el("span", { className }, [inner]), words(run.text));

/**
 * A command's text with each word that could break in its middle (`--dry-run`,
 * an address, a path) in a box of its own: a narrow screen breaks the line
 * between words, and inside one only when the word alone is too long for a
 * line. The characters and their colours are kept; only the spans are cut
 * where a word ends.
 */
export function boxWords(nodes: readonly ElementContent[]): ElementContent[] {
  const out: ElementContent[] = [];
  let word: Run[] = [];
  const close = () => {
    if (!word.length) return;
    const text = word.map((r) => r.text).join("");
    const parts = word.map(spanned);
    out.push(...(text.length > 1 && /[^A-Za-z0-9_]/.test(text) ? [el("span", { className: ["w"] }, parts)] : parts));
    word = [];
  };
  for (const run of runsOf(nodes, [], [])) {
    for (const piece of run.text.split(/(\s+)/)) {
      if (piece === "") continue;
      if (/^\s+$/.test(piece)) {
        close();
        out.push(spanned({ text: piece, classes: run.classes }));
      } else {
        word.push({ text: piece, classes: run.classes });
      }
    }
  }
  close();
  return out;
}

/** The columns a line takes in the mono face: a tab is the two the stylesheet gives it, a wide character (CJK) two. */
function columns(line: string): number {
  let n = 0;
  for (const ch of line) n += ch === "\t" || (ch.codePointAt(0) ?? 0) >= 0x2e80 ? 2 : 1;
  return n;
}

/** One row of a terminal block: a command with its button, a caption, or what the program answered. */
function rowElement(row: Row, prompt: string, lang: string, highlight: Highlight, word?: string): Element {
  // A caption and a note keep the hash they were written with: whoever selects the rows by hand gets the lines of the file.
  if (row.kind === "note") return el("div", { className: ["copy-caption"] }, [words(`# ${row.text}`)]);
  if (row.kind === "output") return el("div", { className: ["copy-output"] }, [words(row.text)]);
  const line: ElementContent[] = [el("code", { className: ["copy-text"] }, boxWords(highlight(row.text, lang)))];
  // The spaces between the two are the gap: at the end of a line they take no room, so a note that drops under its command starts where the command does.
  if (row.note) line.push(words("   "), el("span", { className: ["copy-note"] }, [words(`# ${row.note}`)]));
  return el("div", { className: ["copy-row"] }, [
    el("span", { className: ["copy-prompt"], ariaHidden: "true" }, [words(prompt)]),
    el("span", { className: ["copy-line"] }, line),
    button("copy-one", row.text, copyName(row.text), word),
  ]);
}

/**
 * The element that takes the place of `pre`, the <pre> of a fenced block whose
 * characters are `text`, written in `lang`.
 *
 * Commands become rows, one per command, each with a button that copies it
 * alone: two or more under a bar that names the terminal and copies them all,
 * one command in a box with the word "Copy" (the box of a hand-written page's
 * CopyLine). A script and any other code stay the block they are, in a box
 * that holds one more thing: a button in the block's top right corner. The
 * block's text is never under it (docs-copy.css).
 */
export function copyBlock(pre: Element, text: string, lang: string, highlight: Highlight): Element {
  const block = readBlock(text, lang);
  if (block.kind !== "commands") {
    if (!block.copy) return pre;
    const name = block.kind === "script" ? "Copy the script" : lang && !/^(text|txt|plain|plaintext)$/i.test(lang) ? `Copy the ${lang} block` : "Copy the block";
    // How wide the block's first line is, in characters: the stylesheet starts a line too long to pass beside the button under it.
    return el("div", { className: ["copy-code"], style: `--copy-first:${columns(text.split("\n", 1)[0] ?? "")}` }, [pre, button("copy-corner", block.copy, name)]);
  }
  const { name, prompt } = terminalOf(lang);
  // Every shell a block here is written in reads as bash to the highlighter; it knows no PowerShell, so that stays plain.
  const colours = name === "PowerShell" ? "text" : "bash";
  if (block.count === 1) return el("div", { className: ["copy-block", "copy-single"] }, [el("div", { className: ["copy-rows"] }, block.rows.map((row) => rowElement(row, prompt, colours, highlight, "Copy")))]);
  return el("figure", { className: ["copy-block"] }, [
    el("figcaption", { className: ["copy-bar"] }, [el("span", { className: ["copy-name"] }, [words(`${name} · ${block.count} commands`)]), button("copy-all", block.copy, `Copy all ${block.count} commands`, "Copy all")]),
    el("div", { className: ["copy-rows"] }, block.rows.map((row) => rowElement(row, prompt, colours, highlight))),
  ]);
}

/**
 * A command set as code inside a sentence copies with a click anywhere on it.
 * It stays a plain <code>, so its text wraps and can be selected like the
 * words around it; after its text comes a small real button with the copy
 * sign, which is the keyboard's and a screen reader's way to the same. The
 * command's last word and the sign are held on one line, so the sign does not
 * start a line alone; a last word too long for that (an address) wraps like
 * the rest and the sign follows it (signSplit, the console's rule too). Says
 * whether the code was a command.
 */
export function copyInline(code: Element, text: string): boolean {
  if (!isCommand(text)) return false;
  const command = commandText(text);
  const { head, tail } = signSplit(text);
  const sign = el("button", { type: "button", className: ["copy-sign"], ariaLabel: copyName(command), title: "Copy" });
  const classes = Array.isArray(code.properties.className) ? code.properties.className : [];
  code.properties.className = [...classes, "command"];
  code.properties.dataCopy = command;
  code.children = tail ? [...(head ? [words(head)] : []), el("span", { className: ["copy-end"] }, [words(tail), sign])] : [words(head), sign];
  return true;
}

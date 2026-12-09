"use client";

// Copying a command, everywhere the console shows one: a block of commands in
// a reply, a record or a brief (one row per command, each with its own
// button), a command set inside a sentence (the command itself is the
// button), a command in a box of its own, and a command an agent ran. What
// goes on the clipboard is decided in lib/copy.ts; how it gets there, also on
// a page the browser gives no clipboard, in lib/clipboard.ts.

import { useCallback, useEffect, useRef, useState } from "react";
import { CheckIcon, CopyIcon, TerminalIcon } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { copyText } from "@/lib/clipboard";
import { commandOnly, commandText, signSplit, terminalOf, type Block, type Row } from "@/lib/copy";
import { cn } from "@/lib/utils";

/** How long a button says it copied. */
const SHOWN_MS = 1800;

// One quiet line for a screen reader, shared by every button that shows no
// toast: the sign turning into a check says nothing to someone who cannot see it.
let live: HTMLElement | null = null;
function announce(words: string) {
  if (typeof document === "undefined") return;
  if (!live || !live.isConnected) {
    live = document.createElement("div");
    live.setAttribute("role", "status");
    // Named outright: an open dialog hides the rest of the page from a screen reader, except what says it is live.
    live.setAttribute("aria-live", "polite");
    live.className = "sr-only";
    document.body.appendChild(live);
  }
  // The same words twice in a row are read once unless the line changes in between.
  live.textContent = "";
  requestAnimationFrame(() => {
    if (live) live.textContent = words;
  });
}

/** Selects an element's text, so Cmd+C or Ctrl+C takes it when the button could not. */
function selectText(el: Element | null | undefined): boolean {
  const selection = typeof window === "undefined" ? null : window.getSelection();
  if (!el || !selection) return false;
  const range = document.createRange();
  range.selectNodeContents(el);
  selection.removeAllRanges();
  selection.addRange(range);
  return true;
}

/** Whether the pointer has just selected text inside `el`: a drag across a command is a selection, not a click. */
function selectedInside(el: Element): boolean {
  const selection = window.getSelection();
  return !!selection && !selection.isCollapsed && selection.toString().trim() !== "" && el.contains(selection.anchorNode);
}

/**
 * `copy(text)` puts the text on the clipboard and `copied` is true for a
 * moment after. `done` is a toast to show (the console's own steps say where
 * to paste); without it a screen reader hears "Copied". When the browser
 * refuses, the text of `from` is selected and the owner is told which keys
 * copy it.
 */
export function useCopy() {
  const [copied, setCopied] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  const copy = useCallback((text: string, o: { done?: string; from?: Element | null } = {}) => {
    void copyText(text).then(
      () => {
        setCopied(true);
        clearTimeout(timer.current);
        timer.current = setTimeout(() => setCopied(false), SHOWN_MS);
        if (o.done) toast.success(o.done);
        else announce("Copied to the clipboard.");
      },
      () => toast.error(selectText(o.from) ? "Couldn't copy. It is selected now: press Cmd+C, or Ctrl+C on Windows and Linux." : "Couldn't copy. Select the command and copy it yourself."),
    );
  }, []);
  return { copied, copy };
}

// `exact` copies the text as it is (several lines, say) instead of its
// first command; `done` is what the toast says ("" for no toast: the button
// turning into "Copied" is enough inside a reply); `name` is what a screen
// reader calls the button when the label and the text do not say it; `from`
// is the element whose text is selected when the browser refuses.
export function CopyButton({
  text,
  label = "Copy",
  size = "sm",
  variant = "default",
  className,
  exact,
  done = "Copied. Paste it in a terminal on this machine.",
  name,
  from,
}: {
  text: string;
  label?: string;
  size?: "xs" | "sm" | "default";
  variant?: "default" | "outline" | "ghost";
  className?: string;
  exact?: boolean;
  done?: string;
  name?: string;
  from?: React.RefObject<Element | null>;
}) {
  const { copied, copy } = useCopy();
  const cmd = exact ? text : commandOnly(text);
  return (
    <Button type="button" size={size} variant={variant} onClick={() => copy(cmd, { done, from: from?.current })} aria-label={name ?? label + ": " + cmd} title={cmd} className={className}>
      {copied ? <CheckIcon /> : <CopyIcon />} {copied ? "Copied" : label}
    </Button>
  );
}

/** The small copy button: a sign that turns into a check. `tone="dark"` is for the terminal-coloured boxes. */
export function CopyIconButton({ text, name, from, tone = "light", className }: { text: string; name: string; from?: React.RefObject<Element | null>; tone?: "light" | "dark"; className?: string }) {
  const { copied, copy } = useCopy();
  const dark = tone === "dark";
  return (
    <Button
      type="button"
      size="icon-xs"
      variant="ghost"
      aria-label={name}
      title="Copy"
      onClick={() => copy(text, { from: from?.current })}
      className={cn(
        "shrink-0",
        dark ? "text-zinc-400 hover:bg-white/10 hover:text-zinc-50 focus-visible:ring-zinc-300" : "text-muted-foreground hover:text-foreground",
        copied && (dark ? "text-emerald-300 hover:text-emerald-300" : "text-ok hover:text-ok"),
        className,
      )}
    >
      {copied ? <CheckIcon aria-hidden /> : <CopyIcon aria-hidden />}
    </Button>
  );
}

// A command the owner runs in a terminal. The hub never runs it for them -
// that is the point: the console names the step, the human takes it.
// `prompt` is the sign before it and `note` the comment after it, as a block
// of one command in a reply has them; `exact` copies the command as shown (the
// default takes the CLI's `cmd  (note)` apart); `quiet` copies without a toast.
export function CommandBox({ command, copy, className, prompt, note, exact, quiet }: { command: string; copy?: boolean; className?: string; prompt?: string; note?: string; exact?: boolean; quiet?: boolean }) {
  const code = useRef<HTMLElement>(null);
  return (
    <div className={cn("command-lines flex items-start gap-2 rounded-lg border bg-muted/60 p-2.5 pl-3", className)}>
      {prompt ? (
        <span className="self-start font-mono text-[13px] leading-7 text-muted-foreground select-none" aria-hidden>
          {prompt}
        </span>
      ) : null}
      <span className="min-w-0 flex-1 py-1 font-mono text-[13px] leading-5 whitespace-pre-wrap anywhere">
        <code ref={code} className="text-foreground">
          {command}
        </code>
        {note ? <span className="text-muted-foreground">{"  # " + note}</span> : null}
      </span>
      {copy ? <CopyButton text={command} exact={exact} size="xs" variant="outline" className="shrink-0" from={code} {...(quiet ? { done: "", name: "Copy the command " + command } : {})} /> : null}
    </div>
  );
}

/** One line of a block of commands: a command with its button, a caption, or what the program answered. */
function RowLine({ row, prompt, divided }: { row: Row; prompt: string; divided: boolean }) {
  const code = useRef<HTMLElement>(null);
  if (row.kind === "note") {
    return (
      <div role="listitem" className={cn("px-3 pt-2 pb-0.5 font-mono text-xs leading-5 text-muted-foreground anywhere", divided && "border-t")}>
        {"# " + row.text}
      </div>
    );
  }
  if (row.kind === "output") {
    return (
      <div role="listitem" className="pr-3 pb-2 pl-[1.875rem] font-mono text-xs leading-5 whitespace-pre-wrap text-muted-foreground anywhere">
        {row.text}
      </div>
    );
  }
  return (
    <div role="listitem" className={cn("flex min-w-0 items-start gap-2.5 py-1 pr-1 pl-3", divided && "border-t")}>
      <span className="font-mono text-[13px] leading-7 text-muted-foreground select-none" aria-hidden>
        {prompt}
      </span>
      <span className="min-w-0 flex-1 py-1 font-mono text-[13px] leading-5 whitespace-pre-wrap anywhere">
        <code ref={code} className="text-foreground">
          {row.text}
        </code>
        {row.note ? <span className="text-muted-foreground">{"  # " + row.note}</span> : null}
      </span>
      <CopyIconButton text={row.text} name={"Copy the command " + row.text.split("\n")[0]} from={code} />
    </div>
  );
}

/**
 * A block of commands (lib/copy.ts readBlock): one row per command, each with
 * its own button, and Copy all in the bar. A block of one command is a box
 * with one Copy.
 */
export function CommandRows({ block, lang = "" }: { block: Extract<Block, { kind: "commands" }>; lang?: string }) {
  const { name, prompt } = terminalOf(lang);
  const only = block.rows.length === 1 && block.rows[0].kind === "command" ? block.rows[0] : null;
  if (only) return <CommandBox command={only.text} note={only.note} prompt={prompt} copy exact quiet />;
  const several = block.count > 1;
  return (
    <figure className="command-lines overflow-hidden rounded-lg border bg-muted/40" aria-label={several ? block.count + " commands for a terminal" : "A command for a terminal"}>
      <figcaption className="flex min-h-9 items-center justify-between gap-2 border-b bg-muted/50 py-0.5 pr-1 pl-3 text-xs font-medium text-muted-foreground">
        <span className="inline-flex min-w-0 items-center gap-1.5">
          <TerminalIcon className="size-3.5 shrink-0" aria-hidden />
          {several ? name + " · " + block.count + " commands" : name}
        </span>
        {several ? <CopyButton text={block.copy} exact label="Copy all" size="xs" variant="ghost" done="" name={"Copy all " + block.count + " commands"} /> : null}
      </figcaption>
      <div role="list">
        {block.rows.map((row, i) => (
          // A caption belongs to the command under it: no line between the two.
          <RowLine key={i} row={row} prompt={prompt} divided={i > 0 && block.rows[i - 1].kind !== "note"} />
        ))}
      </div>
    </figure>
  );
}

/** Any other block of code: as it is, with a copy button in its corner. `children` is the block. */
export function CodeCopy({ text, children }: { text: string; children: React.ReactNode }) {
  const box = useRef<HTMLDivElement>(null);
  if (!text) return <>{children}</>;
  return (
    <div className="code-copy" ref={box}>
      {children}
      <CopyIconButton text={text} name="Copy this block" from={box} className="absolute top-2 right-2 bg-background/80 backdrop-blur-sm pointer-coarse:top-0.5 pointer-coarse:right-0.5" />
    </div>
  );
}

/**
 * A command set inside a sentence: the command itself is the button. A click
 * anywhere on it copies it, and dragging across it still selects its text.
 *
 * The sign at its end is the real button, for the keyboard and a screen
 * reader. The command is not made focusable itself: a browser lets no one
 * drag-select the text of a focusable inline element, and a `<button>` around
 * the words would not wrap with the sentence either.
 */
export function CommandChip({ text, className }: { text: string; className?: string }) {
  const { copied, copy } = useCopy();
  const words = useRef<HTMLSpanElement>(null);
  const command = commandText(text);
  const run = () => copy(command, { from: words.current });
  // The last word and the sign stay on one line (lib/copy.ts signSplit).
  const { head, tail } = signSplit(text);
  const sign = (
    <button
      type="button"
      aria-label={"Copy the command " + command}
      title="Copy"
      onClick={(e) => {
        // The click is the sign's: not the command's around it as well, nor a row's that opens on a click.
        e.stopPropagation();
        run();
      }}
    >
      {copied ? <CheckIcon aria-hidden /> : <CopyIcon aria-hidden />}
    </button>
  );
  return (
    // The click here is the pointer's shortcut; the sign inside is the button a keyboard uses.
    <code
      data-copied={copied || undefined}
      className={cn("command-chip", className)}
      onClick={(e) => {
        e.stopPropagation();
        if (!selectedInside(e.currentTarget)) run();
      }}
    >
      <span ref={words}>
        {head}
        {tail ? (
          <span className="whitespace-nowrap">
            {tail}
            {sign}
          </span>
        ) : null}
      </span>
      {tail ? null : sign}
    </code>
  );
}

/** A command an agent ran, as its terminal showed it, with a button to copy it and run it again. */
export function RanCommand({ command, className, buttonClassName }: { command: string; className?: string; buttonClassName?: string }) {
  const words = useRef<HTMLSpanElement>(null);
  return (
    <div className="relative min-w-0">
      <pre className={cn("min-w-0 rounded-lg bg-zinc-950 py-2 pr-10 pl-3 font-mono text-xs leading-relaxed whitespace-pre-wrap text-zinc-100 anywhere pointer-coarse:min-h-12 pointer-coarse:pr-12 dark:bg-black", className)}>
        <span className="text-emerald-300 select-none">$ </span>
        <span ref={words}>{command}</span>
      </pre>
      <CopyIconButton text={command} name="Copy this command" from={words} tone="dark" className={cn("absolute top-1 right-1", buttonClassName)} />
    </div>
  );
}

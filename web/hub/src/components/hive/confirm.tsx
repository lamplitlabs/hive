"use client";

import { createContext, useContext, useEffect, useId, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Loader2Icon } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Label } from "@/components/ui/label";
import { Textarea } from "@/components/ui/textarea";
import { errorText } from "@/lib/api";
import type { DockSize } from "@/lib/dock";
import { openerOf } from "@/components/ui/panel";
import { revealOffset } from "@/lib/scroll";
import { invalidate } from "@/lib/use-api";
import { cn } from "@/lib/utils";

// Every owner write goes through here: a question (Cancel this task? Remove
// this key?) with an optional "words" field (the human's reason is recorded
// on the board), an optimistic toast, and the error surfaced as what / why /
// fix.
//
// The question is asked in the page, by the thing it is about: nothing pops
// up, nothing covers the card or row you clicked, and the rest of the page
// stays as it was. Where it is drawn:
//
// - inside the nearest host: a card (ItemCard) and a list row (ListRow) each
//   keep a place for it under their content and put their own buttons away
//   while it is open; <AskHere> makes any other region a host;
// - with no host, right where <Confirm> stands in the page.
//
// One question is open at a time: asking another puts the first away. A
// question with something long to read first (a draft to adopt) can take the
// side column instead: `place="column"`.
export interface ConfirmProps {
  open: boolean;
  onOpenChange: (o: boolean) => void;
  title: React.ReactNode;
  description?: React.ReactNode;
  action: string;
  destructive?: boolean;
  words?: { label: string; placeholder?: string; required?: boolean; initial?: string };
  onConfirm: (words: string) => Promise<unknown>;
  // The toast once the write succeeded; a function reads the write's answer
  // (the Stop names the run and machine the hub stopped).
  success: string | ((result: unknown) => string);
  invalidates?: string | RegExp | ((p: string) => boolean);
  // The button that closes without doing anything. "Cancel" by default; say
  // "Keep the task" when the action itself is a cancel, so the two can't be confused.
  dismiss?: string;
  // Called when the write failed. Return true when the caller says so itself,
  // inside the question next to what was refused; no toast is shown then.
  onError?: (e: unknown) => boolean;
  // here (default): asked in the page. column: in the side column, for a
  // question that comes with something long to read; `size` is its width.
  place?: "here" | "column";
  size?: DockSize;
  children?: React.ReactNode;
}

export function showApiError(e: unknown, what = "Hive couldn't save that. Try again.") {
  const t = errorText(e);
  toast.error(t.error || what, {
    description: [t.why && "Why: " + t.why, t.fix && "What to do: " + t.fix].filter(Boolean).join("\n") || undefined,
    duration: 9000,
  });
}

// ----- where a question is asked ------------------------------------------------

// card: inside a card, under a hairline; the card itself wears the ring.
// block: a bordered block of its own (under a row, in a section).
export type AskLook = "card" | "block";
interface AskHost {
  slot: HTMLElement | null;
  look: AskLook;
}
const AskContext = createContext<AskHost | null>(null);
export const AskProvider = AskContext.Provider;

// For a host that draws the place itself (item-card.tsx, list-row.tsx): give
// `host` to <AskProvider> around the children and `slotRef` to an <AskSlot>.
export function useAskHost(look: AskLook = "block") {
  const [slot, setSlot] = useState<HTMLElement | null>(null);
  const host = useMemo<AskHost>(() => ({ slot, look }), [slot, look]);
  return { host, slotRef: setSlot };
}

// What a card wears while a question is asked at its foot: the question's
// colour around it, and its own buttons ([data-card-actions]) put away until
// it is answered. For every card that is a host (ItemCard, a machine, an
// automation).
export const askCard =
  "has-[[data-confirm]]:cursor-default has-[[data-confirm=destructive]]:border-bad/50 has-[[data-confirm=destructive]]:ring-3 has-[[data-confirm=destructive]]:ring-bad/15 has-[[data-confirm=plain]]:border-primary/50 has-[[data-confirm=plain]]:ring-3 has-[[data-confirm=plain]]:ring-primary/15 [&:has([data-confirm])_[data-card-actions]]:hidden";

// The place itself: empty, it takes no room.
export function AskSlot({ slotRef, className }: { slotRef: (el: HTMLElement | null) => void; className?: string }) {
  return <div ref={slotRef} data-ask-slot className={cn("min-w-0 empty:hidden", className)} />;
}

// A region that asks its own questions: whatever <Confirm> stands inside it
// is drawn under it, as wide as the region, instead of squeezed in beside the
// button that opened it (a line of a settings panel, a file's row).
export function AskHere({ children, className }: { children: React.ReactNode; className?: string }) {
  const { host, slotRef } = useAskHost("block");
  return (
    <AskProvider value={host}>
      {children}
      <AskSlot slotRef={slotRef} className={className} />
    </AskProvider>
  );
}

// Bring the question into sight, with a little air around it: inside the box
// that scrolls it (a panel, a chat column), that box alone; in the page, the
// page (the question's own scroll margin is the air there).
const AIR = 12;
function reveal(el: HTMLElement) {
  for (let box = el.parentElement; box && box !== document.body; box = box.parentElement) {
    const flow = getComputedStyle(box).overflowY;
    if ((flow === "auto" || flow === "scroll") && box.scrollHeight > box.clientHeight) {
      const b = box.getBoundingClientRect();
      const q = el.getBoundingClientRect();
      const top = revealOffset("nearest", { start: q.top - b.top + box.scrollTop - AIR, size: q.height + 2 * AIR }, { scroll: box.scrollTop, size: box.clientHeight });
      if (top !== null) box.scrollTo({ top });
      return;
    }
  }
  el.scrollIntoView?.({ block: "nearest" });
}

// The question that is open: asking another puts it away.
let asking: { close: () => void } | null = null;

export function Confirm(props: ConfirmProps) {
  const { open, onOpenChange, words, onConfirm, success, invalidates, onError, action, place = "here" } = props;
  const host = useContext(AskContext);
  const [text, setText] = useState(words?.initial ?? "");
  const [busy, setBusy] = useState(false);
  const missing = !!words?.required && !text.trim();
  const run = async () => {
    setBusy(true);
    const id = toast.loading(action + "…");
    try {
      const result = await onConfirm(text.trim());
      toast.success(typeof success === "function" ? success(result) : success, { id });
      if (invalidates === undefined) invalidate();
      else invalidate(invalidates);
      onOpenChange(false);
      setText(words?.initial ?? "");
    } catch (e) {
      toast.dismiss(id);
      if (!onError?.(e)) showApiError(e);
    } finally {
      setBusy(false);
    }
  };
  const close = (o: boolean) => !busy && onOpenChange(o);
  const closeRef = useRef(close);
  useEffect(() => {
    closeRef.current = close;
  });
  const here = place === "here";
  useEffect(() => {
    if (!open || !here) return;
    const me = { close: () => closeRef.current(false) };
    if (asking) asking.close();
    asking = me;
    return () => {
      if (asking === me) asking = null;
    };
  }, [open, here]);

  const state = { text, setText, busy, missing, run, close };
  if (!here) return <ColumnQuestion {...props} {...state} />;
  if (!open) return null;
  const question = <Question {...props} {...state} look={host?.look ?? "block"} />;
  // Inside a host: in the place it keeps. The host's place is not there on the
  // first render after it mounts; the question then waits one render for it.
  if (host) return host.slot ? createPortal(question, host.slot) : null;
  return question;
}

interface QuestionState {
  text: string;
  setText: (t: string) => void;
  busy: boolean;
  missing: boolean;
  run: () => Promise<void>;
  close: (o: boolean) => void;
}

function WordsField({ id, words, text, setText, busy, missing, run, rows }: Pick<ConfirmProps, "words"> & QuestionState & { id: string; rows: number }) {
  if (!words) return null;
  return (
    <div className="grid gap-1.5">
      <Label htmlFor={id} className="text-sm font-medium">{words.label}</Label>
      <Textarea
        id={id}
        data-confirm-focus
        value={text}
        onChange={(e) => setText(e.target.value)}
        placeholder={words.placeholder}
        rows={rows}
        onKeyDown={(e) => {
          if (e.key === "Enter" && (e.metaKey || e.ctrlKey) && !missing && !busy) void run();
        }}
      />
      <p className="text-xs text-muted-foreground">{words.required ? "Required. Your words are kept with your answer." : "Your words are kept with your answer."}<span className="pointer-coarse:hidden"> Press ⌘↩ to confirm.</span></p>
    </div>
  );
}

// The question in the page. It takes the keyboard when it opens (its words
// field, or the button that changes nothing) and gives it back to where it
// was asked from when it closes; Escape closes it.
function Question({ title, description, action, destructive, words, dismiss = "Cancel", children, look, ...s }: ConfirmProps & QuestionState & { look: AskLook }) {
  const root = useRef<HTMLDivElement>(null);
  const id = useId();
  const { busy, missing, run, close } = s;
  useEffect(() => {
    const el = root.current;
    if (!el) return;
    // Asked from a menu's item, the menu's own button is where it was asked from: the item is gone by the answer.
    let opener = openerOf(document.activeElement);
    const aim = () => (el.querySelector<HTMLElement>("[data-confirm-focus]") ?? el).focus({ preventScroll: true });
    aim();
    reveal(el);
    // Once more when it has slid in: it was measured a few pixels off its place.
    const settled = () => reveal(el);
    el.addEventListener("animationend", settled, { once: true });
    // A menu that closes takes the keyboard back a moment after its item was
    // picked, and then goes away with it. The question keeps the keyboard.
    // Only until the person does something.
    let guarding = true;
    const stop = () => {
      guarding = false;
    };
    const onFocusIn = (e: FocusEvent) => {
      const t = e.target;
      if (!guarding || !(t instanceof HTMLElement) || el.contains(t)) return;
      opener = openerOf(t) ?? opener;
      aim();
    };
    // What held the focus was removed (the menu, once it had faded): no event says so.
    const lost = () => {
      const now = document.activeElement;
      if (guarding && (!now || now === document.body)) aim();
    };
    const checks = [120, 300, 600].map((ms) => window.setTimeout(lost, ms));
    const timer = window.setTimeout(stop, 650);
    document.addEventListener("focusin", onFocusIn);
    document.addEventListener("pointerdown", stop, true);
    document.addEventListener("keydown", stop, true);
    return () => {
      checks.forEach((c) => window.clearTimeout(c));
      window.clearTimeout(timer);
      el.removeEventListener("animationend", settled);
      document.removeEventListener("focusin", onFocusIn);
      document.removeEventListener("pointerdown", stop, true);
      document.removeEventListener("keydown", stop, true);
      // Back to where it was asked from, unless the person has moved on.
      const now = document.activeElement;
      if (opener && opener.isConnected && (now === document.body || now === null || el.contains(now))) opener.focus({ preventScroll: true });
    };
  }, []);
  return (
    <div
      ref={root}
      role="group"
      tabIndex={-1}
      aria-labelledby={id + "-title"}
      aria-describedby={description ? id + "-text" : undefined}
      data-slot="confirm"
      data-confirm={destructive ? "destructive" : "plain"}
      className={cn(
        // As wide as its place and on a line of its own in a row that wraps (width, not flex-basis: in a column of fixed height a basis of 100% is the whole height).
        "grid w-full min-w-0 shrink-0 scroll-my-4 content-start gap-2.5 text-left text-sm font-normal whitespace-normal text-foreground outline-none",
        "motion-safe:animate-in motion-safe:fade-in-0 motion-safe:slide-in-from-top-1 motion-safe:duration-150",
        look === "card"
          ? cn("border-t pt-3", destructive ? "border-bad/30" : "border-primary/30")
          : cn("rounded-lg border p-3", destructive ? "border-bad/40 bg-[color-mix(in_oklab,var(--bad)_4%,var(--card))]" : "border-primary/40 bg-[color-mix(in_oklab,var(--primary)_4%,var(--card))]"),
      )}
      // The question's own clicks and keys: they open no card, move no row and answer no Y or N.
      onClick={(e) => e.stopPropagation()}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === "Escape" && !busy) {
          e.preventDefault();
          close(false);
        }
      }}
    >
      <p id={id + "-title"} className="text-sm font-semibold leading-snug anywhere">{title}</p>
      {description ? <div id={id + "-text"} className="text-[13px] leading-relaxed text-muted-foreground anywhere">{description}</div> : null}
      {children}
      <WordsField id={id + "-words"} words={words} rows={2} {...s} />
      <div className="flex flex-wrap justify-end gap-2">
        <Button size="sm" variant="outline" disabled={busy} data-confirm-focus={words ? undefined : ""} onClick={() => close(false)}>{dismiss}</Button>
        <Button size="sm" variant={destructive ? "destructive" : "default"} disabled={busy || missing} onClick={() => void run()}>
          {busy ? <Loader2Icon className="animate-spin" /> : null}
          {action}
        </Button>
      </div>
    </div>
  );
}

// The same question as a form in the side column.
function ColumnQuestion({ open, title, description, action, destructive, words, dismiss = "Cancel", size = "detail", children, ...s }: ConfirmProps & QuestionState) {
  const id = useId();
  const { busy, missing, run, close } = s;
  return (
    <Dialog open={open} onOpenChange={close}>
      <DialogContent size={size}>
        <DialogHeader>
          <DialogTitle>{title}</DialogTitle>
          {description ? <DialogDescription className="leading-relaxed anywhere">{description}</DialogDescription> : null}
        </DialogHeader>
        {children}
        <WordsField id={id + "-words"} words={words} rows={3} {...s} />
        <DialogFooter>
          <Button variant="outline" disabled={busy} onClick={() => close(false)}>{dismiss}</Button>
          <Button variant={destructive ? "destructive" : "default"} disabled={busy || missing} onClick={() => void run()}>
            {busy ? <Loader2Icon className="animate-spin" /> : null}
            {action}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

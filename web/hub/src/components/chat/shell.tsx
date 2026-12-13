"use client";

// The live shell of a session: one real terminal that the owner and the
// agent both type in. xterm.js draws it; the hub sends what the shell
// prints over a stream (read with fetch, picked up again from the last byte
// drawn when the connection drops) and takes what is typed, one request at
// a time. The bar that says who has the keyboard is the workbench's
// (canvas.tsx); this file is the terminal itself, the line under it, the
// keys a phone keyboard lacks, and what stands there when there is no shell
// to show. The rules and words live in shell-state.ts.

import "@xterm/xterm/css/xterm.css";
import { useCallback, useEffect, useRef, useState } from "react";
import type { Terminal as XTerm } from "@xterm/xterm";
import { LoaderCircleIcon, PowerIcon } from "lucide-react";
import { ConfirmDialog, showApiError } from "@/components/hive/confirm";
import {
  PHONE_KEYS,
  SHELL_WORDS,
  closedWords,
  createTyper,
  readFrames,
  retryDelay,
  shellFoot,
  shellSize,
  startedOver,
  takeOut,
  type PhoneKey,
} from "@/components/chat/shell-state";
import { Button } from "@/components/ui/button";
import {
  ApiError,
  api,
  chatTerminalStreamHref,
  enc,
  errorText,
  writes,
  type ChatTerminal,
  type TerminalClosed,
  type TerminalOut,
  type TerminalState,
} from "@/lib/api";
import { cn } from "@/lib/utils";

// Today's terminal colours (zinc-950 / zinc-200) with the marigold cursor:
// the one warm thing on the screen is where the owner types.
const THEME = {
  background: "#09090b",
  foreground: "#e4e4e7",
  cursor: "#f0b13f",
  cursorAccent: "#09090b",
  selectionBackground: "#3f3f46",
  selectionInactiveBackground: "#27272a",
  scrollbarSliderBackground: "rgba(228, 228, 231, 0.18)",
  scrollbarSliderHoverBackground: "rgba(228, 228, 231, 0.3)",
  scrollbarSliderActiveBackground: "rgba(228, 228, 231, 0.4)",
  // The ruler beside the scroll bar marks nothing here: no line of its own.
  overviewRulerBorder: "#09090b",
  black: "#27272a",
  red: "#f87171",
  green: "#34d399",
  yellow: "#fbbf24",
  blue: "#60a5fa",
  magenta: "#c084fc",
  cyan: "#22d3ee",
  white: "#e4e4e7",
  brightBlack: "#71717a",
  brightRed: "#fca5a5",
  brightGreen: "#6ee7b7",
  brightYellow: "#fcd34d",
  brightBlue: "#93c5fd",
  brightMagenta: "#d8b4fe",
  brightCyan: "#67e8f9",
  brightWhite: "#fafafa",
};

const FONT_FALLBACK = 'ui-monospace, SFMono-Regular, Menlo, Consolas, "Liberation Mono", monospace';
const FONT_SIZE = 12;

// The font the console's mono text uses (--font-code; the Readable option
// swaps it), loaded before the terminal measures its cells.
async function monoFont(): Promise<string> {
  const family = getComputedStyle(document.documentElement).getPropertyValue("--font-code").trim() || FONT_FALLBACK;
  try {
    await Promise.race([document.fonts.load(FONT_SIZE + "px " + family), new Promise((ok) => setTimeout(ok, 1500))]);
  } catch {
    // no font loading here: the fallback draws
  }
  return family;
}

// What the workbench can ask of the shell it shows.
export interface ShellHandle {
  focus: () => void;
}

export function Shell({
  id,
  yours = false,
  autoOpen = false,
  wantFocus = false,
  onFocused,
  onState,
  fill = true,
  className,
}: {
  /** The session whose shell this is. */
  id: string;
  /** A step waits for the owner here: the terminal wears the marigold ring. */
  yours?: boolean;
  /** The owner asked for a shell ("Open a shell"): start one when none runs. */
  autoOpen?: boolean;
  /** The owner asked to be put in the terminal: it takes the keyboard, then says so. */
  wantFocus?: boolean;
  onFocused?: () => void;
  /** What the stream last said (who types, whether typing is hidden); null while not connected. */
  onState?: (state: TerminalState | null) => void;
  /** Takes the height of its column on a wide screen (the canvas); false keeps a fixed height. */
  fill?: boolean;
  className?: string;
}) {
  const host = useRef<HTMLDivElement | null>(null);
  const term = useRef<XTerm | null>(null);
  const typer = useRef<ReturnType<typeof createTyper> | null>(null);
  const live = useRef<TerminalState | null>(null);
  const told = useRef(onState);
  useEffect(() => {
    told.current = onState;
  }, [onState]);

  const [info, setInfo] = useState<ChatTerminal | null>(null);
  const [failed, setFailed] = useState("");
  const [again, setAgain] = useState(0);
  const [ready, setReady] = useState(false);
  const [state, setState] = useState<TerminalState | null>(null);
  const [connected, setConnected] = useState(false);
  const [closed, setClosed] = useState<TerminalClosed | null>(null);
  const [opening, setOpening] = useState(false);
  const [ending, setEnding] = useState(false);

  // What there is to have: a shell, or the reason there is none.
  useEffect(() => {
    let gone = false;
    api<{ terminal: ChatTerminal }>("chat/" + enc(id) + "/terminal")
      .then((r) => {
        if (gone) return;
        setFailed("");
        setInfo(r.terminal);
      })
      .catch((e: unknown) => {
        if (!gone) setFailed(errorText(e).error || "The terminal could not be reached.");
      });
    return () => {
      gone = true;
    };
  }, [id, again]);

  const available = info?.available === true;

  const open = useCallback(async () => {
    const t = term.current;
    const size = (t && shellSize(t.cols, t.rows)) ?? { cols: 80, rows: 24 };
    setOpening(true);
    try {
      await writes.chatTerminalOpen(id, size.cols, size.rows);
      t?.focus();
    } catch (e) {
      showApiError(e, "The shell did not start.");
    } finally {
      setOpening(false);
    }
  }, [id]);
  const openRef = useRef(open);
  useEffect(() => {
    openRef.current = open;
  }, [open]);
  const wantOpen = useRef(autoOpen);
  useEffect(() => {
    wantOpen.current = autoOpen;
  }, [autoOpen]);

  // The terminal and its stream, for as long as this view shows.
  useEffect(() => {
    if (!available) return;
    const box = host.current;
    if (!box) return;
    const stop = new AbortController();
    const signal = stop.signal;
    let dispose = () => {};

    const boot = async () => {
      const [{ Terminal }, { FitAddon }, fontFamily] = await Promise.all([import("@xterm/xterm"), import("@xterm/addon-fit"), monoFont()]);
      if (signal.aborted) return;
      const t = new Terminal({
        theme: THEME,
        fontFamily,
        fontSize: FONT_SIZE,
        lineHeight: 1.3,
        cursorBlink: true,
        cursorStyle: "block",
        cursorInactiveStyle: "outline",
        scrollback: 5000,
        allowTransparency: false,
        // The width of the scroll bar (xterm reads it from here; 14 otherwise,
        // which is a wide grey block on a phone). Nothing is drawn in the ruler.
        overviewRuler: { width: 8 },
      });
      const fit = new FitAddon();
      t.loadAddon(fit);
      t.open(box);
      // Reachable by keyboard, and it says what it is. Tab belongs to the
      // shell (completion), so Shift+Tab is the way out: the browser moves
      // the focus back, the shell never sees the key.
      t.textarea?.setAttribute("aria-label", SHELL_WORDS.label);
      t.attachCustomKeyEventHandler((e) => !(e.key === "Tab" && e.shiftKey));
      term.current = t;

      // The offset after the last byte drawn; null while nothing is.
      let cursor: number | null = null;
      // The size last told to the shell, so the same one is not sent twice.
      let sent = "";
      let sizeTimer: ReturnType<typeof setTimeout> | null = null;
      const tellSize = () => {
        if (sizeTimer) clearTimeout(sizeTimer);
        sizeTimer = setTimeout(() => {
          const size = shellSize(t.cols, t.rows);
          const now = live.current;
          if (!size || !now?.open) return;
          const key = size.cols + "x" + size.rows;
          if (key === sent || (now.cols === size.cols && now.rows === size.rows)) return;
          sent = key;
          writes.chatTerminalResize(id, size.cols, size.rows).catch((e: unknown) => {
            // No shell any more (409): the stream says so by itself.
            sent = "";
            if (!(e instanceof ApiError && e.status === 409)) showApiError(e, "The shell was not told its new size.");
          });
        }, 150);
      };
      const refit = () => {
        if (!box.clientWidth || !box.clientHeight) return;
        try {
          fit.fit();
        } catch {
          // not laid out yet: the next resize fits it
        }
      };
      const resized = t.onResize(tellSize);
      const watcher = new ResizeObserver(() => requestAnimationFrame(refit));
      watcher.observe(box);
      refit();

      const keys = createTyper(
        (data) => writes.chatTerminalInput(id, data),
        (e) => {
          // Typed into a shell that just ended: the stream shows that, no toast on top.
          if (!(e instanceof ApiError && e.status === 409)) showApiError(e, "What you typed did not reach the shell.");
        },
      );
      typer.current = keys;
      const typed = t.onData((d) => {
        if (live.current?.open) keys.type(d);
      });
      const binary = t.onBinary((d) => {
        if (live.current?.open) keys.binary(d);
      });

      dispose = () => {
        if (sizeTimer) clearTimeout(sizeTimer);
        watcher.disconnect();
        resized.dispose();
        typed.dispose();
        binary.dispose();
        typer.current = null;
        term.current = null;
        t.dispose();
      };
      setReady(true);

      const say = (s: TerminalState | null) => {
        live.current = s;
        setState(s);
        told.current?.(s);
      };
      let asked = false;
      const handle = (event: string, data: unknown) => {
        if (event === "state") {
          const s = data as TerminalState;
          // The hub started over: its offsets began again, so what is drawn is stale.
          if (startedOver(cursor, s)) {
            t.reset();
            cursor = null;
          }
          const was = live.current?.open;
          say(s);
          if (s.open) {
            setClosed(null);
            // A shell this view meets for the first time is told this
            // terminal's size. Not on every state: two consoles of
            // different sizes would correct each other without end.
            if (!was) {
              sent = "";
              tellSize();
            }
          } else if (wantOpen.current && !asked) {
            // The owner pressed "Open a shell" and none runs: start it, once.
            asked = true;
            void openRef.current();
          }
        } else if (event === "out") {
          // Bytes as they came: a chunk can end inside a character or an
          // escape sequence, and the terminal joins the halves itself.
          const r = takeOut(cursor, data as TerminalOut);
          if (r.reset) t.reset();
          if (r.bytes.length) t.write(r.bytes);
          cursor = r.at;
        } else if (event === "closed") {
          const end = data as TerminalClosed;
          t.write("\r\n\x1b[2m" + closedWords(end.exit) + "\x1b[0m\r\n");
          setClosed(end);
        }
      };

      // Read until this view goes; a dropped connection is picked up again
      // from the last byte drawn.
      for (let tries = 0; !signal.aborted; ) {
        try {
          const r = await fetch(chatTerminalStreamHref(id, cursor ?? undefined), { signal, headers: { accept: "text/event-stream" }, cache: "no-store" });
          // Not for this console (the team's address), or the session is gone: ask again what there is.
          if (r.status === 403 || r.status === 404) {
            say(null);
            setConnected(false);
            setAgain((n) => n + 1);
            return;
          }
          if (!r.ok || !r.body) throw new Error("stream " + r.status);
          tries = 0;
          setConnected(true);
          const reader = r.body.getReader();
          const dec = new TextDecoder();
          let buf = "";
          for (;;) {
            const { value, done } = await reader.read();
            if (done) break;
            const frames = readFrames(buf + dec.decode(value, { stream: true }));
            buf = frames.rest;
            for (const f of frames.events) handle(f.event, f.data);
          }
        } catch {
          // fall through to the retry below
        }
        if (signal.aborted) return;
        setConnected(false);
        await new Promise((ok) => setTimeout(ok, retryDelay(tries++)));
      }
    };
    void boot();

    return () => {
      stop.abort();
      dispose();
      live.current = null;
      told.current?.(null);
      setReady(false);
      setState(null);
      setConnected(false);
      setClosed(null);
    };
  }, [id, available]);

  // "Show the terminal" on the card: the terminal takes the keyboard.
  useEffect(() => {
    if (!wantFocus || !ready) return;
    term.current?.focus();
    onFocused?.();
  }, [wantFocus, ready, onFocused]);

  const press = (k: PhoneKey) => {
    const t = term.current;
    if (!live.current?.open) return;
    typer.current?.type(k.app && t?.modes.applicationCursorKeysMode ? k.app : k.send);
    t?.focus();
  };

  const running = state?.open === true;
  const none = ready && connected && state !== null && !state.open;

  return (
    <div className={cn("@container flex min-h-0 min-w-0 flex-col", fill && "flex-1", className)} data-shell>
      <div
        className={cn(
          "relative min-w-0 bg-zinc-950",
          // On a phone the tab flows in the page: a height that leaves the
          // checklist, the bar and the keys under it on one screen.
          fill ? "h-[40dvh] min-h-48 lg:h-auto lg:min-h-0 lg:flex-1" : "h-72",
          yours && running && "ring-2 ring-you/50 ring-inset",
        )}
        // A click on the edge around the text puts the keyboard in the terminal too.
        onMouseDown={(e) => {
          if (e.target === e.currentTarget) {
            e.preventDefault();
            term.current?.focus();
          }
        }}
      >
        <div ref={host} className={cn("absolute inset-x-3 inset-y-2.5", !available && "hidden")} role="group" aria-label="Shared terminal" />
        {!available ? (
          <div className="absolute inset-0 grid place-items-center px-5 text-center">
            {info ? (
              // The hub's own words for why there is no shell here, as they are.
              <p className="max-w-sm text-[13px] leading-relaxed text-zinc-300" data-shell-unavailable>
                {info.why || "There is no shell to show for this session."}
              </p>
            ) : failed ? (
              <div className="grid justify-items-center gap-2">
                <p className="max-w-sm text-[13px] leading-relaxed text-zinc-300">{failed}</p>
                <Button type="button" size="xs" variant="secondary" onClick={() => setAgain((n) => n + 1)}>
                  Try again
                </Button>
              </div>
            ) : (
              <p className="flex items-center gap-2 text-[13px] text-zinc-400">
                <LoaderCircleIcon className="size-3.5 animate-spin" aria-hidden /> {SHELL_WORDS.starting}
              </p>
            )}
          </div>
        ) : !ready ? (
          <p className="absolute inset-0 flex items-center justify-center gap-2 text-[13px] text-zinc-400">
            <LoaderCircleIcon className="size-3.5 animate-spin" aria-hidden /> {SHELL_WORDS.starting}
          </p>
        ) : null}
      </div>
      {available && none ? (
        <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1.5 border-t border-zinc-800 bg-zinc-900 px-3 py-2 text-[13px] text-zinc-200" role="status">
          <span className="min-w-0 flex-1">{closed ? closedWords(closed.exit) : SHELL_WORDS.none}</span>
          <Button type="button" size="xs" variant="secondary" disabled={opening} onClick={() => void open()}>
            {opening ? <LoaderCircleIcon className="animate-spin" aria-hidden /> : null}
            {closed ? SHELL_WORDS.again : SHELL_WORDS.open}
          </Button>
        </div>
      ) : null}
      {available && running ? (
        // All eight fit a phone 360 wide; on a narrower one the row scrolls.
        <div className="hidden min-w-0 gap-1 overflow-x-auto border-t border-zinc-800 bg-zinc-900 px-2 py-1.5 pointer-coarse:flex" role="group" aria-label="Keys your keyboard may not have">
          {PHONE_KEYS.map((k) => (
            <button
              key={k.name}
              type="button"
              aria-label={k.label}
              // The terminal keeps the keyboard, so the phone's own stays up.
              onPointerDown={(e) => e.preventDefault()}
              onClick={() => press(k)}
              className="h-9 min-w-8 flex-auto shrink-0 rounded-md border border-zinc-700 bg-zinc-800 px-1.5 font-mono text-[11px] whitespace-nowrap text-zinc-100 outline-none focus-visible:ring-2 focus-visible:ring-ring active:bg-zinc-700"
            >
              {k.name}
            </button>
          ))}
        </div>
      ) : null}
      {available ? (
        <div className="flex min-w-0 items-center gap-2 bg-zinc-900 px-3 py-1 font-mono text-[11px] text-zinc-400">
          <span className={cn("size-1.5 shrink-0 rounded-full", connected && running ? "bg-emerald-400" : "bg-zinc-600")} aria-hidden />
          <span className="min-w-0 truncate" role="status">
            {!connected ? SHELL_WORDS.lost : running ? shellFoot({ connected, front: state?.front }) : SHELL_WORDS.none}
          </span>
          {running ? <span className="ml-auto hidden min-w-0 truncate font-sans @[34rem]:inline">{SHELL_WORDS.hint}</span> : null}
          {running ? (
            <button
              type="button"
              onClick={() => setEnding(true)}
              className="ml-auto flex shrink-0 items-center gap-1 rounded px-1 py-0.5 font-sans text-zinc-400 outline-none hover:text-zinc-100 focus-visible:ring-2 focus-visible:ring-ring @[34rem]:ml-0"
            >
              <PowerIcon className="size-3" aria-hidden /> End shell
            </button>
          ) : null}
        </div>
      ) : null}
      <ConfirmDialog
        open={ending}
        onOpenChange={setEnding}
        title="End this shell?"
        description="What runs in it stops too. You or the agent can start a new one at any time."
        action="End the shell"
        dismiss="Keep it"
        destructive
        onConfirm={() => writes.chatTerminalClose(id)}
        success="The shell ended."
      />
    </div>
  );
}

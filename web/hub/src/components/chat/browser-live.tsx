"use client";

// The Browser tab on a session's shared browser: one real browser, without
// a window, that the hub runs for the session. The agent reads and drives
// it with its own tool; this shows the same page live - a picture that the
// hub sends again whenever the page changes - and passes the owner's mouse
// and keys to it, so the owner watches the agent click and can click and
// type there too (a sign-in, a password). One long-poll brings the state
// and the picture; what the owner does goes out one request at a time. The
// rules and the words live in browser-live-state.ts; this file is the view.

import { useCallback, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore } from "react";
import {
  ArrowLeftIcon,
  ArrowRightIcon,
  BotIcon,
  ExternalLinkIcon,
  GlobeIcon,
  KeyboardIcon,
  LoaderCircleIcon,
  MonitorSmartphoneIcon,
  PowerIcon,
  RotateCwIcon,
  SquareDashedMousePointerIcon,
  XIcon,
} from "lucide-react";
import { toast } from "sonner";
import { PickedList, type PickSink } from "@/components/chat/browser-picks";
import {
  LIVE_WORDS,
  SCHEMES,
  SIZES,
  addressText,
  buttonOf,
  createClicks,
  createHolder,
  createInput,
  createLatest,
  closedAfter,
  closedIds,
  createPoller,
  cursorOf,
  dialogCard,
  frameUrl,
  heldButton,
  keyEvent,
  keyFate,
  liveView,
  menuPlace,
  modifiersOf,
  pageLabel,
  pagePoint,
  pageSize,
  releasesAtOnce,
  sameSize,
  scaleWords,
  sizeChoice,
  sizeWords,
  stageBox,
  stageOf,
  wheelDelta,
  type KeyLike,
  type LiveEvent,
  type PageSize,
  type Panel,
} from "@/components/chat/browser-live-state";
import { Confirm, showApiError } from "@/components/hive/confirm";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import {
  ApiError,
  chatBrowserPoll,
  writes,
  type BrowserDialog,
  type BrowserInputAnswer,
  type BrowserPoll,
  type BrowserProbe,
  type BrowserScheme,
  type BrowserSelect,
  type ChatBrowser,
} from "@/lib/api";
import { readBrowserPick, pickLabel } from "@/lib/pick";
import { cn } from "@/lib/utils";

// The sessions whose browser the owner closed here: the tab does not start
// it again by itself, only when asked (Open, an address). Kept with the
// console's tab, so loading the console again does not start it either.
const CLOSED_KEY = "hive.browser.closed";
const ownerClosed = {
  ids(): string[] {
    try {
      return closedIds(window.sessionStorage.getItem(CLOSED_KEY));
    } catch {
      return [];
    }
  },
  has(id: string): boolean {
    return this.ids().includes(id);
  },
  set(id: string, closed: boolean) {
    try {
      window.sessionStorage.setItem(CLOSED_KEY, JSON.stringify(closedAfter(this.ids(), id, closed)));
    } catch {
      // A console that may not keep it starts the browser again on a reload; nothing else is lost.
    }
  },
};

const subscribeVisible = (cb: () => void) => {
  document.addEventListener("visibilitychange", cb);
  return () => document.removeEventListener("visibilitychange", cb);
};
const isMac = () => /mac|iphone|ipad/i.test(typeof navigator === "undefined" ? "" : navigator.platform || "");

/** A browser that was just closed is no surprise: the tab says so itself. */
const quiet = (e: unknown) => e instanceof ApiError && e.status === 409;

interface Shot extends PageSize {
  /** Counts the pictures drawn, so each new one is drawn once. */
  n: number;
}

export function LiveBrowser({
  id,
  first,
  url,
  goTo,
  onWent,
  onPage,
  sink,
}: {
  /** The session whose browser this is. */
  id: string;
  /** What the hub said there is when the tab was opened. */
  first: ChatBrowser;
  /** The tab's address: opened when no browser runs yet. */
  url: string;
  /** An address the owner asked for from outside the tab (the + menu, a link). */
  goTo?: { url: string; n: number } | null;
  onWent?: () => void;
  /** The page the browser is on, for the tab's label. */
  onPage?: (url: string) => void;
  sink?: PickSink;
}) {
  const [hold] = useState(() => createHolder<ChatBrowser>(first));
  const [state, setState] = useState<ChatBrowser>(first);
  const [shot, setShot] = useState<Shot | null>(null);
  const [panel, setPanel] = useState<Panel | null>(null);
  // The address being opened, for the bar while the browser starts; null when none is.
  const [going, setGoing] = useState<string | null>(null);
  const opening = going !== null;
  // A browser the owner closed here reads as closed after the console is
  // loaded again too, with Open under it, not as one that never ran.
  const [wasOpen, setWasOpen] = useState(() => first.open || ownerClosed.has(id));
  const [lost, setLost] = useState<"" | "retry" | "gone">("");
  const [again, setAgain] = useState(0);
  const [cursor, setCursor] = useState("default");
  const [menu, setMenu] = useState<BrowserSelect | null>(null);
  const [picking, setPicking] = useState(false);
  const [probe, setProbe] = useState<BrowserProbe | null>(null);
  const [focused, setFocused] = useState(false);
  const [closing, setClosing] = useState(false);
  const [draft, setDraft] = useState<string | null>(null);
  const visible = useSyncExternalStore(subscribeVisible, () => !document.hidden, () => true);

  const box = useRef<HTMLDivElement | null>(null);
  const stageEl = useRef<HTMLDivElement | null>(null);
  const canvas = useRef<HTMLCanvasElement | null>(null);
  const keys = useRef<HTMLTextAreaElement | null>(null);
  const picture = useRef<HTMLImageElement | null>(null);
  const input = useRef<ReturnType<typeof createInput<BrowserInputAnswer>> | null>(null);
  const prober = useRef<ReturnType<typeof createLatest<{ x: number; y: number }, BrowserProbe>> | null>(null);
  const clicks = useRef<ReturnType<typeof createClicks> | null>(null);
  const lastClicks = useRef(1);
  // A button the page was told is down: only that one is let go there. The
  // press that picks, or that puts a menu away, never reached the page.
  const pressed = useRef(false);
  const held = useRef(new Map<string, KeyLike>());
  const touch = useRef<{ x: number; y: number; moved: boolean } | null>(null);
  const opens = useRef(false);
  const tried = useRef("");
  const went = useRef(0);
  const asked = useRef<{ size: PageSize; times: number } | null>(null);
  const lastUrl = useRef(first.url || url);

  if (state.open && !wasOpen) setWasOpen(true);

  // A state from the poll or from the answer to a write; one that arrives
  // late (asked for before a newer one came) is dropped.
  const apply = useCallback((next: ChatBrowser, askedAt: number) => setState(hold.take(next, askedAt)), [hold]);
  const call = useCallback(
    async <T extends { browser: ChatBrowser }>(run: () => Promise<T>): Promise<T> => {
      const at = hold.stamp();
      const r = await run();
      apply(r.browser, at);
      return r;
    },
    [hold, apply],
  );

  const view = liveView({ state, hasFrame: !!shot, wasOpen, opening });
  const size = pageSize(panel);
  const stage = shot && panel ? stageOf(panel, shot, state.fit) : null;
  const dialog = state.open ? state.dialog : null;

  // ----- the panel's size ---------------------------------------------------------

  useEffect(() => {
    const el = box.current;
    if (!el) return;
    const measure = () => setPanel({ w: el.clientWidth, h: el.clientHeight });
    const watcher = new ResizeObserver(measure);
    watcher.observe(el);
    return () => watcher.disconnect();
  }, []);

  // A page that follows the panel is told the panel's size, a moment after
  // the panel stopped changing. The same size is asked for a few times at
  // most: a hub that answers with another one is not asked in a loop.
  const fits = state.open && state.fit;
  const pageW = state.width;
  const pageH = state.height;
  const wantW = size?.width ?? 0;
  const wantH = size?.height ?? 0;
  useEffect(() => {
    if (!fits) {
      asked.current = null;
      return;
    }
    const want = wantW && wantH ? { width: wantW, height: wantH } : null;
    if (!want || sameSize(want, { width: pageW, height: pageH })) return;
    const t = setTimeout(() => {
      const before = asked.current;
      const times = before && sameSize(before.size, want) ? before.times + 1 : 1;
      if (times > 3) return;
      asked.current = { size: want, times };
      call(() => writes.chatBrowserResize(id, { ...want, fit: true })).catch((e: unknown) => {
        if (!quiet(e)) showApiError(e, LIVE_WORDS.notReached);
      });
    }, 200);
    return () => clearTimeout(t);
  }, [id, call, fits, pageW, pageH, wantW, wantH]);

  // ----- the long-poll: the state and the picture ------------------------------------

  useEffect(() => {
    if (!visible) return;
    let newest = 0;
    let drawn = 0;
    const poller = createPoller<BrowserPoll & { at: number }>({
      ask: (version, seq, signal) => {
        const at = hold.stamp();
        return chatBrowserPoll(id, version, seq, signal).then((a) => ({ ...a, at }));
      },
      got: (a) => {
        setLost("");
        apply(a.browser, a.at);
        if (!a.browser.open) {
          picture.current = null;
          setShot(null);
          return;
        }
        const f = a.frame;
        const src = frameUrl(f);
        if (!f || !src) return;
        // Decoded off screen first, then drawn: the view never shows half a picture.
        const mine = ++newest;
        const img = new Image();
        img.onload = () => {
          if (mine < drawn) return;
          drawn = mine;
          picture.current = img;
          setShot((cur) => ({ width: f.width, height: f.height, n: (cur?.n ?? 0) + 1 }));
        };
        img.src = src;
      },
      failed: (e, tries) => {
        // The session is gone, or this console may not see its browser: no use asking again.
        if (e instanceof ApiError && (e.status === 403 || e.status === 404)) {
          setLost("gone");
          return false;
        }
        if (tries >= 1) setLost("retry");
      },
    });
    return () => poller.stop();
  }, [id, visible, again, hold, apply]);

  const shotN = shot?.n ?? 0;
  const stageW = stage?.width ?? 0;
  const stageH = stage?.height ?? 0;
  useLayoutEffect(() => {
    const c = canvas.current;
    const img = picture.current;
    if (!c || !img || !shotN || stageW < 1 || stageH < 1) return;
    const sharp = Math.min(window.devicePixelRatio || 1, 2);
    const w = Math.max(1, Math.round(stageW * sharp));
    const h = Math.max(1, Math.round(stageH * sharp));
    if (c.width !== w) c.width = w;
    if (c.height !== h) c.height = h;
    c.getContext("2d")?.drawImage(img, 0, 0, w, h);
  }, [shotN, stageW, stageH]);

  // ----- what the owner does ---------------------------------------------------------

  useEffect(() => {
    const made = createInput<BrowserInputAnswer>((events) => writes.chatBrowserInput(id, events), {
      answered: (a) => {
        if (a.cursor) setCursor(cursorOf(a.cursor));
        if (a.select) setMenu(a.select);
        // What the page copied goes to the owner's clipboard; a browser that refuses is left alone.
        if (a.copied) void navigator.clipboard?.writeText(a.copied).catch(() => {});
      },
      failed: (e) => {
        if (!quiet(e)) showApiError(e, LIVE_WORDS.notReached);
      },
    });
    const point = createLatest<{ x: number; y: number }, BrowserProbe>(
      (p) => writes.chatBrowserProbe(id, p.x, p.y),
      (a) => setProbe(a.rect ? a : null),
    );
    input.current = made;
    prober.current = point;
    clicks.current = createClicks();
    return () => {
      made.stop();
      point.stop();
      input.current = null;
      prober.current = null;
    };
  }, [id]);

  const send = (...events: LiveEvent[]) => input.current?.push(...events);

  const open = useCallback(
    async (to: string) => {
      if (opens.current) return;
      opens.current = true;
      setGoing(to);
      ownerClosed.set(id, false);
      try {
        // A browser that is not running yet starts as large as the panel; one that runs keeps its size.
        const start = hold.now()?.open ? {} : { ...(pageSize(box.current ? { w: box.current.clientWidth, h: box.current.clientHeight } : null) ?? {}), fit: true };
        await call(() => writes.chatBrowserOpen(id, { ...(to ? { url: to } : {}), ...start }));
      } catch (e) {
        showApiError(e, "The page could not be opened.");
      } finally {
        opens.current = false;
        setGoing(null);
      }
    },
    [id, hold, call],
  );

  // An address asked for from outside (the + menu, a link in the chat): the
  // one browser goes there. Told once: the canvas forgets it when it is taken.
  const goUrl = goTo?.url ?? "";
  const goN = goTo?.n ?? 0;
  useEffect(() => {
    if (!goN || goN === went.current) return;
    went.current = goN;
    onWent?.();
    if (!goUrl) return;
    tried.current = goUrl;
    void open(goUrl);
  }, [goN, goUrl, open, onWent]);

  // No browser runs and the tab has an address (a dev server the agent
  // started): open it there, once, unless the owner closed the browser.
  const isOpen = state.open;
  useEffect(() => {
    if (isOpen || !url || tried.current === url || ownerClosed.has(id)) return;
    tried.current = url;
    void open(url);
  }, [id, isOpen, url, open]);

  // The tab is named after the page the browser is on.
  const pageUrl = state.open ? state.url : "";
  useEffect(() => {
    if (!pageUrl) return;
    lastUrl.current = pageUrl;
    onPage?.(pageUrl);
  }, [pageUrl, onPage]);

  const write = (run: () => Promise<{ browser: ChatBrowser }>) => {
    call(run).catch((e: unknown) => {
      if (!quiet(e)) showApiError(e, LIVE_WORDS.notReached);
    });
  };

  const stopPicking = () => {
    setPicking(false);
    setProbe(null);
    prober.current?.drop();
  };

  // Esc stops picking wherever the keyboard is.
  useEffect(() => {
    if (!picking) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      setPicking(false);
      setProbe(null);
      prober.current?.drop();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [picking]);

  const pick = async (p: { x: number; y: number }) => {
    stopPicking();
    try {
      const r = await writes.chatBrowserPick(id, p.x, p.y);
      const found = readBrowserPick(r.pick);
      if (!found || !sink) return;
      sink.add(found);
      toast.success("Picked " + pickLabel(found) + ". Say what to change.");
    } catch (e) {
      if (e instanceof ApiError && e.status === 404) toast("Nothing is there. Press Pick and point at something on the page.");
      else if (!quiet(e)) showApiError(e, LIVE_WORDS.notReached);
    }
  };

  const at = (e: { clientX: number; clientY: number }) => {
    const el = stageEl.current;
    return el && shot ? pagePoint(e.clientX, e.clientY, el.getBoundingClientRect(), shot) : null;
  };

  const pointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    const p = at(e);
    if (!p) return;
    if (e.pointerType === "touch") {
      touch.current = { x: e.clientX, y: e.clientY, moved: false };
      e.currentTarget.setPointerCapture(e.pointerId);
      return;
    }
    e.preventDefault();
    keys.current?.focus({ preventScroll: true });
    if (menu) return setMenu(null);
    if (picking) return void pick(p);
    if (dialog) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    const button = buttonOf(e.button);
    const n = clicks.current?.(p.x, p.y, button) ?? 1;
    lastClicks.current = n;
    pressed.current = true;
    send({ type: "mouse", action: "down", x: p.x, y: p.y, button, clicks: n, modifiers: modifiersOf(e) });
  };

  const pointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    const p = at(e);
    if (!p) return;
    if (e.pointerType === "touch") {
      // A finger that moves scrolls the page; one that does not is a tap.
      const t = touch.current;
      if (!t || !stage) return;
      const dx = e.clientX - t.x;
      const dy = e.clientY - t.y;
      if (!t.moved && Math.hypot(dx, dy) < 8) return;
      touch.current = { x: e.clientX, y: e.clientY, moved: true };
      if (!dialog && !picking) send({ type: "wheel", x: p.x, y: p.y, dx: Math.round(-dx / stage.scale), dy: Math.round(-dy / stage.scale), modifiers: 0 });
      return;
    }
    if (picking) {
      if (p.inside) prober.current?.ask({ x: p.x, y: p.y });
      return;
    }
    if (dialog || menu || (!p.inside && !e.buttons)) return;
    send({ type: "mouse", action: "move", x: p.x, y: p.y, button: heldButton(e.buttons), clicks: 0, modifiers: modifiersOf(e) });
  };

  const pointerUp = (e: React.PointerEvent<HTMLDivElement>) => {
    const p = at(e);
    if (!p) return;
    if (e.pointerType === "touch") {
      const t = touch.current;
      touch.current = null;
      if (!t || t.moved) return;
      if (menu) return setMenu(null);
      if (picking) return void pick(p);
      if (dialog) return;
      const tap = { x: p.x, y: p.y, modifiers: 0 };
      send({ type: "mouse", action: "move", ...tap, button: "none", clicks: 0 }, { type: "mouse", action: "down", ...tap, button: "left", clicks: 1 }, { type: "mouse", action: "up", ...tap, button: "left", clicks: 1 });
      return;
    }
    if (!pressed.current) return;
    pressed.current = false;
    send({ type: "mouse", action: "up", x: p.x, y: p.y, button: buttonOf(e.button), clicks: lastClicks.current, modifiers: modifiersOf(e) });
  };

  // The wheel scrolls the page, not the console: that takes a listener that
  // may say so, which React's own is not.
  const wheelFor = useRef<{ shot: Shot; scale: number; off: boolean } | null>(null);
  useEffect(() => {
    wheelFor.current = shot && stage ? { shot, scale: stage.scale, off: !!dialog || !!menu || picking } : null;
  });
  const showing = view === "page";
  useEffect(() => {
    const el = stageEl.current;
    if (!el || !showing) return;
    const onWheel = (e: WheelEvent) => {
      const now = wheelFor.current;
      // A pinch (Ctrl held) zooms the console, as it does everywhere.
      if (!now || e.ctrlKey) return;
      e.preventDefault();
      if (now.off) return;
      const p = pagePoint(e.clientX, e.clientY, el.getBoundingClientRect(), now.shot);
      const d = wheelDelta(e, now.scale, now.shot);
      if (d.dx || d.dy) input.current?.push({ type: "wheel", x: p.x, y: p.y, dx: d.dx, dy: d.dy, modifiers: modifiersOf(e) });
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, [showing]);

  const keyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === "Escape" && menu) {
      e.preventDefault();
      return setMenu(null);
    }
    if (picking || dialog) return;
    const k = e.nativeEvent;
    const mac = isMac();
    // The console's own chords stay the console's; a paste arrives as text.
    if (keyFate(k, mac) !== "page") return;
    e.preventDefault();
    send(keyEvent(k, "down"));
    if (releasesAtOnce(k, mac)) send(keyEvent(k, "up"));
    else held.current.set(k.code || k.key, { key: k.key, code: k.code, keyCode: k.keyCode, altKey: k.altKey, ctrlKey: k.ctrlKey, metaKey: k.metaKey, shiftKey: k.shiftKey });
  };

  const keyUp = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    const k = e.nativeEvent;
    if (!held.current.delete(k.code || k.key)) return;
    e.preventDefault();
    send(keyEvent(k, "up"));
  };

  // The keyboard goes elsewhere: no key stays down for the page.
  const blurred = () => {
    setFocused(false);
    for (const k of held.current.values()) send(keyEvent(k, "up"));
    held.current.clear();
  };

  const typed = (text: string) => {
    if (text && !dialog && !picking) send({ type: "text", text });
  };

  const submit = (e: React.FormEvent) => {
    e.preventDefault();
    const to = (draft ?? address).trim();
    setDraft(null);
    if (!to) return;
    tried.current = to;
    void open(to);
  };

  const resize = (choice: string) => {
    const c = SIZES.find((s) => s.id === choice);
    if (!c) return;
    asked.current = null;
    const next = c.width && c.height ? { width: c.width, height: c.height, fit: false } : { ...(size ?? { width: state.width, height: state.height }), fit: true };
    write(() => writes.chatBrowserResize(id, next));
  };

  // With no browser running the field keeps the tab's own address (the page it was on), so Enter opens it again.
  const address = draft ?? (going !== null && !state.open ? going : addressText(state.open ? state.url : url));
  const chosen = sizeChoice(state);
  const mark = probe?.rect && stage ? stageBox(probe.rect, stage.scale) : null;
  const place = menu && stage ? menuPlace(menu, stage, menu.options.length) : null;

  return (
    <>
      <form className="@container flex min-w-0 flex-wrap items-center gap-1 border-b px-2 py-1.5" onSubmit={submit}>
        <Button type="button" size="icon-xs" variant="ghost" className="shrink-0" disabled={!state.open || !state.can_back} onClick={() => write(() => writes.chatBrowserNav(id, "back"))} aria-label="Go back" title="Back">
          <ArrowLeftIcon />
        </Button>
        <Button type="button" size="icon-xs" variant="ghost" className="shrink-0" disabled={!state.open || !state.can_forward} onClick={() => write(() => writes.chatBrowserNav(id, "forward"))} aria-label="Go forward" title="Forward">
          <ArrowRightIcon />
        </Button>
        <Button
          type="button"
          size="icon-xs"
          variant="ghost"
          className="shrink-0"
          disabled={!state.open}
          onClick={() => write(() => writes.chatBrowserNav(id, state.loading ? "stop" : "reload"))}
          aria-label={state.loading ? "Stop loading the page" : "Reload the page"}
          title={state.loading ? "Stop" : "Reload"}
        >
          {state.loading ? <XIcon /> : <RotateCwIcon />}
        </Button>
        <Input
          value={address}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={() => setDraft(null)}
          onFocus={(e) => e.currentTarget.select()}
          aria-label="Address"
          placeholder="localhost:3000"
          spellCheck={false}
          autoComplete="off"
          autoCapitalize="off"
          // Only a tab with nothing to open asks for an address; one that is about to open its page leaves the keyboard where it is.
          autoFocus={view === "empty" && !url}
          title={state.open && state.title ? state.title : undefined}
          className="order-last h-7 min-w-0 basis-full rounded-md bg-background px-2 font-mono text-xs @[26rem]:order-none @[26rem]:flex-1 @[26rem]:basis-0"
        />
        <span className="flex-1 @[26rem]:hidden" aria-hidden />
        {sink && state.open ? (
          <Button
            type="button"
            size="xs"
            variant={picking ? "default" : "outline"}
            onClick={() => (picking ? stopPicking() : setPicking(true))}
            disabled={!showing && !picking}
            aria-pressed={picking}
            aria-label={picking ? "Stop picking" : "Pick an element on the page"}
            title="Pick an element: point at one on the page and click it. Esc stops."
            className="shrink-0"
          >
            <SquareDashedMousePointerIcon />
            {picking ? "Picking…" : "Pick"}
          </Button>
        ) : null}
        {state.open && state.url ? (
          <Button asChild size="icon-xs" variant="ghost" className="shrink-0">
            <a href={state.url} target="_blank" rel="noreferrer noopener" aria-label="Open in a new tab" title="Open in a new tab">
              <ExternalLinkIcon />
            </a>
          </Button>
        ) : null}
        {state.open ? (
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <Button type="button" size="icon-xs" variant="ghost" className="shrink-0" aria-label="Page size and colours" title={"Page size and colours" + (state.engine ? " · " + state.engine : "")}>
                <MonitorSmartphoneIcon />
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" sideOffset={6} collisionPadding={12} className="w-60 rounded-xl p-1.5 shadow-pop">
              <DropdownMenuLabel className="px-2.5 py-1.5 text-xs font-medium text-muted-foreground">Page size</DropdownMenuLabel>
              <DropdownMenuRadioGroup aria-label="Page size" value={chosen} onValueChange={resize}>
                {SIZES.map((s) => (
                  <DropdownMenuRadioItem key={s.id} value={s.id} className="min-h-8 gap-2.5 rounded-lg py-1.5 pl-2.5">
                    {s.label}
                    {s.width && s.height ? <span className="ml-auto pr-6 text-xs text-muted-foreground tnum">{sizeWords({ width: s.width, height: s.height })}</span> : null}
                  </DropdownMenuRadioItem>
                ))}
              </DropdownMenuRadioGroup>
              {chosen === "other" ? <p className="px-2.5 pt-1 pb-1.5 text-xs text-muted-foreground tnum">Now {sizeWords(state)}, set by the agent.</p> : null}
              <DropdownMenuSeparator />
              <DropdownMenuLabel className="px-2.5 py-1.5 text-xs font-medium text-muted-foreground">Page colours</DropdownMenuLabel>
              <DropdownMenuRadioGroup
                aria-label="Page colours"
                value={state.scheme ?? "auto"}
                onValueChange={(v) => write(() => writes.chatBrowserResize(id, { width: state.width, height: state.height, fit: state.fit, scheme: v as BrowserScheme }))}
              >
                {SCHEMES.map((s) => (
                  <DropdownMenuRadioItem key={s.id} value={s.id} className="min-h-8 gap-2.5 rounded-lg py-1.5 pl-2.5">
                    {s.label}
                  </DropdownMenuRadioItem>
                ))}
              </DropdownMenuRadioGroup>
            </DropdownMenuContent>
          </DropdownMenu>
        ) : null}
        {state.open ? (
          <Button type="button" size="icon-xs" variant="ghost" className="shrink-0" onClick={() => setClosing(true)} aria-label="Close the browser" title="Close the browser">
            <PowerIcon />
          </Button>
        ) : null}
      </form>
      <Confirm
        open={closing}
        onOpenChange={setClosing}
        title={LIVE_WORDS.closeTitle}
        description={LIVE_WORDS.closeBody}
        action={LIVE_WORDS.closeAction}
        dismiss={LIVE_WORDS.closeKeep}
        destructive
        onConfirm={async () => {
          await call(() => writes.chatBrowserClose(id));
          ownerClosed.set(id, true);
          stopPicking();
          setMenu(null);
        }}
        success={LIVE_WORDS.closeDone}
      />
      {state.open && state.tabs.length > 1 ? (
        <div className="scroll-thin flex min-w-0 items-center gap-1 overflow-x-auto border-b px-2 py-1" role="tablist" aria-label="Pages open in this browser">
          {state.tabs.map((t) => (
            <span key={t.id} className={cn("flex max-w-52 min-w-0 shrink-0 items-center rounded-md border text-xs", t.current ? "border-border bg-muted text-foreground" : "border-transparent text-muted-foreground hover:bg-muted/60")}>
              <button
                type="button"
                role="tab"
                aria-selected={t.current}
                title={t.url}
                onClick={() => (t.current ? undefined : write(() => writes.chatBrowserTab(id, t.id)))}
                className="min-w-0 truncate rounded-md py-1 pr-1 pl-2 outline-none focus-visible:ring-2 focus-visible:ring-ring"
              >
                {pageLabel(t)}
              </button>
              <button
                type="button"
                onClick={() => write(() => writes.chatBrowserTab(id, t.id, true))}
                aria-label={"Close " + pageLabel(t)}
                title="Close this page"
                className="mr-0.5 rounded p-0.5 text-muted-foreground outline-none hover:bg-background hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
              >
                <XIcon className="size-3" />
              </button>
            </span>
          ))}
        </div>
      ) : null}
      <PickedList sink={sink} />
      <div className="relative h-0.5 shrink-0 overflow-hidden" aria-hidden>
        {state.open && state.loading ? (
          <span className="absolute inset-0 bg-primary/25">
            <span className="absolute inset-y-0 left-0 w-2/5 bg-primary" style={{ transform: "translateX(-100%)", animation: "browser-load 1.1s ease-in-out infinite" }} />
          </span>
        ) : null}
      </div>
      <div ref={box} className={cn("relative min-h-[24rem] min-w-0 flex-1 overflow-hidden bg-muted/40 lg:min-h-[20rem]", "max-h-[70dvh] lg:max-h-none")} data-browser-live={view}>
        {view === "page" && stage ? (
          <div
            ref={stageEl}
            className={cn("absolute touch-none overflow-hidden bg-white select-none", !state.fit && "shadow-card ring-1 ring-border", focused && "outline-2 -outline-offset-2 outline-primary/50")}
            style={{ left: stage.left, top: stage.top, width: stage.width, height: stage.height, cursor: picking ? "crosshair" : cursor }}
            onPointerDown={pointerDown}
            onPointerMove={pointerMove}
            onPointerUp={pointerUp}
            onPointerCancel={() => (touch.current = null)}
            onPointerLeave={() => {
              if (!picking) return;
              setProbe(null);
              prober.current?.drop();
            }}
            onContextMenu={(e) => e.preventDefault()}
          >
            <canvas ref={canvas} className="block size-full" role="img" aria-label={"The page" + (state.title ? ": " + state.title : "")} />
            {/* Takes the keyboard for the page: keys, a paste and what an input method puts together. */}
            <textarea
              ref={keys}
              aria-label="The page. What you type here goes to it."
              className="pointer-events-none absolute top-0 left-0 size-px resize-none overflow-hidden border-0 p-0 text-[16px] opacity-0 outline-none"
              autoCapitalize="off"
              autoCorrect="off"
              autoComplete="off"
              spellCheck={false}
              onFocus={() => setFocused(true)}
              onBlur={blurred}
              onKeyDown={keyDown}
              onKeyUp={keyUp}
              onPaste={(e) => {
                e.preventDefault();
                typed(e.clipboardData.getData("text/plain"));
              }}
              onCompositionEnd={(e) => {
                typed(e.data);
                e.currentTarget.value = "";
              }}
              onInput={(e) => {
                if ((e.nativeEvent as InputEvent).isComposing) return;
                const text = e.currentTarget.value;
                e.currentTarget.value = "";
                typed(text);
              }}
            />
            {mark && picking ? (
              <span className="pointer-events-none absolute rounded-[3px] bg-primary/10 ring-2 ring-primary" style={{ left: mark.x, top: mark.y, width: mark.w, height: mark.h }} data-browser-probe>
                {probe?.label ? (
                  <span className={cn("absolute left-0 max-w-64 truncate rounded bg-primary px-1.5 py-0.5 font-mono text-[11px] leading-tight whitespace-nowrap text-primary-foreground", mark.y > 26 ? "bottom-full mb-1" : "top-full mt-1")}>
                    {probe.label}
                  </span>
                ) : null}
              </span>
            ) : null}
            {menu && place ? (
              <ul
                role="listbox"
                aria-label="Choices"
                className="pop scroll-thin absolute z-10 overflow-y-auto rounded-lg border bg-popover p-1 text-[13px] text-popover-foreground shadow-pop"
                style={{ left: place.left, top: place.top, bottom: place.bottom, width: place.width, maxHeight: place.maxHeight, cursor: "default" }}
                onPointerDown={(e) => e.stopPropagation()}
                onPointerUp={(e) => e.stopPropagation()}
                onPointerMove={(e) => e.stopPropagation()}
                onKeyDown={(e) => {
                  if (e.key === "Escape") setMenu(null);
                }}
              >
                {menu.options.map((o, i) => (
                  <li key={o.value + ":" + i} role="presentation">
                    <button
                      type="button"
                      role="option"
                      aria-selected={o.selected}
                      disabled={o.disabled}
                      autoFocus={o.selected}
                      onClick={() => {
                        const ref = menu.ref;
                        setMenu(null);
                        writes.chatBrowserSelect(id, ref, o.value).catch((e: unknown) => {
                          if (!quiet(e)) showApiError(e, LIVE_WORDS.notReached);
                        });
                      }}
                      className={cn(
                        "flex min-h-7 w-full items-center rounded-md px-2 py-1 text-left outline-none hover:bg-accent hover:text-accent-foreground focus-visible:bg-accent focus-visible:text-accent-foreground disabled:pointer-events-none disabled:opacity-50",
                        o.selected && "font-medium",
                      )}
                    >
                      <span className="min-w-0 truncate">{o.label || o.value}</span>
                    </button>
                  </li>
                ))}
              </ul>
            ) : null}
          </div>
        ) : null}
        {view === "page" ? (
          // One row along the foot of the page, so nothing of Hive's lies over the page's own head:
          // the keyboard button (touch), who is using the page, and the size it is drawn at.
          <div className="pointer-events-none absolute inset-x-2 bottom-2 flex items-end gap-2">
            <span className="flex flex-1 justify-start">
              {!dialog ? (
                <button
                  type="button"
                  onClick={() => keys.current?.focus({ preventScroll: true })}
                  className="pointer-events-auto hidden items-center gap-1 rounded-md border bg-card/95 px-2 py-1 text-xs text-foreground shadow-card pointer-coarse:flex"
                >
                  <KeyboardIcon className="size-3.5" aria-hidden /> Keyboard
                </button>
              ) : null}
            </span>
            <span className="flex min-w-0" aria-live="polite">
              {state.agent ? (
                <span className="flex min-w-0 items-center gap-1.5 rounded-full border bg-card/95 px-2.5 py-1 text-xs text-muted-foreground shadow-card" data-browser-agent>
                  <BotIcon className="size-3.5 shrink-0 text-foreground" aria-hidden /> <span className="truncate">{LIVE_WORDS.agent}</span>
                </span>
              ) : null}
            </span>
            <span className="flex flex-1 justify-end">
              {stage && !state.fit ? <span className="rounded-md border bg-card/90 px-1.5 py-0.5 text-[11px] whitespace-nowrap text-muted-foreground tnum">{scaleWords(state, stage.scale)}</span> : null}
            </span>
          </div>
        ) : null}
        {view === "page" && picking ? (
          <div className="pointer-events-none absolute inset-x-0 top-0 flex justify-center px-2 pt-2" aria-live="polite">
            <span className="pop rounded-full border border-primary/40 bg-card/95 px-3 py-1 text-xs font-medium text-foreground shadow-pop">{LIVE_WORDS.picking}</span>
          </div>
        ) : null}
        {view === "wait" || view === "opening" ? (
          <p className="absolute inset-0 flex items-center justify-center gap-2 px-6 text-center text-[13px] text-muted-foreground" role="status">
            <LoaderCircleIcon className="size-3.5 animate-spin" aria-hidden /> {view === "wait" ? LIVE_WORDS.wait : LIVE_WORDS.opening}
          </p>
        ) : null}
        {view === "empty" || view === "closed" ? (
          <div className="absolute inset-0 grid content-center justify-items-center gap-2 overflow-auto bg-card px-6 py-8 text-center">
            <GlobeIcon className="size-[18px] text-muted-foreground" aria-hidden />
            <p className="max-w-sm text-sm font-medium text-foreground">{view === "empty" ? LIVE_WORDS.empty : LIVE_WORDS.closed}</p>
            <p className="max-w-sm text-sm leading-relaxed text-muted-foreground">{view === "empty" ? LIVE_WORDS.emptyHint : LIVE_WORDS.closedHint}</p>
            {view === "closed" ? (
              <Button type="button" size="xs" variant="secondary" className="mt-1" onClick={() => void open(lastUrl.current)}>
                {LIVE_WORDS.open}
              </Button>
            ) : null}
          </div>
        ) : null}
        {dialog ? <DialogCard key={dialog.kind + "|" + dialog.message + "|" + state.version} dialog={dialog} url={state.url} onAnswer={(accept, text) => write(() => writes.chatBrowserDialog(id, accept, text))} /> : null}
        {lost ? (
          <div className="absolute inset-x-0 bottom-0 flex min-w-0 flex-wrap items-center justify-center gap-x-3 gap-y-1 border-t bg-card/95 px-3 py-1.5 text-[13px] text-foreground" role="status">
            <span>{LIVE_WORDS.unreachable}</span>
            {lost === "gone" ? (
              <Button
                type="button"
                size="xs"
                variant="secondary"
                onClick={() => {
                  setLost("");
                  setAgain((n) => n + 1);
                }}
              >
                {LIVE_WORDS.again}
              </Button>
            ) : (
              <span className="flex items-center gap-1.5 text-muted-foreground">
                <LoaderCircleIcon className="size-3.5 animate-spin" aria-hidden /> Trying again
              </span>
            )}
          </div>
        ) : null}
      </div>
    </>
  );
}

// The page asks something itself (an alert, a yes or no, a prompt, "leave
// this page?") and nothing else on it works until it is answered: a card
// over the picture, with the page's words and its buttons.
function DialogCard({ dialog, url, onAnswer }: { dialog: BrowserDialog; url: string; onAnswer: (accept: boolean, text?: string) => void }) {
  const card = dialogCard(dialog, url);
  const [text, setText] = useState(card.field ?? "");
  const [sent, setSent] = useState(false);
  const answer = (accept: boolean) => {
    if (sent) return;
    setSent(true);
    onAnswer(accept, accept && card.field !== undefined ? text : undefined);
  };
  return (
    <div className="absolute inset-0 z-20 grid place-items-center overflow-auto bg-background/55 p-4" data-browser-dialog>
      <form
        role="alertdialog"
        aria-label={card.title}
        className="pop grid w-full max-w-sm gap-3 rounded-xl border bg-card p-4 text-left shadow-pop"
        onSubmit={(e) => {
          e.preventDefault();
          answer(true);
        }}
        onKeyDown={(e) => {
          if (e.key !== "Escape") return;
          e.preventDefault();
          answer(!card.cancel);
        }}
      >
        <p className="text-xs font-medium text-muted-foreground">{card.title}</p>
        <p className="max-h-48 overflow-auto text-sm leading-relaxed whitespace-pre-wrap text-foreground anywhere">{card.message}</p>
        {card.field !== undefined ? <Input value={text} onChange={(e) => setText(e.target.value)} aria-label="Your answer" autoFocus className="h-8 text-sm" /> : null}
        <div className="flex flex-wrap justify-end gap-2">
          {card.cancel ? (
            <Button type="button" size="sm" variant="outline" disabled={sent} onClick={() => answer(false)}>
              {card.cancel}
            </Button>
          ) : null}
          <Button type="submit" size="sm" disabled={sent} autoFocus={card.field === undefined}>
            {card.ok}
          </Button>
        </div>
      </form>
    </div>
  );
}

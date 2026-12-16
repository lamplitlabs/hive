// The rules and words of the live Browser tab: where the page's picture sits
// in the panel, how a point on it becomes a point on the page, which keys
// go to the page and which stay with the console, how the owner's mouse and
// keys travel (one request at a time, what happens meanwhile batched in
// order), how the one long-poll is kept going, and what the tab says. Pure:
// no React and no "@/" imports, so browser-live-state.test.mjs drives it
// under node --test. components/chat/browser-live.tsx draws it.

// ----- sizes ----------------------------------------------------------------------

export interface Panel {
  w: number;
  h: number;
}
export interface PageSize {
  width: number;
  height: number;
}

// The hub keeps a page inside these (browser/resize).
const MIN_W = 320;
const MAX_W = 2560;
const MIN_H = 240;
const MAX_H = 1600;

const clamp = (n: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, n));

/** The page size to ask for a panel: whole pixels inside the hub's limits; null for a panel that is not laid out yet. */
export function pageSize(panel: Panel | null | undefined): PageSize | null {
  if (!panel || !Number.isFinite(panel.w) || !Number.isFinite(panel.h)) return null;
  if (panel.w < 2 || panel.h < 2) return null;
  return { width: clamp(Math.floor(panel.w), MIN_W, MAX_W), height: clamp(Math.floor(panel.h), MIN_H, MAX_H) };
}

/** Whether the page has the size the panel wants (so no resize is sent). */
export function sameSize(a: PageSize | null, b: PageSize | null): boolean {
  return !!a && !!b && a.width === b.width && a.height === b.height;
}

export interface Stage {
  left: number;
  top: number;
  width: number;
  height: number;
  /** Panel pixels per page pixel. */
  scale: number;
}

// Where the picture sits in the panel: as large as fits, in the middle. A
// page of a chosen size (`fit` false) is scaled down to fit and never up; a
// page that follows the panel fills it, also for the moment its new size is
// still on the way.
export function stageOf(panel: Panel, page: PageSize, fit: boolean): Stage {
  if (page.width <= 0 || page.height <= 0 || panel.w <= 0 || panel.h <= 0) return { left: 0, top: 0, width: 0, height: 0, scale: 1 };
  const fill = Math.min(panel.w / page.width, panel.h / page.height);
  const scale = fit ? fill : Math.min(1, fill);
  const width = page.width * scale;
  const height = page.height * scale;
  return { left: Math.max(0, (panel.w - width) / 2), top: Math.max(0, (panel.h - height) / 2), width, height, scale };
}

export interface Box {
  x: number;
  y: number;
  w: number;
  h: number;
}

/** A point of the window as a point of the page; `inside` is false beyond the picture's edge (the point is then the nearest one on it). */
export function pagePoint(clientX: number, clientY: number, rect: { left: number; top: number; width: number; height: number }, page: PageSize): { x: number; y: number; inside: boolean } {
  if (rect.width <= 0 || rect.height <= 0) return { x: 0, y: 0, inside: false };
  const x = ((clientX - rect.left) / rect.width) * page.width;
  const y = ((clientY - rect.top) / rect.height) * page.height;
  const inside = x >= 0 && y >= 0 && x < page.width && y < page.height;
  return { x: Math.round(clamp(x, 0, page.width - 1)), y: Math.round(clamp(y, 0, page.height - 1)), inside };
}

/** A box of the page as a box of the stage. */
export function stageBox(box: Box, scale: number): Box {
  return { x: box.x * scale, y: box.y * scale, w: box.w * scale, h: box.h * scale };
}

// Where a list's choices are drawn: under its box, or above when there is
// more room there; as wide as the box and never narrower than is readable.
export function menuPlace(box: Box, stage: { width: number; height: number; scale: number }, rows: number): { left: number; top?: number; bottom?: number; width: number; maxHeight: number } {
  const b = stageBox(box, stage.scale);
  const width = Math.min(Math.max(b.w, 176), Math.max(176, stage.width));
  const left = clamp(b.x, 0, Math.max(0, stage.width - width));
  const wanted = rows * 30 + 10;
  const below = stage.height - (b.y + b.h) - 6;
  const above = b.y - 6;
  if (below >= Math.min(wanted, 150) || below >= above) return { left, top: b.y + b.h + 2, width, maxHeight: Math.max(90, Math.min(wanted, below)) };
  return { left, bottom: stage.height - b.y + 2, width, maxHeight: Math.max(90, Math.min(wanted, above)) };
}

// ----- the picture ---------------------------------------------------------------

const PICTURES = new Set(["image/jpeg", "image/png", "image/webp", "image/svg+xml"]);

/** The picture as an address the page can show; "" for anything that is not a picture. */
export function frameUrl(frame: { mime: string; data: string } | null | undefined): string {
  if (!frame || !PICTURES.has(frame.mime) || !frame.data) return "";
  return "data:" + frame.mime + ";base64," + frame.data;
}

// ----- the mouse -----------------------------------------------------------------

export type MouseButton = "left" | "right" | "middle" | "none";

export type LiveEvent =
  | { type: "mouse"; action: "move" | "down" | "up"; x: number; y: number; button: MouseButton; clicks: number; modifiers: number }
  | { type: "wheel"; x: number; y: number; dx: number; dy: number; modifiers: number }
  | { type: "key"; action: "down" | "up"; key: string; code: string; key_code: number; text: string; modifiers: number; repeat: boolean }
  | { type: "text"; text: string };

interface Held {
  altKey: boolean;
  ctrlKey: boolean;
  metaKey: boolean;
  shiftKey: boolean;
}

/** The modifier keys held, as the hub counts them: Alt 1, Ctrl 2, Meta 4, Shift 8. */
export function modifiersOf(e: Held): number {
  return (e.altKey ? 1 : 0) | (e.ctrlKey ? 2 : 0) | (e.metaKey ? 4 : 0) | (e.shiftKey ? 8 : 0);
}

/** The button held while the pointer moves, from a pointer's `buttons` bits; "none" for a bare move. */
export function heldButton(buttons: number): MouseButton {
  return buttons & 1 ? "left" : buttons & 2 ? "right" : buttons & 4 ? "middle" : "none";
}

/** A pointer's button number as its name. */
export function buttonOf(button: number): MouseButton {
  return button === 0 ? "left" : button === 1 ? "middle" : button === 2 ? "right" : "none";
}

// How many presses in a row this one is: a second within half a second and
// a few pixels of the first is a double click, a third a triple.
export function createClicks(now: () => number = Date.now) {
  let last = { at: -1e9, x: 0, y: 0, button: "none" as MouseButton, n: 0 };
  return (x: number, y: number, button: MouseButton): number => {
    const t = now();
    const again = button === last.button && t - last.at <= 500 && Math.abs(x - last.x) <= 5 && Math.abs(y - last.y) <= 5;
    last = { at: t, x, y, button, n: again ? (last.n % 3) + 1 : 1 };
    return last.n;
  };
}

// What the wheel moved, in page pixels: a mouse wheel counts lines, a
// trackpad pixels of the screen (more of the page when it is drawn smaller).
export function wheelDelta(e: { deltaX: number; deltaY: number; deltaMode: number }, scale: number, page: PageSize): { dx: number; dy: number } {
  const unit = e.deltaMode === 1 ? 40 : e.deltaMode === 2 ? page.height : 1 / (scale > 0 ? scale : 1);
  return { dx: Math.round(e.deltaX * unit), dy: Math.round(e.deltaY * unit) };
}

const CURSORS = new Set([
  "default", "pointer", "text", "vertical-text", "wait", "progress", "help", "move", "grab", "grabbing", "crosshair", "not-allowed", "no-drop", "copy", "alias", "cell", "zoom-in", "zoom-out", "all-scroll",
  "col-resize", "row-resize", "n-resize", "e-resize", "s-resize", "w-resize", "ne-resize", "nw-resize", "se-resize", "sw-resize", "ew-resize", "ns-resize", "nesw-resize", "nwse-resize", "context-menu", "none",
]);

/** The cursor the page asks for, when it is one a stylesheet knows; else the arrow. */
export function cursorOf(name: string | null | undefined): string {
  const c = (name || "").trim().toLowerCase();
  return CURSORS.has(c) ? (c === "none" ? "default" : c) : "default";
}

// ----- the keyboard ---------------------------------------------------------------

export interface KeyLike extends Held {
  key: string;
  code: string;
  keyCode: number;
  repeat?: boolean;
  isComposing?: boolean;
}

const MODIFIER_KEYS = new Set(["Shift", "Control", "Alt", "Meta", "CapsLock", "AltGraph", "Fn"]);

/** Shift, Control, Alt, Meta themselves. */
export function isModifierKey(key: string): boolean {
  return MODIFIER_KEYS.has(key);
}

// The chords that are the console's or the owner's own browser's, with the
// command key held (Cmd on a Mac, Ctrl elsewhere): search, ask, the address
// bar, reload, tabs and windows, zoom. The page never gets them.
const CONSOLE_CHORDS = new Set(["k", "j", "l", "r", "t", "w", "n", "q", "m", "h", ",", "=", "+", "-", "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "`", "tab"]);
const CONSOLE_KEYS = new Set(["F5", "F11", "F12"]);

export type KeyFate = "page" | "console" | "paste" | "compose";

// Where a key press goes. `page`: to the page, and the console does nothing
// with it. `console`: left alone. `paste`: left to the console's own paste,
// which hands the text over (the page would paste twice if it got the key
// as well). `compose`: the keyboard is putting a character together (an
// accent, an input method); the finished text is sent instead.
export function keyFate(e: KeyLike, mac: boolean): KeyFate {
  if (e.isComposing || e.keyCode === 229 || e.key === "Dead" || e.key === "Process" || e.key === "Unidentified") return "compose";
  const command = mac ? e.metaKey : e.ctrlKey;
  const k = e.key.length === 1 ? e.key.toLowerCase() : e.key;
  if (command && !e.altKey && k === "v") return "paste";
  if (!mac && e.shiftKey && !e.ctrlKey && e.key === "Insert") return "paste";
  if (CONSOLE_KEYS.has(e.key)) return "console";
  if (command) {
    if (CONSOLE_CHORDS.has(k.toLowerCase())) return "console";
    // The inspector: Cmd+Option+I/J/C on a Mac, Ctrl+Shift+I/J/C elsewhere.
    if ((mac ? e.altKey : e.shiftKey) && (k === "i" || k === "c")) return "console";
  }
  return "page";
}

/** What a key types: itself for a character, a return for Enter, nothing for the rest or with Ctrl or Meta held. */
export function keyText(e: KeyLike): string {
  if (e.ctrlKey || e.metaKey) return "";
  if (e.key === "Enter") return "\r";
  return [...e.key].length === 1 ? e.key : "";
}

/** A key press or release as the hub takes it. */
export function keyEvent(e: KeyLike, action: "down" | "up"): LiveEvent {
  return { type: "key", action, key: e.key, code: e.code, key_code: e.keyCode || 0, text: action === "down" ? keyText(e) : "", modifiers: modifiersOf(e), repeat: action === "down" && !!e.repeat };
}

// macOS tells a page nothing about a key let go while Cmd is held, so such
// a key would stay down for the page: it is let go right after it is pressed.
export function releasesAtOnce(e: KeyLike, mac: boolean): boolean {
  return mac && e.metaKey && !isModifierKey(e.key);
}

// ----- sending what the owner does ---------------------------------------------------

export interface InputAnswer {
  ok?: boolean;
  cursor?: string;
  select?: unknown;
  copied?: string;
}

// What the owner does goes to the page one request at a time: two in flight
// can arrive swapped. While one is on its way, what happens waits and leaves
// together with the next, in order. Pointer moves are thinned on the way: a
// move that follows a move takes its place, a turn of the wheel adds to the
// one before it, and a batch of nothing but those leaves `gap` ms after the
// last one at the earliest (about 30 a second). A failure drops what waited:
// a click meant for a page that is gone must not land on the next one.
export function createInput<A extends InputAnswer>(
  send: (events: LiveEvent[]) => Promise<A>,
  opts: { answered?: (a: A) => void; failed?: (e: unknown) => void; gap?: number; now?: () => number; sleep?: (ms: number) => Promise<void> } = {},
) {
  const { answered = () => {}, failed = () => {}, gap = 33, now = Date.now, sleep = (ms: number) => new Promise<void>((ok) => setTimeout(ok, ms)) } = opts;
  let waiting: LiveEvent[] = [];
  let flying = false;
  let sentAt = -1e9;
  let gone = false;
  const light = (e: LiveEvent) => e.type === "wheel" || (e.type === "mouse" && e.action === "move");
  const flush = async () => {
    if (flying) return;
    flying = true;
    try {
      while (waiting.length && !gone) {
        if (waiting.every(light)) {
          const wait = gap - (now() - sentAt);
          if (wait > 0) await sleep(wait);
          if (gone) break;
        }
        const batch = waiting;
        waiting = [];
        sentAt = now();
        const a = await send(batch);
        if (!gone) answered(a);
      }
    } catch (e) {
      waiting = [];
      if (!gone) failed(e);
    } finally {
      flying = false;
    }
  };
  return {
    push(...events: LiveEvent[]) {
      if (gone) return;
      for (const e of events) {
        const last = waiting[waiting.length - 1];
        if (e.type === "mouse" && e.action === "move" && last?.type === "mouse" && last.action === "move") waiting[waiting.length - 1] = e;
        else if (e.type === "wheel" && last?.type === "wheel" && last.modifiers === e.modifiers) waiting[waiting.length - 1] = { ...e, dx: last.dx + e.dx, dy: last.dy + e.dy };
        else waiting.push(e);
      }
      void flush();
    },
    /** Whether a request is in flight or something waits. */
    busy: () => flying || waiting.length > 0,
    /** The view is gone: nothing more is sent or told. */
    stop() {
      gone = true;
      waiting = [];
    },
  };
}

// One question at a time about a point that keeps moving (what is under the
// pointer while picking): the newest point is asked when the answer to the
// one before is in and `gap` ms have passed since it was asked; the points
// between are never asked.
export function createLatest<P, A>(
  ask: (p: P) => Promise<A>,
  got: (a: A, p: P) => void,
  opts: { failed?: (e: unknown) => void; gap?: number; now?: () => number; sleep?: (ms: number) => Promise<void> } = {},
) {
  const { failed = () => {}, gap = 50, now = Date.now, sleep = (ms: number) => new Promise<void>((ok) => setTimeout(ok, ms)) } = opts;
  let next: { p: P } | null = null;
  let flying = false;
  let gone = false;
  let askedAt = -1e9;
  const run = async () => {
    if (flying) return;
    flying = true;
    try {
      while (next && !gone) {
        const wait = gap - (now() - askedAt);
        if (wait > 0) await sleep(wait);
        if (gone || !next) break;
        const { p } = next;
        next = null;
        askedAt = now();
        try {
          const a = await ask(p);
          if (!gone) got(a, p);
        } catch (e) {
          if (!gone) failed(e);
        }
      }
    } finally {
      flying = false;
    }
  };
  return {
    ask(p: P) {
      if (gone) return;
      next = { p };
      void run();
    },
    /** Forgets a point that still waits (the pointer left). */
    drop() {
      next = null;
    },
    stop() {
      gone = true;
      next = null;
    },
  };
}

// ----- the long-poll --------------------------------------------------------------

export interface PollAnswer {
  browser: { version: number; open: boolean };
  frame: { seq: number } | null;
}

/** How long to wait before the poll is tried again after a failure: 1 s, doubling to 10 s. */
export function retryDelay(tries: number): number {
  return Math.min(10000, 1000 * 2 ** Math.max(0, Math.min(tries, 10)));
}

// An answer with nothing new that came sooner than this is not followed by
// the next question at once: a hub that does not hold the poll (an older
// one, a proxy in between) is asked once a second, not in a loop.
export const QUIET_MS = 1000;

// Keeps the one long-poll going: asks with the version and the picture's
// number it holds, hands every answer to `got`, and asks again as soon as
// one came. Starts at picture 0 (the newest one). A failure is told to
// `failed` and tried again later, unless `failed` answers false (the
// session is gone). `stop` hangs up.
export function createPoller<A extends PollAnswer>(opts: {
  ask: (version: number, seq: number, signal: AbortSignal) => Promise<A>;
  got: (a: A) => void;
  failed?: (e: unknown, tries: number) => boolean | void;
  version?: number;
  now?: () => number;
  sleep?: (ms: number, signal: AbortSignal) => Promise<void>;
}) {
  const { ask, got, failed = () => {}, now = Date.now } = opts;
  const stop = new AbortController();
  const signal = stop.signal;
  const sleep =
    opts.sleep ??
    ((ms: number, s: AbortSignal) =>
      new Promise<void>((ok) => {
        const t = setTimeout(ok, ms);
        s.addEventListener("abort", () => {
          clearTimeout(t);
          ok();
        });
      }));
  let version = opts.version ?? 0;
  let seq = 0;
  const run = async () => {
    for (let tries = 0; !signal.aborted; ) {
      const at = now();
      try {
        const a = await ask(version, seq, signal);
        if (signal.aborted) return;
        tries = 0;
        const news = a.browser.version !== version || (!!a.frame && a.frame.seq !== seq);
        version = a.browser.version;
        // A browser that ended counts its pictures from the start when it is opened again.
        seq = !a.browser.open ? 0 : a.frame ? a.frame.seq : seq;
        got(a);
        const took = now() - at;
        if (!news && took < QUIET_MS) await sleep(QUIET_MS - took, signal);
      } catch (e) {
        if (signal.aborted) return;
        if (failed(e, tries) === false) return;
        await sleep(retryDelay(tries++), signal);
      }
    }
  };
  void run();
  return { stop: () => stop.abort() };
}

// The newest state the tab holds. States come from two places, the poll and
// the answers to what the owner did, and can overtake each other: one with
// a lower version that was asked for before the held one arrived is late
// and dropped. A lower version asked for after it is the truth (the hub
// started over) and taken. `stamp()` is read before asking; `take` gets the
// answer with that stamp.
export function createHolder<S extends { version: number }>(first: S | null = null) {
  let held = first;
  let clock = 0;
  let heldAt = 0;
  return {
    stamp: () => clock,
    now: () => held,
    take(next: S, askedAt: number): S {
      if (held && next.version < held.version && askedAt < heldAt) return held;
      held = next;
      heldAt = ++clock;
      return held;
    },
  };
}

// ----- what the tab shows ------------------------------------------------------------

export interface LiveLike {
  available: boolean;
  open: boolean;
  url: string;
  loading: boolean;
  dialog: { kind: string; message: string; default: string } | null;
}

export type LiveView = "wait" | "empty" | "closed" | "opening" | "page";

// What stands under the toolbar. `wait`: the hub has not said yet what there
// is. `empty`: no browser and no address to open one with. `closed`: one ran
// in this tab and ended. `opening`: one is being started, or runs and has
// not sent a picture yet. `page`: the page.
export function liveView(o: { state: LiveLike | null; hasFrame: boolean; wasOpen: boolean; opening: boolean }): LiveView {
  if (!o.state) return "wait";
  if (o.opening && !o.state.open) return "opening";
  if (!o.state.open) return o.wasOpen ? "closed" : "empty";
  return o.hasFrame ? "page" : "opening";
}

// ----- a browser the owner closed -----------------------------------------------

/** How many closed sessions are remembered: the newest ones. */
export const CLOSED_KEPT = 50;

/** The sessions whose browser the owner closed, as the console's tab kept them; anything else reads as none. */
export function closedIds(raw: string | null | undefined): string[] {
  if (!raw) return [];
  try {
    const v: unknown = JSON.parse(raw);
    return Array.isArray(v) ? v.filter((x): x is string => typeof x === "string" && x !== "") : [];
  } catch {
    return [];
  }
}

/** The list after a session's browser was closed by the owner (`closed`) or opened again. */
export function closedAfter(ids: string[], id: string, closed: boolean): string[] {
  const rest = ids.filter((x) => x !== id);
  return closed && id ? [...rest, id].slice(-CLOSED_KEPT) : rest;
}

export const LIVE_WORDS = {
  empty: "Type an address, or ask the agent to open a page",
  emptyHint: "The agent and you use the same page here: you see what it does, and you can click and type too.",
  closed: "The browser is closed",
  closedHint: "You or the agent can open it again at any time. What it was signed in to is kept for this session.",
  open: "Open",
  opening: "Opening the page…",
  wait: "Looking for the browser…",
  agent: "The agent is using this page",
  picking: "Click an element on the page. Esc stops.",
  notReached: "What you did here did not reach the page.",
  unreachable: "The browser could not be reached.",
  again: "Try again",
  closeTitle: "Close this browser?",
  closeBody: "The page goes away. What it was signed in to is kept for this session, and you or the agent can open it again at any time.",
  closeAction: "Close the browser",
  closeKeep: "Keep it",
  closeDone: "The browser is closed.",
} as const;

export interface SizeChoice {
  id: string;
  label: string;
  /** Absent: the page follows the panel. */
  width?: number;
  height?: number;
}

export const SIZES: SizeChoice[] = [
  { id: "fit", label: "Fit the panel" },
  { id: "phone", label: "Phone", width: 390, height: 844 },
  { id: "tablet", label: "Tablet", width: 820, height: 1180 },
  { id: "desktop", label: "Desktop", width: 1440, height: 900 },
];

/** "390 × 844" */
export function sizeWords(s: PageSize): string {
  return s.width + " × " + s.height;
}

/** Which size of the menu the page has; "other" for one somebody else chose (the agent). */
export function sizeChoice(s: { fit: boolean; width: number; height: number }): string {
  if (s.fit) return "fit";
  return SIZES.find((c) => c.width === s.width && c.height === s.height)?.id ?? "other";
}

export const SCHEMES: { id: "auto" | "light" | "dark"; label: string }[] = [
  { id: "auto", label: "Auto" },
  { id: "light", label: "Light" },
  { id: "dark", label: "Dark" },
];

/** The little line in the corner of a page of a chosen size: "390 × 844 · 83%". */
export function scaleWords(page: PageSize, scale: number): string {
  const pct = Math.round(scale * 100);
  return sizeWords(page) + (pct < 100 ? " · " + pct + "%" : "");
}

/** "localhost:5173" - who a page's question is from. */
export function pageHost(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return "";
  }
}

export interface DialogCard {
  title: string;
  message: string;
  ok: string;
  /** Absent for a message that only wants an OK. */
  cancel?: string;
  /** The page asks for words: a field, with this in it to start with. */
  field?: string;
}

// The card over the page while it waits on a question of its own (an
// alert, a yes/no, a prompt, "leave this page?").
export function dialogCard(d: { kind: string; message: string; default: string }, url: string): DialogCard {
  const from = pageHost(url);
  const title = from ? from + " says" : "The page says";
  if (d.kind === "beforeunload") return { title: "Leave this page?", message: d.message || "Changes you made may not be saved.", ok: "Leave", cancel: "Stay" };
  if (d.kind === "confirm") return { title, message: d.message, ok: "OK", cancel: "Cancel" };
  if (d.kind === "prompt") return { title, message: d.message, ok: "OK", cancel: "Cancel", field: d.default ?? "" };
  return { title, message: d.message, ok: "OK" };
}

/** The label of a page in the row of pages: its title, else its address without the scheme. */
export function pageLabel(p: { title: string; url: string }): string {
  const t = (p.title || "").trim();
  if (t) return t;
  const u = (p.url || "").replace(/^https?:\/\//i, "").replace(/\/$/, "");
  return u || "New page";
}

/** The address bar's text for a page: nothing for the empty page a browser starts on. */
export function addressText(url: string): string {
  return /^about:/i.test(url) ? "" : url;
}

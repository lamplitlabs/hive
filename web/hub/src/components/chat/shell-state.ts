// The rules and words of working together in a session: whose each line of
// the plan is, the card of a step that waits for the owner, who has the
// keyboard of the shared terminal, which of the Terminal tab's two views
// shows, and how the terminal's stream and keystrokes travel. Pure: no React
// and no "@/" imports, so shell-state.test.mjs drives it under node --test.
// components/chat/shell.tsx draws the shell, step-card.tsx the card,
// checklist.tsx the plan's lines and canvas.tsx the workbench.

// ----- the plan: whose each step is ---------------------------------------------

export type PlanWho = "you" | "agent";
export type PlanStatus = "todo" | "doing" | "done";
export interface PlanItem {
  text: string;
  status: PlanStatus;
  /** "you" for a line the plan marks `(owner)`, "agent" for every other. */
  who: PlanWho;
}

// A plan step holds the checklist the agent keeps: "plan: 1/3 done" then
// one "- [ ]", "- [~]" or "- [x]" line per item. A step that is the owner's
// carries "(owner) " before its words; the mark is read into `who` and
// never shown.
export function planItems(content: string): PlanItem[] {
  const items: PlanItem[] = [];
  for (const line of (content || "").split("\n")) {
    const m = /^-\s*\[([ x~])\]\s*(.*)$/.exec(line.trim());
    if (!m) continue;
    const mine = /^\(owner\)\s+/.exec(m[2]);
    items.push({
      text: mine ? m[2].slice(mine[0].length) : m[2],
      status: m[1] === "x" ? "done" : m[1] === "~" ? "doing" : "todo",
      who: mine ? "you" : "agent",
    });
  }
  return items;
}

/** Whether the lines say whose they are: only when at least one is the owner's. */
export function showsWho(items: readonly PlanItem[]): boolean {
  return items.some((it) => it.who === "you");
}

export function doneCount(items: readonly PlanItem[]): number {
  return items.filter((it) => it.status === "done").length;
}

/** The checklist's name over the shell: shared work, or the agent's own plan. */
export function checklistTitle(items: readonly PlanItem[]): string {
  return showsWho(items) ? "Working together" : "Plan";
}

// The line of the plan a waiting step is: the owner's line with the same
// words, else the first of the owner's lines that is not done. -1 when the
// plan has neither (the agent asked without a plan).
export function stepLine(items: readonly PlanItem[], step: string): number {
  const words = (step || "").trim();
  const same = items.findIndex((it) => it.who === "you" && it.status !== "done" && it.text.trim() === words);
  if (same >= 0) return same;
  return items.findIndex((it) => it.who === "you" && it.status !== "done");
}

// ----- the card of a step that waits for the owner ------------------------------

/** The card as the hub sends it in `live.pending` (lib/api.ts ChatPendingStep). */
export interface StepLike {
  kind: string;
  id: number;
  step: string;
  why: string;
  command: string;
  until: string;
}

export const STEP_WORDS = {
  done: "Done - carry on",
  cant: "I can't do this",
  show: "Show the terminal",
  // The same button when the terminal is on the page, under the conversation.
  go: "Go to the terminal",
  reason: "Why not? The agent reads this",
  tell: "Tell the agent",
  back: "Back",
  giveBack: "Give it back",
  // The session's word on the list, in the header and in the tab's title.
  mood: "Your turn",
  // The line under the running turn while the card waits below it.
  paused: "Paused - your turn (below)",
} as const;

/** "Your turn · step 3 of 5"; "Your turn" when the plan does not hold the step. */
export function stepHead(items: readonly PlanItem[], step: string): string {
  const at = stepLine(items, step);
  return at < 0 ? STEP_WORDS.mood : STEP_WORDS.mood + " · step " + (at + 1) + " of " + items.length;
}

// Where the owner does the step and what happens after: in the shared
// terminal when the agent started something there, and the agent carries on
// by itself when that program ends, or once the owner says done.
export function stepWhere(p: Pick<StepLike, "command" | "until">): { terminal: boolean; then: string } {
  const command = (p.command || "").trim();
  if (command && p.until === "program")
    return { terminal: true, then: "The agent carries on by itself once " + command.split(/\s+/)[0] + " ends." };
  return { terminal: !!command, then: "Say done when you have, and the agent carries on." };
}

/** What a transcript row keeps of a step (role `note`, `extra.step`). */
export interface StepNoteLike {
  id: number;
  state: string;
  step: string;
  why?: string;
  reason?: string;
}

/** `extra.step` of a transcript row, when it is one; null for any other row. */
export function stepNote(extra: unknown): StepNoteLike | null {
  const s = (extra as { step?: unknown } | null | undefined)?.step;
  if (!s || typeof s !== "object") return null;
  const n = s as Partial<StepNoteLike>;
  if (typeof n.id !== "number" || typeof n.state !== "string" || typeof n.step !== "string") return null;
  return { id: n.id, state: n.state, step: n.step, why: typeof n.why === "string" ? n.why : undefined, reason: typeof n.reason === "string" ? n.reason : undefined };
}

// The one line a step leaves in the transcript. `lead` says what happened,
// `step` is the step, `reason` the owner's words when they could not do it.
export function stepRow(n: StepNoteLike): { tone: "you" | "done" | "cant"; lead: string; step: string; reason: string } {
  const reason = (n.reason || "").trim();
  if (n.state === "done") return { tone: "done", lead: "You did it", step: n.step, reason: "" };
  if (n.state === "program") return { tone: "done", lead: "The program ended, so the agent carried on", step: n.step, reason: "" };
  if (n.state === "cant") return { tone: "cant", lead: "You could not do it", step: n.step, reason };
  return { tone: "you", lead: "Your step", step: n.step, reason: "" };
}

/** The `asked` row is not drawn while the card with the same id waits: the card says it. */
export function hidesStepRow(n: StepNoteLike | null, pending: { kind: string; id: number } | null | undefined): boolean {
  return !!n && n.state === "asked" && pending?.kind === "step" && pending.id === n.id;
}

// ----- what the agent did in the shared terminal, as a step ------------------------

// A `terminal` step's line is `type npm publish`, `read` or `key ctrl+c`.
// `words` say it plainly; `subject` is what was typed or the key pressed.
export function terminalStep(command: string): { words: string; subject: string } {
  const line = (command || "").split("\n").find((l) => l.trim())?.trim() ?? "";
  const [verb, ...rest] = line.split(/\s+/);
  const subject = line.slice(verb.length).trim();
  if (verb === "type") return { words: "Typed in the shared terminal", subject };
  if (verb === "key") return { words: "Pressed a key in the shared terminal", subject: rest.length ? keyName(subject) : "" };
  if (verb === "read") return { words: "Read the shared terminal", subject: "" };
  return { words: "Used the shared terminal", subject: line };
}

/** "ctrl+c" as a person writes it: "Ctrl+C". */
export function keyName(key: string): string {
  return key
    .split("+")
    .map((p) => (p.length === 1 ? p.toUpperCase() : p.charAt(0).toUpperCase() + p.slice(1)))
    .join("+");
}

// A terminal step's exit says whether the tool call worked (0) or was
// refused (1), never how the typed program ended: a live shell does not
// tell. So it is drawn only when refused.
export function terminalExit(code: number | null | undefined): { text: string; bad: boolean } | null {
  return typeof code === "number" && code !== 0 ? { text: "refused", bad: true } : null;
}

// ----- the two views of the Terminal tab --------------------------------------------

export type ShellViewName = "shell" | "commands";

/** A step that waits for the owner in the shared terminal: the agent started something there. */
export function stepInShell(pending: { kind: string; command?: string } | null | undefined): boolean {
  return pending?.kind === "step" && !!(pending.command || "").trim();
}

// Which view the tab shows: the one the owner picked; else the live shell
// when one is open in the session or a step waits in it; else the commands
// the agent ran, as before there was a shell.
export function shellView(s: { terminal: boolean | undefined; pending: { kind: string; command?: string } | null | undefined; picked: ShellViewName | null }): ShellViewName {
  if (s.picked) return s.picked;
  return s.terminal || stepInShell(s.pending) ? "shell" : "commands";
}

export const VIEW_WORDS: Record<ShellViewName, { name: string; hint: string }> = {
  shell: { name: "Shell", hint: "The live shell you and the agent both type in" },
  commands: { name: "Commands", hint: "What the agent ran by itself, each a process of its own" },
};

// ----- who has the keyboard (the bar over the shell) --------------------------------

export interface KeyboardBar {
  /** "you": marigold, the agent waits on the owner. "off": no shell runs. */
  tone: "you" | "agent" | "shared" | "off";
  lead: string;
  rest: string;
  /** The bar offers "Give it back": the same as the card's "Done - carry on". */
  giveBack: boolean;
  /** Said beside it when the program in front reads without showing what is typed. */
  hidden: string;
}

export const HIDDEN_WORDS = "What you type now is not shown";

// `open` is what the stream last said (undefined before it said anything):
// a shell that ended, or none started yet, is not a shared shell to type in.
export function keyboardBar(s: { step: boolean; typing?: string; hidden?: boolean; open?: boolean }): KeyboardBar {
  const hidden = s.hidden ? HIDDEN_WORDS : "";
  if (s.step) return { tone: "you", lead: "You have the keyboard", rest: "the agent waits", giveBack: true, hidden };
  if (s.open === false) return { tone: "off", lead: "No shell is running", rest: "start one to type here", giveBack: false, hidden: "" };
  if (s.typing === "agent") return { tone: "agent", lead: "The agent is typing", rest: "you can type too", giveBack: false, hidden };
  return { tone: "shared", lead: "Shared shell", rest: "you and the agent both type here", giveBack: false, hidden };
}

/** The bar over the Commands view: what the list is, since the shell is not showing. */
export const COMMANDS_BAR = { lead: "Commands the agent ran", rest: "each in a process of its own" } as const;

export const SHELL_WORDS = {
  open: "Open a shell",
  openHint: "Type in this session's folder yourself. The agent sees the same shell.",
  again: "Start a new shell",
  none: "No shell is running in this session.",
  label: "Shared terminal of this session. Type here; Shift+Tab leaves it.",
  // Said where the owner types: what the terminal prints goes to the agent
  // (and so to the model); what a password prompt hides is not printed.
  hint: "Type as in any terminal. The agent reads what it prints.",
  leave: "Shift+Tab leaves the terminal",
  starting: "Starting the terminal…",
  lost: "Reconnecting…",
  live: "Live shell",
} as const;

/** "The shell ended." with its exit when it has one worth saying. */
export function closedWords(exit: number | null | undefined): string {
  return typeof exit === "number" && exit !== 0 ? "The shell ended (exit " + exit + ")." : "The shell ended.";
}

/** The line under the shell: live, and what runs in front. */
export function shellFoot(s: { connected: boolean; front?: string }): string {
  if (!s.connected) return SHELL_WORDS.lost;
  const front = (s.front || "").trim();
  return front ? SHELL_WORDS.live + " · " + front + " is running" : SHELL_WORDS.live;
}

// ----- the keys a phone keyboard lacks ----------------------------------------------

export interface PhoneKey {
  name: string;
  /** What a screen reader says where the name is a sign. */
  label: string;
  /** The bytes it sends; `app` instead while the program asked for application cursor keys. */
  send: string;
  app?: string;
}

export const PHONE_KEYS: readonly PhoneKey[] = [
  { name: "Enter", label: "Enter", send: "\r" },
  { name: "Ctrl+C", label: "Control C: stop the program", send: "\x03" },
  { name: "Tab", label: "Tab", send: "\t" },
  { name: "Esc", label: "Escape", send: "\x1b" },
  { name: "←", label: "Left arrow", send: "\x1b[D", app: "\x1bOD" },
  { name: "↑", label: "Up arrow", send: "\x1b[A", app: "\x1bOA" },
  { name: "↓", label: "Down arrow", send: "\x1b[B", app: "\x1bOB" },
  { name: "→", label: "Right arrow", send: "\x1b[C", app: "\x1bOC" },
];

// ----- the stream -------------------------------------------------------------------

export interface StreamEvent {
  event: string;
  data: unknown;
}

// Server-sent frames out of what has arrived so far: `event:` and `data:`
// lines, a blank line ends a frame, a line that starts with ":" is a
// comment (the hub's ping). `rest` is the unfinished tail to keep for the
// next chunk. A frame whose data is not JSON is dropped.
export function readFrames(buffer: string): { events: StreamEvent[]; rest: string } {
  const events: StreamEvent[] = [];
  let buf = buffer.replace(/\r\n/g, "\n");
  for (let cut = buf.indexOf("\n\n"); cut >= 0; cut = buf.indexOf("\n\n")) {
    const frame = buf.slice(0, cut);
    buf = buf.slice(cut + 2);
    let event = "";
    const data: string[] = [];
    for (const line of frame.split("\n")) {
      if (!line || line.startsWith(":")) continue;
      const i = line.indexOf(":");
      const field = i < 0 ? line : line.slice(0, i);
      const value = i < 0 ? "" : line.slice(i + 1).replace(/^ /, "");
      if (field === "event") event = value;
      else if (field === "data") data.push(value);
    }
    if (!event || !data.length) continue;
    try {
      events.push({ event, data: JSON.parse(data.join("\n")) });
    } catch {
      // a malformed frame is ignored
    }
  }
  return { events, rest: buf };
}

export function bytesOf(base64: string): Uint8Array {
  const bin = atob(base64 || "");
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

export function base64Of(bytes: Uint8Array): string {
  let bin = "";
  for (let i = 0; i < bytes.length; i += 0x8000) bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(bin);
}

// What to draw of an `out` event, given the offset drawn up to (`at`; null
// when nothing is drawn, or the screen was just cleared for a hub that
// started over): the bytes not drawn yet, whether to clear the screen
// first, and the offset after them. A reconnect can replay bytes already
// drawn; those are cut off so nothing shows twice. The bytes go to the
// terminal as they are, never as decoded text: a chunk can end in the
// middle of a character or of an escape sequence.
export function takeOut(at: number | null, ev: { at: number; data: string; reset?: boolean }): { bytes: Uint8Array; reset: boolean; at: number } {
  const bytes = bytesOf(ev.data);
  const end = ev.at + bytes.length;
  if (ev.reset) return { bytes, reset: true, at: end };
  if (at === null) return { bytes, reset: false, at: end };
  if (end <= at) return { bytes: new Uint8Array(0), reset: false, at };
  return { bytes: ev.at < at ? bytes.subarray(at - ev.at) : bytes, reset: false, at: end };
}

// A `state` event names the offset after the last byte the hub sent. One
// below what is drawn means the hub started over (its offsets began again):
// the screen is cleared and the next bytes are taken as they come.
export function startedOver(at: number | null, state: { at: number }): boolean {
  return at !== null && state.at < at;
}

/** How long to wait before the stream is tried again: 1 s, doubling to 10 s. */
export function retryDelay(tries: number): number {
  return Math.min(10000, 1000 * 2 ** Math.max(0, Math.min(tries, 10)));
}

// ----- typing -----------------------------------------------------------------------

// What is typed goes to the shell one request at a time: two in parallel
// can arrive out of order and swap keystrokes. While a request is in
// flight, what is typed waits and leaves together with the next one.
// `send` gets base64; a failure drops what waited (keys typed into a shell
// that is gone must not arrive later in another) and is told to `failed`.
export function createTyper(send: (base64: string) => Promise<unknown>, failed: (e: unknown) => void = () => {}) {
  const enc = new TextEncoder();
  let waiting: Uint8Array[] = [];
  let flying = false;
  const flush = async () => {
    if (flying) return;
    flying = true;
    try {
      while (waiting.length) {
        const parts = waiting;
        waiting = [];
        const all = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
        let at = 0;
        for (const p of parts) {
          all.set(p, at);
          at += p.length;
        }
        await send(base64Of(all));
      }
    } catch (e) {
      waiting = [];
      failed(e);
    } finally {
      flying = false;
    }
  };
  return {
    /** Text as typed (sent as UTF-8). */
    type(text: string) {
      if (!text) return;
      waiting.push(enc.encode(text));
      void flush();
    },
    /** Raw bytes, one per character (what a terminal reports for the mouse). */
    binary(text: string) {
      if (!text) return;
      waiting.push(Uint8Array.from(text, (c) => c.charCodeAt(0) & 0xff));
      void flush();
    },
    /** Whether a request is in flight or keys wait. */
    busy: () => flying || waiting.length > 0,
  };
}

// The size to tell the shell: whole numbers the hub takes, or null for a box
// that is not laid out yet.
export function shellSize(cols: number, rows: number): { cols: number; rows: number } | null {
  if (!Number.isFinite(cols) || !Number.isFinite(rows)) return null;
  const c = Math.floor(cols);
  const r = Math.floor(rows);
  return c >= 2 && r >= 2 && c <= 1000 && r <= 1000 ? { cols: c, rows: r } : null;
}

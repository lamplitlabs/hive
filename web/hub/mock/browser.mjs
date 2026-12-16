// The shared browser of a session, as the mock plays it. The hub runs one
// real browser per session that the agent drives with its `browser` tool
// and the console's Browser tab shows live; here it is a small fake, so
// the tab can be exercised end to end offline:
//
// - a browser has pages (`tabs`), each a drawing of a little shop page made
//   from this file's state: a text field that shows what was typed, a
//   button that counts its clicks, a list to choose from, a link that asks
//   a question (a page dialog), one that asks for a name (a prompt) and one
//   that opens a second page. `/help` is a second, plainer page.
// - `poll` is the one long-poll of the contract: it answers at once when
//   the state's version or the picture's number moved on, and otherwise
//   waits. The picture is an SVG (the hub sends JPEG), base64 in the answer.
// - the "Check the new search…" session (BROWSER_SESSION) has a browser
//   open from the start, the way one the agent started looks: on the shop
//   page with "desk lamp" typed, and the agent using it. With a pace the
//   agent types two more searches by itself and then leaves the page alone.
//
// Pure of the server: createBrowserMock() takes what it must tell the world
// as functions, so browser.test.mjs drives it without a port.

export const BROWSER_SESSION = "chat-20261018T100500-5ea4c4";
export const BROWSER_PAGE = "http://localhost:5173/";

const ENGINE = "Chromium 159";
const LOCAL_HOST = /^(localhost|127\.0\.0\.1|0\.0\.0\.0|\[::1\]|[\w-]+\.local|[\w-]+\.localhost)$/i;
const SORTS = [
  { value: "match", label: "Best match" },
  { value: "price", label: "Price, low to high" },
  { value: "new", label: "Newest" },
  { value: "stock", label: "In stock only", disabled: true },
];
const RESULTS = ["Desk lamp, brass", "Desk lamp with clamp", "Floor lamp, oak", "Lamp shade, linen", "Reading lamp, black", "Night lamp, small"];
const AGENT_TYPES = ["floor lamp", "lamp shade"];

const clamp = (n, lo, hi) => Math.min(hi, Math.max(lo, n));
const whole = (v, fallback) => (Number.isFinite(Number(v)) ? Math.round(Number(v)) : fallback);
const esc = (s) => String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

/** The address a typed one stands for, or the refusal: `{ url }` or `{ error, hint }`. */
export function addressOf(raw, own = []) {
  let s = String(raw ?? "").trim();
  if (!s) return { url: "" };
  if (/^(file|chrome|javascript|data|about|view-source|devtools):/i.test(s))
    return { error: "That address is not opened here", hint: "The browser opens web pages: an address that starts with http:// or https://, or a local one such as localhost:3000." };
  if (!/^[a-z][a-z0-9+.-]*:\/\//i.test(s)) {
    const host = s.split(/[/?#]/)[0].replace(/:\d+$/, "");
    s = (LOCAL_HOST.test(host) ? "http://" : "https://") + s;
  }
  let u;
  try {
    u = new URL(s);
  } catch {
    return { error: "That is not an address", hint: "Type an address such as localhost:3000." };
  }
  if (!/^https?:$/.test(u.protocol))
    return { error: "That address is not opened here", hint: "The browser opens web pages: an address that starts with http:// or https://." };
  if (own.includes(u.origin)) return { error: "That is the console's own address", hint: "The browser shows other pages, not the console itself." };
  return { url: u.href };
}

const pathOf = (url) => {
  try {
    return new URL(url).pathname;
  } catch {
    return "/";
  }
};
const originOf = (url) => {
  try {
    return new URL(url).origin;
  } catch {
    return "";
  }
};

function newPage(id, url) {
  return { id, hist: [url], at: 0, shop: "Demo shop", typed: "", focus: "", clicks: 0, sort: "match", scroll: 0, hover: "", down: "" };
}
const urlOf = (p) => p.hist[p.at];
const isHelp = (p) => pathOf(urlOf(p)) === "/help";
const titleOf = (p) => (urlOf(p) === "about:blank" ? "" : isHelp(p) ? "Help - " + p.shop : p.shop);

// What is on a page, as boxes in the page's own coordinates (before it is
// scrolled). One list feeds the drawing, the pointer and Pick.
function parts(b, p) {
  if (urlOf(p) === "about:blank") return [];
  const W = b.width;
  const cw = Math.min(560, W - 48);
  const x = Math.round((W - cw) / 2);
  const wide = (text, px = 15) => Math.ceil(text.length * px * 0.56);
  const out = [{ id: "top", tag: "header", x: 0, y: 0, w: W, h: 52, text: p.shop }];
  if (isHelp(p)) {
    out.push(
      { id: "title", tag: "h1", x, y: 78, w: cw, h: 36, text: "Help" },
      { id: "lead", tag: "p", x, y: 122, w: cw, h: 24, text: "Type a name and press Search. Sort the list the way you like." },
      { id: "back", tag: "a", kind: "link", x, y: 166, w: wide("Back to the search"), h: 22, text: "Back to the search", href: originOf(urlOf(p)) + "/" },
    );
    return out;
  }
  out.push(
    { id: "title", tag: "h1", x, y: 78, w: cw, h: 36, text: "Find a product" },
    { id: "lead", tag: "p", x, y: 122, w: cw, h: 24, text: "Search the catalogue by name." },
    { id: "q-label", tag: "label", x, y: 164, w: wide("Search", 13), h: 18, text: "Search" },
    { id: "q", tag: "input", kind: "field", x, y: 186, w: cw, h: 40, text: p.typed, label: "Search" },
    { id: "sort-label", tag: "label", x, y: 246, w: wide("Sort by", 13), h: 18, text: "Sort by" },
    { id: "sort", tag: "select", kind: "select", x, y: 268, w: cw, h: 40, text: SORTS.find((s) => s.value === p.sort)?.label ?? "", label: "Sort by" },
    { id: "go", tag: "button", kind: "button", classes: ["primary"], x, y: 330, w: 112, h: 40, text: "Search" },
    { id: "count", tag: "span", classes: ["count"], x: x + 128, y: 340, w: wide("Searched 00 times", 14), h: 20, text: "Searched " + p.clicks + (p.clicks === 1 ? " time" : " times") },
    { id: "clear", tag: "a", kind: "link", x, y: 398, w: wide("Clear the search"), h: 22, text: "Clear the search", href: "#clear" },
    { id: "rename", tag: "a", kind: "link", x, y: 428, w: wide("Rename the shop"), h: 22, text: "Rename the shop", href: "#rename" },
    { id: "help", tag: "a", kind: "link", x, y: 458, w: wide("Open the help page"), h: 22, text: "Open the help page", href: originOf(urlOf(p)) + "/help" },
  );
  if (p.clicks > 0) {
    // What the search finds: the products that have every word typed.
    const words = p.typed.toLowerCase().split(/\s+/).filter(Boolean);
    const found = RESULTS.filter((r) => words.every((w) => r.toLowerCase().includes(w)));
    found.forEach((text, i) => out.push({ id: "result-" + (i + 1), tag: "li", classes: ["result"], x, y: 506 + i * 48, w: cw, h: 40, text }));
    if (!found.length) out.push({ id: "none", tag: "p", x, y: 506, w: cw, h: 24, text: "No product has that name." });
  }
  return out;
}

const pageHeight = (b, p) => Math.max(b.height, parts(b, p).reduce((m, e) => Math.max(m, e.y + e.h), 0) + 40);

// The part under a point of the picture: the last one drawn that holds it.
function under(b, p, x, y) {
  const py = y + p.scroll;
  const all = parts(b, p);
  for (let i = all.length - 1; i >= 0; i--) {
    const e = all[i];
    if (x >= e.x && x < e.x + e.w && py >= e.y && py < e.y + e.h) return e;
  }
  return null;
}

const nameOf = (e) => e.tag + (e.tag === "header" ? "" : "#" + e.id) + (e.classes ?? []).map((c) => "." + c).join("");
const cursorOf = (e) => (!e ? "default" : e.kind === "field" ? "text" : e.kind ? "pointer" : "default");

const LIGHT = { bg: "#f6f7f9", card: "#ffffff", line: "#e3e6ea", text: "#1c2430", soft: "#5a6573", edge: "#c9ced6", brand: "#0f766e", brandOver: "#0d6861", brandDown: "#0a524d", link: "#0f5f9c" };
const DARK = { bg: "#0f1318", card: "#171c23", line: "#262d37", text: "#e6e9ee", soft: "#9aa5b3", edge: "#3a4350", brand: "#14a89c", brandOver: "#19bdb0", brandDown: "#0f8d83", link: "#7cc0f2" };

// The page as a picture: an SVG as large as the viewport.
function draw(b, p) {
  const c = b.scheme === "dark" ? DARK : LIGHT;
  const W = b.width;
  const H = b.height;
  const font = "-apple-system, BlinkMacSystemFont, 'Helvetica Neue', Arial, sans-serif";
  const out = ['<svg xmlns="http://www.w3.org/2000/svg" width="' + W + '" height="' + H + '" viewBox="0 0 ' + W + " " + H + '" font-family="' + font + '">'];
  out.push('<rect width="' + W + '" height="' + H + '" fill="' + (urlOf(p) === "about:blank" ? c.card : c.bg) + '"/>');
  out.push('<g transform="translate(0 ' + -p.scroll + ')">');
  for (const e of parts(b, p)) {
    const mid = e.y + e.h / 2;
    if (e.tag === "header") {
      out.push('<rect x="0" y="0" width="' + W + '" height="' + e.h + '" fill="' + c.card + '"/><rect x="0" y="' + (e.h - 1) + '" width="' + W + '" height="1" fill="' + c.line + '"/>');
      out.push('<text x="28" y="32" font-size="15" font-weight="600" fill="' + c.text + '">' + esc(e.text) + "</text>");
    } else if (e.tag === "h1") out.push('<text x="' + e.x + '" y="' + (e.y + 28) + '" font-size="28" font-weight="700" fill="' + c.text + '">' + esc(e.text) + "</text>");
    else if (e.tag === "p") out.push('<text x="' + e.x + '" y="' + (e.y + 17) + '" font-size="15" fill="' + c.soft + '">' + esc(e.text) + "</text>");
    else if (e.tag === "label") out.push('<text x="' + e.x + '" y="' + (e.y + 13) + '" font-size="13" font-weight="600" fill="' + c.text + '">' + esc(e.text) + "</text>");
    else if (e.tag === "span") out.push('<text x="' + e.x + '" y="' + (e.y + 15) + '" font-size="14" fill="' + c.soft + '">' + esc(e.text) + "</text>");
    else if (e.kind === "field" || e.kind === "select") {
      const on = e.kind === "field" && p.focus === e.id;
      out.push('<rect x="' + (e.x + 0.5) + '" y="' + (e.y + 0.5) + '" width="' + (e.w - 1) + '" height="' + (e.h - 1) + '" rx="8" fill="' + c.card + '" stroke="' + (on ? c.brand : c.edge) + '" stroke-width="' + (on ? 2 : 1) + '"/>');
      const shown = e.kind === "field" && !e.text ? "Type a product name" : e.text;
      out.push('<text x="' + (e.x + 13) + '" y="' + (mid + 5) + '" font-size="15" fill="' + (e.kind === "field" && !e.text ? c.soft : c.text) + '">' + esc(shown) + "</text>");
      if (on) out.push('<rect x="' + (e.x + 14 + Math.ceil(e.text.length * 15 * 0.53)) + '" y="' + (mid - 10) + '" width="1.5" height="20" fill="' + c.text + '"/>');
      if (e.kind === "select") out.push('<path d="M' + (e.x + e.w - 26) + " " + (mid - 3) + " l5 6 l5 -6" + '" fill="none" stroke="' + c.soft + '" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>');
    } else if (e.kind === "button") {
      const fill = p.down === e.id ? c.brandDown : p.hover === e.id ? c.brandOver : c.brand;
      out.push('<rect x="' + e.x + '" y="' + e.y + '" width="' + e.w + '" height="' + e.h + '" rx="8" fill="' + fill + '"/>');
      out.push('<text x="' + (e.x + e.w / 2) + '" y="' + (mid + 5) + '" font-size="15" font-weight="600" fill="#ffffff" text-anchor="middle">' + esc(e.text) + "</text>");
    } else if (e.kind === "link")
      out.push('<text x="' + e.x + '" y="' + (e.y + 16) + '" font-size="15" fill="' + c.link + '"' + (p.hover === e.id ? ' text-decoration="underline"' : "") + ">" + esc(e.text) + "</text>");
    else if (e.tag === "li") {
      out.push('<rect x="' + (e.x + 0.5) + '" y="' + (e.y + 0.5) + '" width="' + (e.w - 1) + '" height="' + (e.h - 1) + '" rx="8" fill="' + c.card + '" stroke="' + c.line + '"/>');
      out.push('<text x="' + (e.x + 14) + '" y="' + (mid + 5) + '" font-size="15" fill="' + c.text + '">' + esc(e.text) + "</text>");
    }
  }
  out.push("</g></svg>");
  return out.join("");
}

export function createBrowserMock({ remote = false, off = false, own = [], load = 350, pace = 0, later = setTimeout } = {}) {
  const browsers = new Map();
  const after = (ms, fn) => {
    const t = later(fn, ms);
    t?.unref?.();
    return t;
  };

  function of(id) {
    let b = browsers.get(id);
    if (b) return b;
    b = { id, open: false, pages: [], current: "", loading: false, width: 1280, height: 800, fit: true, scheme: "auto", agent: false, dialog: null, asked: "", version: 0, seq: 0, shot: null, waiters: new Set(), made: 0, played: false };
    browsers.set(id, b);
    if (id === BROWSER_SESSION && !remote && !off) {
      // The one the agent started: on the shop page, a search typed and run.
      start(b);
      const p = page(b);
      p.hist = [BROWSER_PAGE];
      Object.assign(p, { typed: "desk lamp", clicks: 1 });
      b.agent = true;
      b.version = 4;
      b.seq = 1;
    }
    return b;
  }

  const page = (b) => b.pages.find((p) => p.id === b.current) ?? b.pages[0];

  function start(b) {
    b.open = true;
    b.made += 1;
    b.pages = [newPage("page-" + b.made, "about:blank")];
    b.current = b.pages[0].id;
    Object.assign(b, { loading: false, dialog: null, asked: "", agent: false, shot: null });
    // A browser that runs always has a picture to give.
    b.seq += 1;
  }

  // The browser ends: nothing is filmed any more, and whoever polls is told.
  function shut(b) {
    if (!b.open) return;
    Object.assign(b, { open: false, pages: [], current: "", loading: false, dialog: null, asked: "", agent: false, shot: null });
    changed(b, { picture: false });
  }

  // The state as the contract names it.
  function view(b) {
    if (remote) return { ...blank(), available: false, why: "The browser runs on the Mac that runs Hive. Open the console there to see and use it." };
    if (off) return { ...blank(), available: false, why: "Hive found no Chrome, Edge or Chromium on this machine, so sessions have no browser of their own here." };
    if (!b.open) return { ...blank(), width: b.width, height: b.height, fit: b.fit, scheme: b.scheme, engine: ENGINE, version: b.version };
    const p = page(b);
    return {
      available: true,
      why: "",
      open: true,
      url: urlOf(p) === "about:blank" ? "" : urlOf(p),
      title: titleOf(p),
      loading: b.loading,
      can_back: p.at > 0,
      can_forward: p.at < p.hist.length - 1,
      width: b.width,
      height: b.height,
      fit: b.fit,
      agent: b.agent,
      dialog: b.dialog,
      tabs: b.pages.map((t) => ({ id: t.id, title: titleOf(t), url: urlOf(t) === "about:blank" ? "" : urlOf(t), current: t.id === p.id })),
      engine: ENGINE,
      scheme: b.scheme,
      version: b.version,
    };
  }
  const blank = () => ({ available: true, why: "", open: false, url: "", title: "", loading: false, can_back: false, can_forward: false, width: 1280, height: 800, fit: true, agent: false, dialog: null, tabs: [], engine: "", scheme: "auto", version: 0 });

  // Something changed: the state (its version grows), the picture (a new
  // one is drawn), or both. Whoever waits in `poll` is answered.
  function changed(b, { state = true, picture = true } = {}) {
    if (state) b.version += 1;
    if (picture) {
      b.seq += 1;
      b.shot = null;
    }
    for (const w of [...b.waiters]) w();
  }

  function frame(b) {
    if (!b.shot) b.shot = { seq: b.seq, width: b.width, height: b.height, mime: "image/svg+xml", data: Buffer.from(draw(b, page(b)), "utf8").toString("base64") };
    return b.shot;
  }

  const none = () => ({ status: 409, body: { error: "No browser is open in this session", hint: "Open one from the Browser tab, or ask the agent to open a page." } });
  const away = () => ({ status: 409, body: { error: "There is no browser here", hint: view({}).why } });
  const state = (b) => ({ status: 200, body: { browser: view(b) } });

  function go(b, p, url) {
    // The empty page a browser starts on is nowhere to go back to.
    const kept = p.hist.slice(0, p.at + 1).filter((u) => u !== "about:blank");
    p.hist = [...kept, url];
    p.at = p.hist.length - 1;
    arrive(b, p);
  }

  // A page loads: busy for a moment, then drawn.
  function arrive(b, p) {
    Object.assign(p, { scroll: 0, hover: "", down: "", focus: "" });
    if (!load) {
      b.loading = false;
      return changed(b);
    }
    b.loading = true;
    changed(b);
    const made = b.made;
    after(load, () => {
      if (!b.open || b.made !== made || !b.loading) return;
      b.loading = false;
      changed(b);
    });
  }

  function click(b, p, e) {
    if (e.id === "go") p.clicks += 1;
    else if (e.id === "clear") {
      b.dialog = { kind: "confirm", message: "Clear the search?", default: "" };
      b.asked = "clear";
      return changed(b);
    } else if (e.id === "rename") {
      b.dialog = { kind: "prompt", message: "What is the shop called?", default: p.shop };
      b.asked = "rename";
      return changed(b);
    } else if (e.id === "help") {
      // A link that opens a second page: it becomes the one in front.
      const next = newPage("page-" + b.made + "-" + (b.pages.length + 1), e.href);
      next.shop = p.shop;
      b.pages.push(next);
      b.current = next.id;
      return arrive(b, next);
    } else if (e.id === "back") return go(b, p, e.href);
    changed(b, { state: false });
  }

  function event(b, p, ev, out) {
    if (!ev || typeof ev !== "object") return;
    if (ev.type === "mouse") {
      const x = Number(ev.x) || 0;
      const y = Number(ev.y) || 0;
      const e = under(b, p, x, y);
      out.cursor = cursorOf(e);
      if (ev.action === "move") {
        const over = e?.kind === "button" || e?.kind === "link" ? e.id : "";
        if (over !== p.hover) {
          p.hover = over;
          changed(b, { state: false });
        }
      } else if (ev.action === "down") {
        if (ev.button && ev.button !== "left") return;
        if (e?.kind === "select") {
          // Not passed to the page: the console draws the list itself.
          out.select = { ref: "at:" + Math.round(x) + "," + Math.round(y), x: e.x, y: e.y - p.scroll, w: e.w, h: e.h, options: SORTS.map((s) => ({ value: s.value, label: s.label, selected: s.value === p.sort, disabled: !!s.disabled })) };
          return;
        }
        const focus = e?.kind === "field" ? e.id : "";
        const down = e?.kind ? e.id : "";
        if (focus !== p.focus || down !== p.down) {
          p.focus = focus;
          p.down = down;
          changed(b, { state: false });
        }
      } else if (ev.action === "up") {
        const was = p.down;
        p.down = "";
        if (was && e?.id === was) click(b, p, e);
        else if (was) changed(b, { state: false });
      }
    } else if (ev.type === "wheel") {
      const next = clamp(p.scroll + (Number(ev.dy) || 0), 0, pageHeight(b, p) - b.height);
      if (next !== p.scroll) {
        p.scroll = next;
        changed(b, { state: false });
      }
    } else if (ev.type === "key") {
      if (ev.action !== "down") return;
      const mods = Number(ev.modifiers) || 0;
      if (mods & 6) {
        // Ctrl or Meta held: copy and cut answer with what is selected (here: the field).
        const k = String(ev.key || "").toLowerCase();
        if ((k === "c" || k === "x") && p.focus === "q" && p.typed) {
          out.copied = p.typed;
          if (k === "x") {
            p.typed = "";
            changed(b, { state: false });
          }
        }
        return;
      }
      if (p.focus !== "q") return;
      if (ev.key === "Backspace") p.typed = p.typed.slice(0, -1);
      else if (ev.key === "Enter") p.clicks += 1;
      else if (ev.key === "Escape") p.focus = "";
      else if (typeof ev.text === "string" && ev.text && ev.text !== "\r" && ev.text !== "\n") p.typed = (p.typed + ev.text).slice(0, 60);
      else return;
      changed(b, { state: false });
    } else if (ev.type === "text") {
      if (p.focus !== "q" || typeof ev.text !== "string" || !ev.text) return;
      p.typed = (p.typed + ev.text.replace(/[\r\n]+/g, " ")).slice(0, 60);
      changed(b, { state: false });
    }
  }

  // The agent at work on the page of BROWSER_SESSION: it types the next
  // search letter by letter, presses Search, and after the last one leaves
  // the page to the owner. Runs once, from the first poll.
  function play(b) {
    if (b.played || !pace || b.id !== BROWSER_SESSION || !b.open) return;
    b.played = true;
    const made = b.made;
    let at = 0;
    const type = (text, i) =>
      after(i === 0 ? pace * 8 : pace, () => {
        if (!b.open || b.made !== made) return;
        const p = b.pages[0];
        if (i === 0 && !b.agent) {
          b.agent = true;
          changed(b, { picture: false });
        }
        if (i < text.length) {
          p.typed = text.slice(0, i + 1);
          changed(b, { state: false });
          return type(text, i + 1);
        }
        p.clicks += 1;
        at += 1;
        if (at < AGENT_TYPES.length) {
          changed(b, { state: false });
          return type(AGENT_TYPES[at], 0);
        }
        b.agent = false;
        changed(b);
      });
    type(AGENT_TYPES[0], 0);
  }

  return {
    isOpen: (id) => !remote && !off && of(id).open,
    get: (id) => state(of(id)),

    /**
     * The long-poll: `{ done, cancel }`. `done` resolves with the answer at
     * once when the state's version is not `version` or a picture newer
     * than `seq` exists, and otherwise after at most `wait` seconds.
     */
    poll(id, { version = 0, seq = 0, wait = 20 } = {}) {
      const b = of(id);
      play(b);
      const answer = () => ({ status: 200, body: { browser: view(b), frame: b.open && !remote && !off && b.seq > seq ? frame(b) : null } });
      const due = () => view(b).version !== version || (b.open && b.seq > seq);
      const ms = clamp(Number(wait) || 0, 0, 25) * 1000;
      if (remote || off || due() || ms <= 0) return { done: Promise.resolve(answer()), cancel() {} };
      let finish = () => {};
      const done = new Promise((ok) => {
        // Not one of the quiet timers: someone waits on this answer.
        const timer = later(() => finish(), ms);
        const wake = () => {
          if (due()) finish();
        };
        finish = () => {
          clearTimeout(timer);
          b.waiters.delete(wake);
          ok(answer());
        };
        b.waiters.add(wake);
      });
      return { done, cancel: () => finish() };
    },

    /** `also`: more origins that are the console's own (the one the request came from). */
    open(id, body = {}, also = []) {
      if (remote || off) return away();
      const b = of(id);
      const to = addressOf(body.url, [...own, ...also]);
      if (to.error) return { status: 400, body: to };
      if (!b.open) start(b);
      if (body.fit !== undefined) b.fit = body.fit !== false;
      if (body.width !== undefined) b.width = clamp(whole(body.width, b.width), 320, 2560);
      if (body.height !== undefined) b.height = clamp(whole(body.height, b.height), 240, 1600);
      if (to.url) go(b, page(b), to.url);
      else changed(b);
      return state(b);
    },

    nav(id, body = {}) {
      const b = of(id);
      if (!b.open) return none();
      const p = page(b);
      const a = body.action;
      if (a === "back" && p.at > 0) {
        p.at -= 1;
        arrive(b, p);
      } else if (a === "forward" && p.at < p.hist.length - 1) {
        p.at += 1;
        arrive(b, p);
      } else if (a === "reload") {
        Object.assign(p, { typed: "", clicks: 0, sort: "match" });
        arrive(b, p);
      } else if (a === "stop") {
        if (b.loading) {
          b.loading = false;
          changed(b);
        }
      } else if (!["back", "forward"].includes(a)) return { status: 400, body: { error: "Unknown action", hint: "Use back, forward, reload or stop." } };
      return state(b);
    },

    input(id, body = {}) {
      const b = of(id);
      if (!b.open) return none();
      const out = { ok: true };
      // A page that waits on its dialog takes nothing else.
      if (b.dialog) return { status: 200, body: out };
      for (const ev of Array.isArray(body.events) ? body.events : []) {
        if (b.dialog || !b.open) break;
        event(b, page(b), ev, out);
      }
      return { status: 200, body: out };
    },

    select(id, body = {}) {
      const b = of(id);
      if (!b.open) return none();
      const p = page(b);
      const m = /^at:(-?\d+),(-?\d+)$/.exec(String(body.ref ?? ""));
      const e = m ? under(b, p, Number(m[1]), Number(m[2])) : null;
      const choice = SORTS.find((s) => s.value === body.value && !s.disabled);
      if (e?.kind !== "select" || !choice) return { status: 400, body: { error: "That list is not on the page any more", hint: "Click the list again." } };
      p.sort = choice.value;
      changed(b, { state: false });
      return { status: 200, body: { ok: true } };
    },

    resize(id, body = {}) {
      const b = of(id);
      if (!b.open) return none();
      b.width = clamp(whole(body.width, b.width), 320, 2560);
      b.height = clamp(whole(body.height, b.height), 240, 1600);
      b.fit = body.fit === true;
      if (["dark", "light", "auto"].includes(body.scheme)) b.scheme = body.scheme;
      const p = page(b);
      p.scroll = clamp(p.scroll, 0, pageHeight(b, p) - b.height);
      changed(b);
      return state(b);
    },

    dialog(id, body = {}) {
      const b = of(id);
      if (!b.open) return none();
      if (!b.dialog) return { status: 409, body: { error: "The page asks nothing", hint: "The question was answered already." } };
      const p = page(b);
      const yes = body.accept === true;
      if (yes) {
        if (b.asked === "clear") Object.assign(p, { typed: "", clicks: 0 });
        if (b.asked === "rename") {
          const name = String(body.text ?? b.dialog.default).trim().slice(0, 40);
          if (name) for (const t of b.pages) t.shop = name;
        }
      }
      b.dialog = null;
      b.asked = "";
      // Cancel leaves the page as it was: the state alone moves on.
      changed(b, { picture: yes });
      return state(b);
    },

    tab(id, body = {}) {
      const b = of(id);
      if (!b.open) return none();
      const t = b.pages.find((x) => x.id === body.id);
      if (!t) return { status: 404, body: { error: "No such page", hint: "It was closed already." } };
      if (body.close === true) {
        b.pages = b.pages.filter((x) => x !== t);
        // The last page closed: the browser has nothing left to show.
        if (!b.pages.length) {
          shut(b);
          return state(b);
        }
        if (b.current === t.id) b.current = b.pages[b.pages.length - 1].id;
      } else b.current = t.id;
      changed(b);
      return state(b);
    },

    probe(id, body = {}) {
      const b = of(id);
      if (!b.open) return none();
      const p = page(b);
      const e = under(b, p, Number(body.x) || 0, Number(body.y) || 0);
      return { status: 200, body: e ? { rect: { x: e.x, y: e.y - p.scroll, w: e.w, h: e.h }, label: nameOf(e) } : { rect: null, label: "" } };
    },

    pick(id, body = {}) {
      const b = of(id);
      if (!b.open) return none();
      const p = page(b);
      const e = under(b, p, Number(body.x) || 0, Number(body.y) || 0);
      if (!e) return { status: 404, body: { error: "Nothing is there", hint: "Point at something on the page." } };
      const attrs = (e.tag === "header" ? "" : ' id="' + e.id + '"') + (e.classes?.length ? ' class="' + e.classes.join(" ") + '"' : "") + (e.href ? ' href="' + esc(e.href) + '"' : "");
      return {
        status: 200,
        body: {
          pick: {
            url: urlOf(p),
            title: titleOf(p),
            selector: e.tag === "header" ? "body > header" : "#" + e.id,
            tag: e.tag,
            id: e.tag === "header" ? "" : e.id,
            classes: e.classes ?? [],
            text: e.kind === "field" || e.kind === "select" ? "" : e.text,
            html: e.kind === "field" ? "<input" + attrs + ' placeholder="Type a product name">' : "<" + e.tag + attrs + ">" + esc(e.text) + "</" + e.tag + ">",
            role: e.kind === "button" ? "button" : e.kind === "link" ? "link" : e.kind === "field" ? "textbox" : e.kind === "select" ? "combobox" : "",
            label: e.label ?? "",
            href: e.kind === "link" ? e.href : "",
            src: "",
            components: e.kind === "button" ? ["SearchForm", "Button"] : [],
            rect: { x: e.x, y: e.y - p.scroll, w: e.w, h: e.h },
          },
        },
      };
    },

    close(id) {
      const b = of(id);
      if (!remote && !off) shut(b);
      return state(b);
    },
  };
}

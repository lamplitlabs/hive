import assert from "node:assert/strict";
import { test } from "node:test";
import {
  CLOSED_KEPT,
  QUIET_MS,
  SIZES,
  addressText,
  buttonOf,
  closedAfter,
  closedIds,
  createClicks,
  createHolder,
  createInput,
  createLatest,
  createPoller,
  cursorOf,
  dialogCard,
  frameUrl,
  heldButton,
  keyEvent,
  keyFate,
  keyText,
  liveView,
  menuPlace,
  modifiersOf,
  pageLabel,
  pagePoint,
  pageSize,
  releasesAtOnce,
  retryDelay,
  sameSize,
  scaleWords,
  sizeChoice,
  stageBox,
  stageOf,
  wheelDelta,
} from "./browser-live-state.ts";

const key = (key, more = {}) => ({ key, code: more.code ?? "Key" + key.toUpperCase(), keyCode: more.keyCode ?? 65, altKey: false, ctrlKey: false, metaKey: false, shiftKey: false, ...more });
const move = (x, y) => ({ type: "mouse", action: "move", x, y, button: "none", clicks: 0, modifiers: 0 });
const press = (action, x = 1, y = 1) => ({ type: "mouse", action, x, y, button: "left", clicks: 1, modifiers: 0 });
const wheel = (dy, modifiers = 0) => ({ type: "wheel", x: 5, y: 5, dx: 0, dy, modifiers });
/** Lets every promise that is ready run. */
const settle = async () => {
  for (let i = 0; i < 20; i++) await Promise.resolve();
};
/** A promise the test ends by hand. */
const gate = () => {
  let open;
  let fail;
  const p = new Promise((ok, no) => {
    open = ok;
    fail = no;
  });
  return { p, open, fail };
};

test("the page is asked to be as large as the panel, inside the hub's limits", () => {
  assert.deepEqual(pageSize({ w: 616.4, h: 738.9 }), { width: 616, height: 738 });
  assert.deepEqual(pageSize({ w: 200, h: 100 }), { width: 320, height: 240 });
  assert.deepEqual(pageSize({ w: 5000, h: 3000 }), { width: 2560, height: 1600 });
  // A panel that is not laid out yet asks for nothing.
  assert.equal(pageSize(null), null);
  assert.equal(pageSize({ w: 0, h: 0 }), null);
  assert.equal(pageSize({ w: NaN, h: 400 }), null);
  assert.equal(sameSize({ width: 616, height: 738 }, { width: 616, height: 738 }), true);
  assert.equal(sameSize({ width: 616, height: 738 }, { width: 616, height: 703 }), false);
  assert.equal(sameSize(null, { width: 616, height: 738 }), false);
});

test("a page of a chosen size is drawn smaller to fit and never larger; one that follows the panel fills it", () => {
  // A phone page in a panel shorter than it: scaled down, in the middle.
  const phone = stageOf({ w: 616, h: 703 }, { width: 390, height: 844 }, false);
  assert.equal(Math.round(phone.scale * 1000), 833);
  assert.equal(Math.round(phone.width), 325);
  assert.equal(Math.round(phone.height), 703);
  assert.equal(Math.round(phone.left), 146);
  assert.equal(phone.top, 0);
  // A small page in a large panel keeps its size.
  const small = stageOf({ w: 1000, h: 1000 }, { width: 390, height: 844 }, false);
  assert.deepEqual([small.scale, small.width, small.height, small.left, small.top], [1, 390, 844, 305, 78]);
  // A page that follows the panel fills it while its new size is on the way.
  const fit = stageOf({ w: 800, h: 600 }, { width: 400, height: 300 }, true);
  assert.deepEqual([fit.scale, fit.width, fit.height, fit.left, fit.top], [2, 800, 600, 0, 0]);
  // Nothing to draw yet.
  assert.deepEqual(stageOf({ w: 0, h: 0 }, { width: 390, height: 844 }, false), { left: 0, top: 0, width: 0, height: 0, scale: 1 });
});

test("a point of the window becomes a point of the page, also on a page drawn smaller", () => {
  const rect = { left: 800, top: 176, width: 616, height: 738 };
  assert.deepEqual(pagePoint(1108, 382, rect, { width: 616, height: 738 }), { x: 308, y: 206, inside: true });
  // Drawn at half size: a panel pixel is two of the page's.
  assert.deepEqual(pagePoint(110, 60, { left: 100, top: 50, width: 195, height: 422 }, { width: 390, height: 844 }), { x: 20, y: 20, inside: true });
  // Beyond the edge: the nearest point on the page, and said so.
  assert.deepEqual(pagePoint(700, 100, rect, { width: 616, height: 738 }), { x: 0, y: 0, inside: false });
  assert.deepEqual(pagePoint(5000, 5000, rect, { width: 616, height: 738 }), { x: 615, y: 737, inside: false });
  assert.deepEqual(pagePoint(10, 10, { left: 0, top: 0, width: 0, height: 0 }, { width: 616, height: 738 }), { x: 0, y: 0, inside: false });
  assert.deepEqual(stageBox({ x: 28, y: 330, w: 112, h: 40 }, 0.5), { x: 14, y: 165, w: 56, h: 20 });
});

test("a list's choices open under its box, or above it when there is more room there", () => {
  const stage = { width: 616, height: 738, scale: 1 };
  const under = menuPlace({ x: 28, y: 240, w: 300, h: 36 }, stage, 3);
  assert.deepEqual(under, { left: 28, top: 278, width: 300, maxHeight: 100 });
  const over = menuPlace({ x: 28, y: 690, w: 300, h: 36 }, stage, 12);
  assert.equal(over.top, undefined);
  assert.equal(over.bottom, 50);
  assert.equal(over.maxHeight, 370);
  // A narrow box still gets a readable list, kept inside the page.
  const narrow = menuPlace({ x: 580, y: 10, w: 30, h: 20 }, stage, 2);
  assert.equal(narrow.width, 176);
  assert.equal(narrow.left, 440);
});

test("only a picture is shown as one", () => {
  assert.equal(frameUrl({ mime: "image/jpeg", data: "AAAA" }), "data:image/jpeg;base64,AAAA");
  assert.equal(frameUrl({ mime: "image/png", data: "AAAA" }), "data:image/png;base64,AAAA");
  assert.equal(frameUrl({ mime: "text/html", data: "AAAA" }), "");
  assert.equal(frameUrl({ mime: "image/png", data: "" }), "");
  assert.equal(frameUrl(null), "");
});

test("modifier keys and mouse buttons are named the way the hub counts them", () => {
  assert.equal(modifiersOf({ altKey: false, ctrlKey: false, metaKey: false, shiftKey: false }), 0);
  assert.equal(modifiersOf({ altKey: true, ctrlKey: false, metaKey: false, shiftKey: false }), 1);
  assert.equal(modifiersOf({ altKey: false, ctrlKey: true, metaKey: false, shiftKey: false }), 2);
  assert.equal(modifiersOf({ altKey: false, ctrlKey: false, metaKey: true, shiftKey: false }), 4);
  assert.equal(modifiersOf({ altKey: false, ctrlKey: false, metaKey: false, shiftKey: true }), 8);
  assert.equal(modifiersOf({ altKey: true, ctrlKey: true, metaKey: true, shiftKey: true }), 15);
  assert.deepEqual([0, 1, 2, 4, 3].map(heldButton), ["none", "left", "right", "middle", "left"]);
  assert.deepEqual([0, 1, 2, 3].map(buttonOf), ["left", "middle", "right", "none"]);
});

test("a second press soon after and close by is a double click, a third a triple", () => {
  let t = 1000;
  const clicks = createClicks(() => t);
  assert.equal(clicks(10, 10, "left"), 1);
  t += 200;
  assert.equal(clicks(12, 11, "left"), 2);
  t += 200;
  assert.equal(clicks(12, 11, "left"), 3);
  // A fourth starts over.
  t += 200;
  assert.equal(clicks(12, 11, "left"), 1);
  // Too late, too far, or another button: a first press.
  t += 600;
  assert.equal(clicks(12, 11, "left"), 1);
  t += 100;
  assert.equal(clicks(40, 11, "left"), 1);
  t += 100;
  assert.equal(clicks(40, 11, "right"), 1);
});

test("the wheel moves the page by page pixels", () => {
  const page = { width: 390, height: 844 };
  // A trackpad counts screen pixels: more of a page drawn at half size.
  assert.deepEqual(wheelDelta({ deltaX: 0, deltaY: 120, deltaMode: 0 }, 1, page), { dx: 0, dy: 120 });
  assert.deepEqual(wheelDelta({ deltaX: 10, deltaY: 120, deltaMode: 0 }, 0.5, page), { dx: 20, dy: 240 });
  // A mouse wheel counts lines, or pages.
  assert.deepEqual(wheelDelta({ deltaX: 0, deltaY: 3, deltaMode: 1 }, 0.5, page), { dx: 0, dy: 120 });
  assert.deepEqual(wheelDelta({ deltaX: 0, deltaY: -1, deltaMode: 2 }, 1, page), { dx: 0, dy: -844 });
  assert.deepEqual(wheelDelta({ deltaX: 0, deltaY: 50, deltaMode: 0 }, 0, page), { dx: 0, dy: 50 });
});

test("the pointer looks the way the page asks, when a stylesheet knows that look", () => {
  assert.equal(cursorOf("pointer"), "pointer");
  assert.equal(cursorOf(" Text "), "text");
  assert.equal(cursorOf("none"), "default");
  assert.equal(cursorOf("url(x.png), auto"), "default");
  assert.equal(cursorOf(""), "default");
  assert.equal(cursorOf(null), "default");
});

test("keys go to the page, except the console's own chords, a paste, and a character still being put together", () => {
  for (const mac of [true, false]) {
    const cmd = mac ? { metaKey: true } : { ctrlKey: true };
    assert.equal(keyFate(key("a"), mac), "page");
    assert.equal(keyFate(key("Enter", { code: "Enter", keyCode: 13 }), mac), "page");
    assert.equal(keyFate(key("Escape", { code: "Escape", keyCode: 27 }), mac), "page");
    assert.equal(keyFate(key("Tab", { code: "Tab", keyCode: 9 }), mac), "page");
    // Select all, copy, cut, undo are the page's.
    for (const k of ["a", "c", "x", "z"]) assert.equal(keyFate(key(k, cmd), mac), "page", k);
    // Search, reload, a new tab, closing the tab, zoom stay with the console.
    for (const k of ["k", "r", "t", "w", "l", "=", "-", "0"]) assert.equal(keyFate(key(k, cmd), mac), "console", k);
    assert.equal(keyFate(key("K", { ...cmd, shiftKey: true }), mac), "console");
    assert.equal(keyFate(key("F5", { code: "F5", keyCode: 116 }), mac), "console");
    // Paste is the console's own, which hands the text over.
    assert.equal(keyFate(key("v", cmd), mac), "paste");
    // An accent or an input method at work.
    assert.equal(keyFate(key("Dead"), mac), "compose");
    assert.equal(keyFate(key("a", { isComposing: true }), mac), "compose");
    assert.equal(keyFate(key("a", { keyCode: 229 }), mac), "compose");
  }
  // The inspector: Cmd+Option+I on a Mac, Ctrl+Shift+I elsewhere.
  assert.equal(keyFate(key("i", { metaKey: true, altKey: true }), true), "console");
  assert.equal(keyFate(key("I", { ctrlKey: true, shiftKey: true }), false), "console");
  // Ctrl on a Mac is not the command key: Ctrl+A goes to the page (start of line).
  assert.equal(keyFate(key("k", { ctrlKey: true }), true), "page");
  assert.equal(keyFate(key("Insert", { shiftKey: true, code: "Insert", keyCode: 45 }), false), "paste");
  assert.equal(keyFate(key("Insert", { shiftKey: true, code: "Insert", keyCode: 45 }), true), "page");
});

test("a key is sent with what it types, and its release without", () => {
  assert.equal(keyText(key("a")), "a");
  assert.equal(keyText(key("é")), "é");
  assert.equal(keyText(key("Enter")), "\r");
  assert.equal(keyText(key("Backspace")), "");
  assert.equal(keyText(key("a", { metaKey: true })), "");
  assert.equal(keyText(key("a", { ctrlKey: true })), "");
  assert.deepEqual(keyEvent(key("A", { shiftKey: true, repeat: true }), "down"), { type: "key", action: "down", key: "A", code: "KeyA", key_code: 65, text: "A", modifiers: 8, repeat: true });
  assert.deepEqual(keyEvent(key("A", { shiftKey: true, repeat: true }), "up"), { type: "key", action: "up", key: "A", code: "KeyA", key_code: 65, text: "", modifiers: 8, repeat: false });
  // macOS never tells of a key let go while Cmd is held.
  assert.equal(releasesAtOnce(key("a", { metaKey: true }), true), true);
  assert.equal(releasesAtOnce(key("Meta", { metaKey: true }), true), false);
  assert.equal(releasesAtOnce(key("a", { metaKey: true }), false), false);
  assert.equal(releasesAtOnce(key("a"), true), false);
});

test("what the owner does leaves one request at a time, in order, with the moves thinned", async () => {
  const sent = [];
  const gates = [];
  const answers = [];
  const input = createInput(
    (events) => {
      sent.push(events);
      const g = gate();
      gates.push(g);
      return g.p;
    },
    { answered: (a) => answers.push(a), gap: 0 },
  );
  input.push(press("down"));
  await settle();
  assert.equal(sent.length, 1);
  // While that one is on its way everything waits: a move takes the place
  // of the move before it, the wheel adds up, a press ends the thinning.
  input.push(move(1, 1), move(2, 2), move(3, 3));
  input.push(wheel(10), wheel(15));
  input.push(wheel(5, 2));
  input.push(press("up"), move(9, 9));
  await settle();
  assert.equal(sent.length, 1);
  assert.equal(input.busy(), true);
  gates[0].open({ ok: true, cursor: "text" });
  await settle();
  assert.equal(sent.length, 2);
  assert.deepEqual(sent[1], [move(3, 3), wheel(25), wheel(5, 2), press("up"), move(9, 9)]);
  gates[1].open({ ok: true });
  await settle();
  assert.deepEqual(answers, [{ ok: true, cursor: "text" }, { ok: true }]);
  assert.equal(input.busy(), false);
});

test("bare pointer moves leave about thirty times a second, a click at once", async () => {
  let t = 0;
  const slept = [];
  const sent = [];
  const input = createInput(
    async (events) => {
      sent.push(events);
      return { ok: true };
    },
    {
      gap: 33,
      now: () => t,
      sleep: async (ms) => {
        slept.push(ms);
        t += ms;
      },
    },
  );
  input.push(move(1, 1));
  await settle();
  assert.deepEqual(slept, []);
  t += 10;
  input.push(move(2, 2));
  await settle();
  assert.deepEqual(slept, [23]);
  assert.deepEqual(sent, [[move(1, 1)], [move(2, 2)]]);
  // A press does not wait for the gap.
  t += 1;
  input.push(press("down"));
  await settle();
  assert.deepEqual(slept, [23]);
  assert.equal(sent.length, 3);
});

test("a failure drops what waited, and a view that is gone sends nothing more", async () => {
  const sent = [];
  const gates = [];
  const failures = [];
  const input = createInput(
    (events) => {
      sent.push(events);
      const g = gate();
      gates.push(g);
      return g.p;
    },
    { failed: (e) => failures.push(e.message), gap: 0 },
  );
  input.push(press("down"));
  input.push(press("up"));
  await settle();
  gates[0].fail(new Error("gone"));
  await settle();
  // The release meant for the page that is gone never lands on the next one.
  assert.equal(sent.length, 1);
  assert.deepEqual(failures, ["gone"]);
  assert.equal(input.busy(), false);
  // It works again afterwards.
  input.push(press("down", 7, 7));
  await settle();
  assert.equal(sent.length, 2);
  input.stop();
  input.push(press("up", 7, 7));
  gates[1].open({ ok: true });
  await settle();
  assert.equal(sent.length, 2);
});

test("while picking, only the newest point is asked about, one question at a time", async () => {
  const asked = [];
  const gates = [];
  const got = [];
  const probe = createLatest(
    (p) => {
      asked.push(p);
      const g = gate();
      gates.push(g);
      return g.p;
    },
    (a, p) => got.push([a, p]),
    { gap: 0 },
  );
  probe.ask({ x: 1 });
  await settle();
  probe.ask({ x: 2 });
  probe.ask({ x: 3 });
  await settle();
  assert.deepEqual(asked, [{ x: 1 }]);
  gates[0].open("first");
  await settle();
  assert.deepEqual(asked, [{ x: 1 }, { x: 3 }]);
  // The pointer left: the point that waits is forgotten.
  probe.ask({ x: 4 });
  probe.drop();
  gates[1].open("third");
  await settle();
  assert.deepEqual(asked, [{ x: 1 }, { x: 3 }]);
  assert.deepEqual(got, [["first", { x: 1 }], ["third", { x: 3 }]]);
  // A question that fails does not end the asking.
  const failures = [];
  const flaky = createLatest(async (p) => {
    if (p === 1) throw new Error("no");
    return p;
  }, (a) => got.push(a), { gap: 0, failed: (e) => failures.push(e.message) });
  flaky.ask(1);
  await settle();
  flaky.ask(2);
  await settle();
  assert.deepEqual(failures, ["no"]);
  assert.equal(got[got.length - 1], 2);
  flaky.stop();
  flaky.ask(3);
  await settle();
  assert.equal(got[got.length - 1], 2);
});

test("the poll is tried again after 1 s, doubling to 10 s", () => {
  assert.deepEqual([0, 1, 2, 3, 4, 9].map(retryDelay), [1000, 2000, 4000, 8000, 10000, 10000]);
});

test("the one poll asks with what it holds, asks again when something came, and waits out a quick empty answer", async () => {
  let t = 0;
  const asks = [];
  const slept = [];
  const got = [];
  const answers = [
    { browser: { version: 4, open: true }, frame: { seq: 7 } },
    { browser: { version: 4, open: true }, frame: { seq: 8 } },
    // Nothing new, and it came at once: a hub that does not hold the poll.
    { browser: { version: 4, open: true }, frame: null },
    // The browser ended: its pictures count from the start again.
    { browser: { version: 5, open: false }, frame: null },
  ];
  let poller;
  poller = createPoller({
    version: 3,
    now: () => t,
    sleep: async (ms) => {
      slept.push(ms);
      t += ms;
    },
    ask: async (version, seq) => {
      asks.push([version, seq]);
      const a = answers.shift();
      if (!a) {
        poller.stop();
        throw new Error("hung up");
      }
      return a;
    },
    got: (a) => got.push(a.browser.version + ":" + (a.frame ? a.frame.seq : "-")),
  });
  await settle();
  await settle();
  assert.deepEqual(asks, [[3, 0], [4, 7], [4, 8], [4, 8], [5, 0]]);
  assert.deepEqual(got, ["4:7", "4:8", "4:-", "5:-"]);
  assert.deepEqual(slept, [QUIET_MS]);
});

test("a poll that fails is tried again later, unless the session is gone", async () => {
  const slept = [];
  let n = 0;
  const failures = [];
  let poller;
  poller = createPoller({
    now: () => 0,
    sleep: async (ms) => {
      slept.push(ms);
    },
    ask: async () => {
      n += 1;
      if (n <= 2) throw new Error("down");
      if (n === 3) return { browser: { version: 1, open: true }, frame: { seq: 1 } };
      throw new Error("no such session");
    },
    got: () => {},
    failed: (e, tries) => {
      failures.push(e.message + ":" + tries);
      return e.message !== "no such session";
    },
  });
  await settle();
  await settle();
  // Two failures wait 1 s then 2 s; an answer starts the count over; a session that is gone ends it.
  assert.deepEqual(failures, ["down:0", "down:1", "no such session:0"]);
  assert.deepEqual(slept, [1000, 2000]);
  assert.equal(n, 4);
  poller.stop();
});

test("a state that arrives late is dropped; a hub that started over is believed", () => {
  const hold = createHolder({ version: 3, name: "first" });
  // Asked for, then a newer one arrives from the poll, then the old answer comes.
  const asked = hold.stamp();
  assert.equal(hold.take({ version: 5, name: "poll" }, hold.stamp()).name, "poll");
  assert.equal(hold.take({ version: 4, name: "late" }, asked).name, "poll");
  assert.equal(hold.now().name, "poll");
  // A lower version asked for after the held one came is the truth.
  assert.equal(hold.take({ version: 1, name: "restarted" }, hold.stamp()).name, "restarted");
  // The same version again is taken (a write's answer carries the state it made).
  assert.equal(hold.take({ version: 1, name: "same" }, hold.stamp()).name, "same");
  const empty = createHolder();
  assert.equal(empty.now(), null);
  assert.equal(empty.take({ version: 0 }, empty.stamp()).version, 0);
});

test("what stands under the toolbar", () => {
  const open = { available: true, open: true, url: "http://localhost:5173/", loading: false, dialog: null };
  const shut = { ...open, open: false, url: "" };
  assert.equal(liveView({ state: null, hasFrame: false, wasOpen: false, opening: false }), "wait");
  assert.equal(liveView({ state: shut, hasFrame: false, wasOpen: false, opening: false }), "empty");
  assert.equal(liveView({ state: shut, hasFrame: false, wasOpen: true, opening: false }), "closed");
  assert.equal(liveView({ state: shut, hasFrame: false, wasOpen: true, opening: true }), "opening");
  // It runs and has sent no picture yet.
  assert.equal(liveView({ state: open, hasFrame: false, wasOpen: true, opening: false }), "opening");
  assert.equal(liveView({ state: open, hasFrame: true, wasOpen: true, opening: false }), "page");
  // The last picture of a browser that ended is not shown as its page.
  assert.equal(liveView({ state: shut, hasFrame: true, wasOpen: true, opening: false }), "closed");
});

test("a browser the owner closed is remembered until it is opened again", () => {
  assert.deepEqual(closedIds(null), []);
  assert.deepEqual(closedIds(""), []);
  assert.deepEqual(closedIds("not json"), []);
  assert.deepEqual(closedIds('{"a":1}'), []);
  assert.deepEqual(closedIds('["a", 3, "", null, "b"]'), ["a", "b"]);
  assert.deepEqual(closedAfter([], "a", true), ["a"]);
  assert.deepEqual(closedAfter(["a", "b"], "a", true), ["b", "a"]);
  assert.deepEqual(closedAfter(["a", "b"], "a", false), ["b"]);
  assert.deepEqual(closedAfter(["a"], "c", false), ["a"]);
  assert.deepEqual(closedAfter(["a"], "", true), ["a"]);
  // Only the newest are kept.
  const many = Array.from({ length: CLOSED_KEPT }, (_, i) => "s" + i);
  const next = closedAfter(many, "new", true);
  assert.equal(next.length, CLOSED_KEPT);
  assert.equal(next[0], "s1");
  assert.equal(next[next.length - 1], "new");
  assert.deepEqual(closedIds(JSON.stringify(next)), next);
});

test("the size menu names the page's size, and a size somebody else chose", () => {
  assert.equal(sizeChoice({ fit: true, width: 616, height: 738 }), "fit");
  assert.equal(sizeChoice({ fit: false, width: 390, height: 844 }), "phone");
  assert.equal(sizeChoice({ fit: false, width: 1440, height: 900 }), "desktop");
  assert.equal(sizeChoice({ fit: false, width: 1024, height: 768 }), "other");
  assert.deepEqual(SIZES.map((s) => s.id), ["fit", "phone", "tablet", "desktop"]);
  assert.equal(scaleWords({ width: 390, height: 844 }, 0.833), "390 × 844 · 83%");
  assert.equal(scaleWords({ width: 390, height: 844 }, 1), "390 × 844");
});

test("a page's own question is shown as a card that says who asks", () => {
  const url = "http://localhost:5173/";
  assert.deepEqual(dialogCard({ kind: "alert", message: "Saved.", default: "" }, url), { title: "localhost:5173 says", message: "Saved.", ok: "OK" });
  assert.deepEqual(dialogCard({ kind: "confirm", message: "Clear the search?", default: "" }, url), { title: "localhost:5173 says", message: "Clear the search?", ok: "OK", cancel: "Cancel" });
  assert.deepEqual(dialogCard({ kind: "prompt", message: "A name:", default: "Demo shop" }, url), { title: "localhost:5173 says", message: "A name:", ok: "OK", cancel: "Cancel", field: "Demo shop" });
  assert.deepEqual(dialogCard({ kind: "beforeunload", message: "", default: "" }, url), { title: "Leave this page?", message: "Changes you made may not be saved.", ok: "Leave", cancel: "Stay" });
  assert.equal(dialogCard({ kind: "alert", message: "Hi", default: "" }, "about:blank").title, "The page says");
});

test("a page is named by its title, else by its address", () => {
  assert.equal(pageLabel({ title: " Demo shop ", url: "http://localhost:5173/" }), "Demo shop");
  assert.equal(pageLabel({ title: "", url: "http://localhost:5173/help/" }), "localhost:5173/help");
  assert.equal(pageLabel({ title: "", url: "" }), "New page");
  assert.equal(addressText("about:blank"), "");
  assert.equal(addressText("http://localhost:5173/"), "http://localhost:5173/");
});

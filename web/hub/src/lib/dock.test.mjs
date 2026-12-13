import assert from "node:assert/strict";
import { afterEach, test } from "node:test";
import { readFileSync } from "node:fs";
import { DOCK_FOLDS, DOCK_SIZES, DOCK_WIDTH, dockClose, dockIsOpen, dockOpen, dockSubscribe, widestDock } from "./dock.ts";

// The page the store writes to: <html>'s data-dock and its --dock-size.
function page() {
  const dataset = {};
  const vars = new Map();
  const style = { setProperty: (k, v) => vars.set(k, v), removeProperty: (k) => vars.delete(k) };
  globalThis.document = { documentElement: { dataset, style } };
  dataset.width = () => vars.get("--dock-size");
  return dataset;
}

afterEach(() => {
  delete globalThis.document;
});

test("no open panel takes no room", () => {
  assert.equal(widestDock([]), null);
});

test("the widest open panel decides the column's width", () => {
  assert.equal(widestDock(["detail"]), "detail");
  assert.equal(widestDock(["detail", "reading", "run"]), "reading");
  assert.equal(widestDock(["run", "detail"]), "run");
  // Every size is ranked, narrowest first.
  assert.deepEqual([...DOCK_SIZES], ["detail", "run", "reading"]);
});

test("the page is told while a panel is open, and no longer once the last one closed", () => {
  const html = page();
  const form = {};
  dockOpen(form, "detail");
  assert.equal(html.dock, "detail");
  assert.equal(html.width(), "480px");
  dockClose(form);
  assert.equal("dock" in html, false);
  assert.equal(html.width(), undefined);
});

test("every size has a width, and a wider size is a wider column", () => {
  const px = DOCK_SIZES.map((s) => parseInt(DOCK_WIDTH[s], 10));
  assert.deepEqual(px, [...px].sort((a, b) => a - b));
  assert.ok(px.every((n) => n > 0));
});

test("a panel opened from inside another widens the column, and closing it gives the first its width back", () => {
  const html = page();
  const record = {};
  const edit = {};
  dockOpen(record, "detail");
  dockOpen(edit, "reading");
  assert.equal(html.dock, "reading");
  assert.equal(html.width(), "640px");
  dockClose(edit);
  assert.equal(html.dock, "detail");
  assert.equal(html.width(), "480px");
  dockClose(record);
  assert.equal("dock" in html, false);
});

test("a panel that changes size keeps one place in the column", () => {
  const html = page();
  const panel = {};
  dockOpen(panel, "detail");
  dockOpen(panel, "run");
  assert.equal(html.dock, "run");
  dockClose(panel);
  assert.equal("dock" in html, false);
});

test("closing a panel that never opened changes nothing", () => {
  const html = page();
  const form = {};
  dockOpen(form, "run");
  dockClose({});
  assert.equal(html.dock, "run");
  dockClose(form);
});

test("without a page (the build's prerender) opening and closing do nothing", () => {
  const form = {};
  assert.doesNotThrow(() => {
    dockOpen(form, "detail");
    dockClose(form);
  });
});

test("whoever listens hears the column open and close", () => {
  page();
  let heard = 0;
  const stop = dockSubscribe(() => heard++);
  const form = {};
  assert.equal(dockIsOpen(), false);
  dockOpen(form, "detail");
  assert.equal(dockIsOpen(), true);
  assert.equal(heard, 1);
  dockClose(form);
  assert.equal(dockIsOpen(), false);
  assert.equal(heard, 2);
  stop();
  dockOpen(form, "detail");
  dockClose(form);
  assert.equal(heard, 2);
});

// The fold is CSS (the `collapsed` variant and --side-w in globals.css); React
// reads DOCK_FOLDS for the rail's tooltips. The two must name the same windows,
// and the upper one must be where the wide sidebar, the page's least width and
// the widest column fit side by side.
test("the stylesheet and the store fold the sidebar in the same windows", () => {
  const css = readFileSync(new URL("../app/globals.css", import.meta.url), "utf8");
  const [, from, to] = /min-width: (\d+)px\) and \(max-width: ([\d.]+)px\)/.exec(DOCK_FOLDS);
  assert.ok(css.includes("@media (min-width: " + from + "px) and (max-width: " + to + "px) {\n  html[data-dock] {\n    --side-w: 64px;"), "--side-w folds in " + DOCK_FOLDS);
  const rem = (px) => Number(px) / 16 + "rem";
  const upper = Math.ceil(Number(to));
  assert.ok(css.includes("@media (width >= " + rem(from) + ") and (width < " + rem(upper) + ") {\n    &:is([data-dock] *)"), "the collapsed variant folds in " + DOCK_FOLDS);
  const side = Number(/--side-w: (\d+)px;/.exec(css)[1]);
  const page = Number(/100vw - var\(--side-w\) - ([\d.]+)rem\)\);\n  }\n}\n@media \(min-width: 1280px\) and/.exec(css)[1]) * 16;
  const widest = Math.max(...DOCK_SIZES.map((s) => parseInt(DOCK_WIDTH[s], 10)));
  assert.equal(side + page + widest, upper);
});

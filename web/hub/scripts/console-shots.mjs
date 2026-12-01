// The pictures scripts/console-pictures.mjs takes: one entry per file
// docs/how-to/images/console-<name>.webp, each the part of a page its docs page
// talks about.
//
// A docs page shows a picture at most 814 points wide (its column at 1440), so
// a whole 1440 screen there has words 7 points high. Each picture is therefore
// taken in a narrower window (1024 is the narrowest that keeps the sidebar, as
// a rail) at twice the pixels, and cut to a region about as wide as the column:
// shown at 1440, the console's words keep 11 points or more. A dialog is cut
// to the dialog.
//
// SCREENS, at the end, are the landing page's pictures instead (--screens).
//
// Fields: name; path (the console address); viewport (default 1024 by 900);
// ready (a selector that is visible once the page has its data); act (clicks
// that open what the picture shows); clip (the region: an element's box, or
// the union of several, grown by `pad` and kept inside the window).

const RAIL = 64; // the sidebar folded to its rail (hive.sidebar=collapsed)
const GUTTER = 24; // the main column's padding past the rail

/**
 * The lowest y at or above `limit` that no line of text and no card crosses,
 * between x0 and x1: where a picture can end without cutting a word or a box.
 */
async function gapAbove(page, limit, x0 = 0, x1 = Infinity) {
  return page.evaluate(
    ({ limit, x0, x1 }) => {
      const spans = [];
      const inX = (r) => r.right > x0 && r.left < x1 && r.width > 0 && r.height > 0;
      const walker = document.createTreeWalker(document.querySelector("main") ?? document.body, NodeFilter.SHOW_TEXT);
      const range = document.createRange();
      // A line a clamped paragraph or a scrolled box hides still has a box: cut it to what its clipping ancestors show.
      const shown = (el) => {
        let top = -Infinity;
        let bottom = Infinity;
        for (let a = el; a && a !== document.body; a = a.parentElement) {
          const cs = getComputedStyle(a);
          if (cs.overflowY === "visible" && cs.overflow === "visible") continue;
          const r = a.getBoundingClientRect();
          top = Math.max(top, r.top);
          bottom = Math.min(bottom, r.bottom);
        }
        return [top, bottom];
      };
      for (let n = walker.nextNode(); n; n = walker.nextNode()) {
        if (!n.textContent.trim() || !n.parentElement) continue;
        const [top, bottom] = shown(n.parentElement);
        range.selectNodeContents(n);
        for (const r of range.getClientRects()) {
          const t = Math.max(r.top, top);
          const b = Math.min(r.bottom, bottom);
          if (inX(r) && b - t > 2) spans.push([t, b]);
        }
      }
      for (const el of document.querySelectorAll("main *")) {
        const cs = getComputedStyle(el);
        if (parseFloat(cs.borderTopWidth) === 0 && parseFloat(cs.borderBottomWidth) === 0) continue;
        const r = el.getBoundingClientRect();
        if (inX(r) && r.height < 420) spans.push([r.top, r.bottom]);
      }
      let y = Math.floor(limit);
      for (; y > 0; y--) if (!spans.some(([t, b]) => t < y + 2 && b > y - 10)) break;
      return y;
    },
    { limit, x0, x1: Number.isFinite(x1) ? x1 : 1e9 },
  );
}

/** The union of the boxes of `selectors` (each the first visible match), grown by pad, inside the window, ending in a gap. */
async function region(page, selectors, { pad = 16, top, bottom, left, right, gap = true } = {}) {
  const boxes = [];
  for (const sel of selectors) {
    const box = await page.locator(sel).first().boundingBox();
    if (!box) throw new Error(`nothing to measure: ${sel}`);
    boxes.push(box);
  }
  const vp = page.viewportSize();
  const x0 = Math.max(0, left ?? Math.min(...boxes.map((b) => b.x)) - pad);
  const y0 = Math.max(0, top ?? Math.min(...boxes.map((b) => b.y)) - pad);
  const x1 = Math.min(vp.width, right ?? Math.max(...boxes.map((b) => b.x + b.width)) + pad);
  const want = Math.min(vp.height, bottom ?? Math.max(...boxes.map((b) => b.y + b.height)) + pad);
  const y1 = gap ? await gapAbove(page, want, x0, x1) : want;
  return { x: Math.round(x0), y: Math.round(y0), width: Math.round(x1 - x0), height: Math.round(y1 - y0) };
}

/** The page's own column, right of the rail, from the top bar's foot down to the gap above `to`'s foot (or the window's). */
const column = (to) => async (page) => {
  const vp = page.viewportSize();
  let bottom = vp.height;
  if (to) {
    const b = await page.locator(to).first().boundingBox();
    if (!b) throw new Error(`nothing to measure: ${to}`);
    bottom = Math.min(vp.height, b.y + b.height + 16);
  } else {
    // A page shorter than the window ends under its last line, not at the window's foot.
    const last = await page.evaluate(() => {
      let y = 0;
      for (const el of document.querySelectorAll("main *")) {
        const r = el.getBoundingClientRect();
        if (r.width > 0 && r.height > 0 && getComputedStyle(el).visibility !== "hidden") y = Math.max(y, r.bottom);
      }
      return y;
    });
    bottom = Math.min(vp.height, last + 24);
  }
  return region(page, ["main#main"], { left: RAIL + GUTTER - 16, right: vp.width - GUTTER + 16, top: 48, bottom });
};

// A dialog stands over the page: cut to its own box, and a little of the dimmed page round it.
const dialog = (page) => region(page, ['[role="dialog"]'], { pad: 12, gap: false });
const click = (name) => async (page) => {
  await page.getByRole("button", { name, exact: true }).first().click();
  await page.locator('[role="dialog"]').first().waitFor({ state: "visible" });
};

// An open session or task shows its conversation alone until "Show work" in
// its header is pressed (the choice stays in the browser, hive.chat.work), and
// the panel beside it is in the page but empty and hidden until then. These
// pictures show the work beside the conversation, so each waits for the
// button, presses it and waits for the panel.
const WORK = 'main aside[aria-label="Work of this session"]';
const WORK_BUTTON = 'main button[aria-pressed]:has-text("Show work")';
const showWork = async (page) => {
  await page.locator(WORK_BUTTON).first().click();
  await page.locator(WORK).first().waitFor({ state: "visible" });
};

export const SHOTS = [
  // console-tour.md, Sessions first; console.md
  { name: "sessions", path: "/chat/", ready: "#hard-stops", clip: column() },
  // console-tour.md, Tasks; console.md. At 1024 the board's four columns stand two by two.
  { name: "tasks", path: "/tasks/", ready: "#col-done", clip: column("#col-done") },
  // console-tour.md, Sessions: a session's steps and, after Show work, the work beside them.
  // An open session takes the whole page, so the window is the narrowest (1024):
  // the transcript and the work panel then fill about the column the others are cut to.
  {
    name: "session",
    path: "/chat/?id=chat-20261018T091500-a1b2c3",
    ready: WORK_BUTTON,
    act: showWork,
    clip: (page) => region(page, ["main section:has(> header)", WORK], { pad: 8, top: 48, bottom: 892 }),
  },
  // console-tour.md: a task open in Sessions, its work shown the same way.
  {
    name: "task",
    path: "/chat/?task=TASK-002",
    ready: WORK_BUTTON,
    act: showWork,
    clip: (page) => region(page, ["main section:has(> header)", WORK], { pad: 8, top: 48, bottom: 892 }),
  },
  // console-tour.md, A project's page
  { name: "project", path: "/project/?slug=demo-app", ready: "#goal", clip: column() },
  { name: "self-improvement", path: "/project/?slug=demo-app&tab=evolution", viewport: { width: 1024, height: 1000 }, ready: "text=Test cases", clip: column() },
  // console-tour.md, Knowledge
  { name: "votes", path: "/votes/", ready: "text=Agreed", clip: column() },
  // console-tour.md, System
  { name: "runs", path: "/harness/", ready: "#runs-live", clip: column("main table") },
  { name: "machines", path: "/compute/", ready: "text=Waiting for you", clip: column() },
  { name: "connections", path: "/connections/", viewport: { width: 1024, height: 1100 }, ready: "#tools", clip: column("#tools") },
  { name: "automations", path: "/automations/", viewport: { width: 1024, height: 1000 }, ready: "text=New automation", clip: column() },
  // console-tour.md, Settings; models.md
  { name: "settings", path: "/settings/", ready: "#owner", clip: column("#owner") },
  { name: "settings-harness", path: "/settings/#harness", ready: "#harness h2", clip: column() },
  // console.md, Records: a proposed decision open beside the list.
  {
    name: "decision",
    path: "/records/?id=ADR-002",
    viewport: { width: 1280, height: 900 },
    ready: "#at-a-glance",
    clip: (page) => region(page, ["main aside:has(#at-a-glance)"], { pad: 0, top: 48, bottom: 900 }),
  },
  // The dialogs, each on the page of its guide.
  { name: "new-task", path: "/tasks/", ready: "#col-done", act: click("New task"), clip: dialog },
  { name: "add-machine", path: "/compute/", ready: "text=Waiting for you", act: click("Add a machine"), clip: dialog },
  { name: "add-tool", path: "/connections/", ready: "#tools", act: click("Add connection"), clip: dialog },
  { name: "new-automation", path: "/automations/", ready: "text=New automation", act: click("New automation"), clip: dialog },
  { name: "add-project", path: "/chat/", sidebar: "open", ready: "#hard-stops", act: click("Add a project"), clip: dialog },
];

// The landing page's pictures (web/site/public/console/, taken with --screens):
// whole pages at 1440 by 900 with the sidebar open, as the console first opens on
// a laptop. The site cuts them itself, at points measured on these pictures (HERO
// and STORY in web/site/src/app/page.tsx), so a change to a page here moves those
// points. The hero also has the Sessions page at twice the pixels, for a screen
// that has them. On Sessions the decisions start folded to one line (how many
// wait, and Review); `fold` closes whatever stands open in them, should
// anything, so the picture shows the page as it first opens.
const fold = async (page) => {
  for (const row of await page.locator('#hard-stops [aria-expanded="true"]').all()) await row.click();
  await page.locator('#hard-stops [aria-expanded="true"]').first().waitFor({ state: "detached" });
};
const SCREEN = { viewport: { width: 1440, height: 900 }, sidebar: "open", scale: 1 };
export const SCREENS = [
  { ...SCREEN, name: "sessions", path: "/chat/", ready: "#hard-stops", act: fold },
  { ...SCREEN, name: "sessions-2x", path: "/chat/", ready: "#hard-stops", act: fold, scale: 2 },
  { ...SCREEN, name: "new-task", path: "/tasks/", ready: "#col-done", act: click("New task") },
  { ...SCREEN, name: "task", path: "/chat/?task=TASK-002", ready: WORK_BUTTON, act: showWork },
  { ...SCREEN, name: "tasks", path: "/tasks/", ready: "#col-done" },
  { ...SCREEN, name: "runs", path: "/harness/", ready: "#runs-live" },
];

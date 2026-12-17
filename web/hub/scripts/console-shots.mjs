// The pictures scripts/console-pictures.mjs takes: one entry per file
// docs/how-to/images/console-<name>.webp, each the part of a page its docs page
// talks about.
//
// A docs page shows a picture at most 814 points wide (its column at 1440), so
// a whole 1440 screen there has words 7 points high. Each picture is therefore
// taken in a narrower window (1024 is the narrowest that keeps the sidebar, as
// a rail) at twice the pixels, and cut to a region about as wide as the column:
// shown at 1440, the console's words keep 11 points or more. A form is cut to
// the side column it opens in.
//
// SCREENS, at the end, are the landing page's pictures instead (--screens).
//
// Fields: name; path (the console address); viewport (default 1024 by 900);
// ready (a selector that is visible once the page has its data); fresh (the
// mock answers as a machine Hive was just installed on, MOCK_FRESH); mode
// ("work" opens the console in Work, hive.mode; Code otherwise); act (clicks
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

// A form opens in the side column, which is as tall as the window whatever the
// form's length. So the window is first made as tall as the form needs (found
// in a short window, where the column's scroller says how much it holds), and
// the picture is then cut to the column: it ends under the form's buttons. A
// form longer than the picture's window (a long list to pick from) keeps the
// window's height and scrolls inside, as it does for the person using it.
const DIALOG = '[role="dialog"]';
const dialog = async (page) => {
  const { width, height } = page.viewportSize();
  await page.setViewportSize({ width, height: 320 });
  await page.waitForTimeout(150);
  const need = await page.evaluate((sel) => {
    const box = document.querySelector(sel);
    const scrolls = (el) => /auto|scroll/.test(getComputedStyle(el).overflowY);
    let more = 0;
    for (const el of [box, ...box.querySelectorAll("*")]) {
      if (!scrolls(el) || el.scrollHeight <= el.clientHeight) continue;
      // The column's own scroller, not a list or a text box scrolling inside it.
      let inner = false;
      for (let up = el.parentElement; up && box.contains(up); up = up.parentElement) if (scrolls(up)) inner = true;
      if (!inner) more = Math.max(more, el.scrollHeight - el.clientHeight);
    }
    return Math.ceil(box.getBoundingClientRect().height + more);
  }, DIALOG);
  await page.setViewportSize({ width, height: Math.min(height, need) });
  await page.waitForTimeout(300);
  return region(page, [DIALOG], { pad: 0, gap: false });
};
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
// A Work session's button names what its column holds: the files.
const FILES_BUTTON = 'main button[aria-pressed]:has-text("Show files")';
const showFiles = async (page) => {
  await page.locator(FILES_BUTTON).first().click();
  await page.locator(WORK + ' [data-testid="work-side"]').first().waitFor({ state: "visible" });
};

// The issue trackers sit below the tools and the skills on Connections: the
// page is scrolled until the section stands under the top bar.
const toTrackers = async (page) => {
  for (let i = 0; i < 2; i++) {
    await page.evaluate(() => {
      const s = document.querySelector("#trackers");
      window.scrollTo(0, s.getBoundingClientRect().top + window.scrollY - 76);
    });
    await page.waitForTimeout(300);
  }
};
// The Add dialog as the guide's reader fills it in: Jira Cloud, a project key,
// a reference to the token, then Try it and the mock's answer.
const tryTracker = async (page) => {
  await toTrackers(page);
  await page.locator("#trackers").getByRole("button", { name: "Add tracker", exact: true }).click();
  await page.locator("#tracker-url").waitFor({ state: "visible" });
  await page.fill("#tracker-url", "https://acme.atlassian.net");
  await page.fill("#tracker-scope", "WEB");
  await page.fill("#tracker-user", "dana@acme.example");
  await page.fill("#tracker-secret", "keychain://hive/web-jira");
  await page.click("#tracker-project");
  await page.getByRole("option", { name: "demo-app" }).first().click();
  await page.getByRole("button", { name: "Try it", exact: true }).click();
  await page.locator('[data-try="ok"]').waitFor({ state: "visible" });
};

// The Add a project dialog on its second way, "Start a new one", as the
// guide's reader fills it in: a name and what the project should be. The
// repository field shows once the mock has said who is signed in to GitHub.
const startNew = async (page) => {
  await click("Add a project")(page);
  await page.getByRole("radio", { name: "Start a new one", exact: true }).click();
  await page.fill("#np-name", "Recipe box");
  await page.fill("#np-about", "A web app where a family keeps its recipes: add one with a photo, search by ingredient, and print a shopping list for the week.");
  await page.locator("#np-repo").waitFor({ state: "visible" });
};

// The Connect a provider wizard is opened by the Settings address: `connect=1`
// on its first step, `connect=<name>` on that provider's Connect step
// (components/settings/harness.tsx). `step` is the wizard showing that title.
const WIZARD = '[role="dialog"]';
const wizard = (name = "1") => `/settings/?connect=${name}#harness`;
const step = (title) => `${WIZARD}:has-text("${title}")`;
const forward = async (page, title) => {
  await page.locator(WIZARD).getByRole("button", { name: "Continue", exact: true }).click();
  await page.locator(step(title)).first().waitFor({ state: "visible" });
};
// A made-up key of the shape the mock takes. The Review step shows its last four characters.
const KEY = "sk-example-key-0000";
// From the first step to the Connect step of the provider `title`, with a key
// in place. Picking the provider asks the hub how it is connected, and the
// picture waits for that answer before it reads the step: until it lands the
// step shows the key field whatever the answer. The mock keeps a login for
// the whole run, so a later picture of the same provider finds it connected
// and has nothing to paste. A pasted key is confirmed by a note over the
// page, which the picture waits out.
const connected = (name, title) => async (page) => {
  const answered = page.waitForResponse((r) => r.url().includes("/harness/providers/" + name));
  await page
    .locator(`${WIZARD} [role="radio"]`)
    .filter({ has: page.getByText(title, { exact: true }) })
    .click();
  await answered;
  await forward(page, "Connect " + title);
  const field = page.locator(`${WIZARD} input[type="password"]`);
  if (await field.isVisible()) {
    await field.fill(KEY);
    // Enter in the field is its Connect button; the step's own name in the row of steps is a button called Connect too.
    await field.press("Enter");
    await page.locator("[data-sonner-toast]").first().waitFor({ state: "visible" });
    await page.locator("[data-sonner-toast]").first().waitFor({ state: "detached" });
  }
  await page.locator(`${WIZARD} >> text=Connected.`).first().waitFor({ state: "visible" });
};
const toModels = (name, title) => async (page) => {
  await connected(name, title)(page);
  await forward(page, "Choose the models");
  await page.locator(`${WIZARD} >> text=Main model`).first().waitFor({ state: "visible" });
};
const toReview = (name, title) => async (page) => {
  await toModels(name, title)(page);
  await forward(page, "Review and switch");
};
// A sign-in with a code: the wizard after Sign in with <who>, while it waits for the approval.
const signIn = (who) => async (page) => {
  await page.locator(WIZARD).getByRole("button", { name: `Sign in with ${who}`, exact: true }).click();
  await page.locator(`${WIZARD} >> text=Copy code`).first().waitFor({ state: "visible" });
};
// A local server answers as the step opens: the picture waits for the count of its models.
const reached = async (page) => {
  await page.locator(`${WIZARD} >> text=Reached it`).first().waitFor({ state: "visible" });
};

export const SHOTS = [
  // install.md: what the first `hive hub` shows on a machine Hive was just installed on.
  { name: "first-run", path: "/chat/", fresh: true, ready: "#sessions-setup", clip: column('section[aria-labelledby="sessions-setup"]') },
  // console-tour.md, Sessions first; console.md
  // Tall enough for the whole of Needs you: at 900 its list runs past the window's foot and the cut lands above it.
  { name: "sessions", path: "/chat/", viewport: { width: 1024, height: 1300 }, ready: "#hard-stops", clip: column() },
  // console-tour.md, Tasks; console.md. At 1024 the board's four columns stand two by two.
  // Tall enough for the demo's three planned tasks (two of them filed by an issue tracker) above Asked you and Done.
  { name: "tasks", path: "/tasks/", viewport: { width: 1024, height: 1200 }, ready: "#col-done", clip: column("#col-done") },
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
  // console.md, Sessions: a question whose choices are looks, the takes side by side with a button each.
  // The picture waits for the three takes to be drawn, and is cut to the card.
  {
    name: "question-takes",
    path: "/chat/?id=chat-20261018T103000-a11ce5",
    ready: "[data-takes]",
    act: async (page) => {
      await page.waitForFunction(() => {
        const all = [...document.querySelectorAll("[data-takes] img")];
        return all.length > 0 && all.every((i) => i.complete && i.naturalWidth > 0);
      });
    },
    clip: (page) => region(page, ['[aria-label="The agent asked a question"]'], { pad: 12, gap: false }),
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
  // The Overview is two columns of lists with no clear band across both, so the window is tall enough to hold the whole page and the cut ends under its last line.
  { name: "project", path: "/project/?slug=demo-app", viewport: { width: 1024, height: 1200 }, ready: "text=In this project", clip: column() },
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
    // 1464 is the narrowest window in which the column has its full reading width beside the page.
    viewport: { width: 1464, height: 900 },
    ready: "#at-a-glance",
    clip: (page) => region(page, ["main aside:has(#at-a-glance)"], { pad: 0, top: 0, bottom: 900 }),
  },
  // work-mode.md: Work's pages. The first keeps the sidebar open, for the Code | Work
  // switch, Work's pages and the projects and sessions under them; the others are cut
  // to the page's column.
  { name: "work-sessions", path: "/chat/", mode: "work", sidebar: "open", ready: '[data-testid="work-side-session"]', clip: (page) => region(page, ["body"], { pad: 0, top: 0, bottom: 760 }) },
  // A Work project's page, the sidebar open on its folder: what it is about, what it remembers, its sessions.
  { name: "work-project", path: "/chat/?project=WP-001", mode: "work", sidebar: "open", ready: '[data-testid="work-page-session"]', clip: (page) => region(page, ["body"], { pad: 0, top: 0, bottom: 760 }) },
  // What Work remembers: the memory every Work session reads and each project's own.
  { name: "work-memory", path: "/memory/", mode: "work", ready: "main h1", clip: column() },
  // A Work session with its progress and its files beside it: what it made, changed and removed, and Put back.
  {
    name: "work-session",
    path: "/chat/?id=chat-20261205T101500-f1a4ce",
    mode: "work",
    ready: FILES_BUTTON,
    act: showFiles,
    clip: (page) => region(page, ["main section:has(> header)", WORK], { pad: 8, top: 48, bottom: 892 }),
  },
  // The document in the working folder and the two artifacts below it, with their own download buttons.
  {
    name: "work-artifacts",
    path: "/chat/?id=chat-20261204T160000-b0a2d9",
    mode: "work",
    ready: FILES_BUTTON,
    act: showFiles,
    clip: (page) => region(page, ['[data-testid="work-file"]', '[aria-label="Files the agent left for you"]'], { gap: false }),
  },
  { name: "work-files", path: "/files/", mode: "work", viewport: { width: 1024, height: 1100 }, ready: '[data-testid="files-session"]', clip: column() },
  { name: "work-tools", path: "/connections/", mode: "work", ready: '[data-testid="work-presets"]', clip: column() },
  // The dialogs, each on the page of its guide.
  { name: "new-task", path: "/tasks/", ready: "#col-done", act: click("New task"), clip: dialog },
  { name: "add-machine", path: "/compute/", ready: "text=Waiting for you", act: click("Add a machine"), clip: dialog },
  { name: "add-tool", path: "/connections/", ready: "#tools", act: click("Add connection"), clip: dialog },
  // A window tall enough for the whole form: it is 910 points long.
  { name: "new-automation", path: "/automations/", viewport: { width: 1024, height: 1000 }, ready: "text=New automation", act: click("New automation"), clip: dialog },
  // issue-trackers.md: the trackers on Connections, and the Add dialog filled in and tried.
  { name: "trackers", path: "/connections/", viewport: { width: 1024, height: 1100 }, ready: "#trackers article", act: toTrackers, clip: (page) => region(page, ["#trackers"], { pad: 16 }) },
  { name: "add-tracker", path: "/connections/", viewport: { width: 1024, height: 1300 }, ready: "#trackers article", act: tryTracker, clip: dialog },
  { name: "add-project", path: "/chat/", sidebar: "open", ready: "#hard-stops", act: click("Add a project"), clip: dialog },
  // A window tall enough for the whole form: started from nothing, it is about 950 points long.
  { name: "new-project", path: "/chat/", sidebar: "open", viewport: { width: 1024, height: 1100 }, ready: "#hard-stops", act: startNew, clip: dialog },
  // provider-key.md, provider-sign-in.md, provider-local.md: the steps of the
  // Connect a provider wizard, each cut to the dialog. Only OpenAI is given a
  // key here, and after the picture of its empty key field.
  { name: "provider-pick", path: wizard(), ready: step("Choose a model provider"), clip: dialog },
  { name: "provider-key", path: wizard("openai"), ready: step("Connect OpenAI"), clip: dialog },
  { name: "provider-models", path: wizard(), ready: step("Choose a model provider"), act: toModels("openai", "OpenAI"), clip: dialog },
  { name: "provider-review", path: wizard(), ready: step("Choose a model provider"), act: toReview("openai", "OpenAI"), clip: dialog },
  { name: "provider-anthropic", path: wizard("anthropic"), ready: step("Connect Anthropic Claude"), clip: dialog },
  { name: "provider-code", path: wizard("github-models"), ready: step("Connect GitHub Models"), act: signIn("GitHub"), clip: dialog },
  { name: "provider-azure", path: wizard("azure-openai"), ready: step("Connect Azure OpenAI"), clip: dialog },
  { name: "provider-local", path: wizard("ollama"), ready: step("Connect Ollama"), act: reached, clip: dialog },
  { name: "provider-custom", path: wizard("custom"), ready: step("Connect Another OpenAI-compatible server"), clip: dialog },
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

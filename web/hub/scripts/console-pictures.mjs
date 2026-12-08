#!/usr/bin/env node
// Takes the pictures of the console the docs show (docs/how-to/images/console-*.webp)
// from the console's static export served by the mock, with the fixtures pinned
// (mock/pin.mjs): a made-up owner, the runner on, a provider connected and one
// clock for the mock and the browser. Run twice, it writes the same pictures.
//
//   cd web/hub && npm run build      # the export the pictures are taken of (out/)
//   node scripts/console-pictures.mjs [--only NAME[,NAME]] [--out DIR] [--screens]
//
// --only takes some of the pictures; --out writes them elsewhere than docs/how-to/images
// (to compare two runs); --screens takes the landing page's pictures instead
// (SCREENS in console-shots.mjs: whole pages at 1440 by 900, the sidebar open),
// into web/site/public/console unless --out names another folder.
//
// playwright-core is no dependency of the hub: it is fetched by npx at the
// version below (PLAYWRIGHT_CORE names a playwright-core folder to use instead).
// A dev dependency would put a browser driver and its lockfile entries in every
// install of the console for a script run a few times a year. The browser is
// the headless shell Playwright installs (`npx playwright-core install
// chromium-headless-shell`), or the one BROWSER_PATH names; never a browser
// someone uses. The WebP files are written by sharp, which the hub already
// installs with Next.
import { spawn } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { createRequire } from "node:module";
import { homedir, tmpdir } from "node:os";
import { delimiter, dirname, join, relative, sep } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { FIXTURE_NOW, pinFixture } from "../mock/pin.mjs";
import { SCREENS, SHOTS } from "./console-shots.mjs";

const PLAYWRIGHT_VERSION = "1.66.0-alpha-2026-11-18";
const here = dirname(fileURLToPath(import.meta.url));
const hub = join(here, "..");
const docsImages = join(hub, "..", "..", "docs", "how-to", "images");
const siteConsole = join(hub, "..", "site", "public", "console");

function args(argv) {
  const o = { only: null, out: null, screens: false };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "--only") o.only = new Set(argv[++i].split(",").map((s) => s.replace(/^console-|\.webp$/g, "")));
    else if (a === "--out") o.out = argv[++i];
    else if (a === "--screens") o.screens = true;
    else throw new Error(`unknown argument ${a}`);
  }
  o.out ??= o.screens ? siteConsole : docsImages;
  return o;
}

/** playwright-core from PLAYWRIGHT_CORE, a local install, or the npx run this script started itself under. */
async function playwright() {
  const require = createRequire(import.meta.url);
  const candidates = [process.env.PLAYWRIGHT_CORE];
  // `npx -p playwright-core` puts <its node_modules>/.bin on PATH.
  for (const p of (process.env.PATH ?? "").split(delimiter)) if (p.endsWith(join("node_modules", ".bin"))) candidates.push(join(p, "..", "playwright-core"));
  for (const c of candidates) if (c && existsSync(join(c, "package.json"))) return require(c);
  try {
    return require("playwright-core");
  } catch {
    if (process.env.CONSOLE_PICTURES_NPX) throw new Error("playwright-core not found after npx; set PLAYWRIGHT_CORE to its folder");
    const child = spawn("npx", ["--yes", "-p", `playwright-core@${PLAYWRIGHT_VERSION}`, "node", fileURLToPath(import.meta.url), ...process.argv.slice(2)], {
      stdio: "inherit",
      env: { ...process.env, CONSOLE_PICTURES_NPX: "1" },
    });
    const code = await new Promise((r) => child.on("exit", r));
    process.exit(code ?? 1);
  }
}

/** The headless shell: BROWSER_PATH, else the newest one Playwright has installed. */
function browserPath() {
  if (process.env.BROWSER_PATH) return process.env.BROWSER_PATH;
  const roots = [process.env.PLAYWRIGHT_BROWSERS_PATH, join(homedir(), "Library", "Caches", "ms-playwright"), join(homedir(), ".cache", "ms-playwright")];
  for (const root of roots) {
    if (!root || !existsSync(root)) continue;
    const shells = readdirSync(root).filter((d) => d.startsWith("chromium_headless_shell-")).sort((a, b) => Number(b.split("-")[1]) - Number(a.split("-")[1]));
    for (const d of shells) {
      for (const sub of ["chrome-headless-shell-mac-arm64", "chrome-headless-shell-mac-x64", "chrome-headless-shell-linux64", "chrome-linux"]) {
        for (const bin of ["chrome-headless-shell", "headless_shell"]) {
          const p = join(root, d, sub, bin);
          if (existsSync(p)) return p;
        }
      }
    }
  }
  return undefined; // Playwright's own choice
}

/** A copy of mock/api with every JSON file pinned (mock/pin.mjs); `fresh` for a machine Hive was just installed on. */
function pinnedFixtures(fresh = false) {
  const src = join(hub, "mock", "api");
  const dir = mkdtempSync(join(tmpdir(), "hive-console-pictures-"));
  const api = join(dir, "api");
  cpSync(src, api, { recursive: true });
  const walk = (d) => {
    for (const e of readdirSync(d, { withFileTypes: true })) {
      const p = join(d, e.name);
      if (e.isDirectory()) walk(p);
      else if (e.name.endsWith(".json")) {
        const rel = relative(api, p).split(sep).join("/");
        writeFileSync(p, JSON.stringify(pinFixture(rel, JSON.parse(readFileSync(p, "utf8")), { fresh }), null, 2) + "\n");
      }
    }
  };
  walk(api);
  return { dir, api };
}

function freePort() {
  return new Promise((resolve, reject) => {
    const s = createServer();
    s.unref();
    s.on("error", reject);
    s.listen(0, "127.0.0.1", () => {
      const { port } = s.address();
      s.close(() => resolve(port));
    });
  });
}

/** The mock serving out/ and the pinned fixtures, with its clock at FIXTURE_NOW; `more` adds to its environment. */
async function serve(api, more = {}) {
  if (!existsSync(join(hub, "out", "index.html"))) throw new Error("no console export: run `npm run build` in web/hub first");
  const port = await freePort();
  const child = spawn(process.execPath, ["--import", pathToFileURL(join(here, "fixed-clock.mjs")).href, join(hub, "mock", "server.mjs")], {
    cwd: hub,
    env: { ...process.env, MOCK_STATIC: "out", MOCK_API: api, MOCK_NOW: FIXTURE_NOW, MOCK_DELAY_MS: "0", HIVE_HUB_PORT: String(port), ...more },
    stdio: ["ignore", "pipe", "inherit"],
  });
  await new Promise((resolve, reject) => {
    child.on("exit", (c) => reject(new Error(`the mock exited (${c})`)));
    child.stdout.on("data", (b) => {
      if (String(b).includes("hive mock hub on")) resolve();
    });
  });
  return { child, base: `http://127.0.0.1:${port}` };
}

// Chromium paints in tiles on several raster threads, and under load a tile can be
// painted from an earlier partial raster or with other antialiasing: two runs then
// differ by a few levels around the letters, and the WebP encoder carries that
// into different bytes. These switches give one raster path on the CPU, in sRGB,
// with unhinted glyphs, so the same page gives the same pixels.
const LAUNCH_ARGS = [
  "--disable-partial-raster",
  "--disable-gpu",
  "--disable-gpu-rasterization",
  "--disable-skia-runtime-opts",
  "--force-color-profile=srgb",
  "--font-render-hinting=none",
  "--disable-lcd-text",
  "--disable-font-subpixel-positioning",
  "--num-raster-threads=1",
  "--hide-scrollbars",
];

// A picture is kept only when two screenshots in a row agree to the byte (the
// PNG of the same pixels is the same bytes); after this many it fails, rather
// than write a picture that differs from the last run's.
const MAX_SHOTS = 12;

/** Forces a full repaint, then screenshots until two consecutive PNGs agree. */
async function stableScreenshot(page, clip, name) {
  let last = null;
  for (let i = 0; i < MAX_SHOTS; i++) {
    // Every tile painted again: a style change that invalidates the whole page, then two frames.
    await page.evaluate(
      () =>
        new Promise((resolve) => {
          const root = document.documentElement;
          root.style.setProperty("outline", "0 solid transparent");
          requestAnimationFrame(() => {
            root.style.removeProperty("outline");
            requestAnimationFrame(() => requestAnimationFrame(resolve));
          });
        }),
    );
    const png = await page.screenshot({ clip, scale: "device", animations: "disabled", caret: "hide" });
    if (last && png.equals(last)) return png;
    last = png;
  }
  throw new Error(`console-${name}: no two screenshots in a row agreed after ${MAX_SHOTS} tries`);
}

async function main() {
  const o = args(process.argv.slice(2));
  const { chromium } = await playwright();
  const sharp = createRequire(join(hub, "package.json"))("sharp");
  const list = o.screens ? SCREENS : SHOTS;
  const shots = list.filter((s) => !o.only || o.only.has(s.name));
  if (o.only && shots.length !== o.only.size) throw new Error(`no such picture: ${[...o.only].filter((n) => !list.some((s) => s.name === n)).join(", ")}`);
  // One mock for the made-up projects, and a second, started when a picture asks for it, that answers
  // as a machine Hive was just installed on (MOCK_FRESH: no projects, no sessions, no provider, no runner).
  const servers = new Map();
  const serverFor = async (shot) => {
    const fresh = !!shot.fresh;
    if (!servers.has(fresh)) {
      const fixtures = pinnedFixtures(fresh);
      servers.set(fresh, { ...(await serve(fixtures.api, fresh ? { MOCK_FRESH: "1" } : {})), dir: fixtures.dir });
    }
    return servers.get(fresh);
  };
  const browser = await chromium.launch({ executablePath: browserPath(), args: LAUNCH_ARGS });
  mkdirSync(o.out, { recursive: true });
  try {
    for (const shot of shots) {
      // A fresh mock state for each picture: what one picture's clicks wrote never shows in the next.
      const context = await browser.newContext({
        viewport: shot.viewport ?? { width: 1024, height: 900 },
        deviceScaleFactor: shot.scale ?? 2,
        colorScheme: "dark",
        reducedMotion: "reduce",
        locale: "en-US",
        timezoneId: "UTC",
      });
      await context.addInitScript(([folded, mode]) => {
        localStorage.setItem("theme", "dark");
        // The release notice is not what any picture is about.
        localStorage.setItem("hive.update.dismissed", "v0.2.0");
        // The sidebar as a rail leaves the width to the page.
        if (folded) localStorage.setItem("hive.sidebar", "collapsed");
        // The console opens in the mode this browser last chose: Code unless a picture is of Work.
        if (mode === "work") localStorage.setItem("hive.mode", "work");
      }, [shot.sidebar !== "open", shot.mode ?? "code"]);
      await context.clock.setFixedTime(new Date(FIXTURE_NOW));
      const page = await context.newPage();
      // "load", never "networkidle": the console keeps an event stream open.
      await page.goto((await serverFor(shot)).base + shot.path, { waitUntil: "load" });
      await page.evaluate(() => document.fonts.ready);
      if (shot.ready) await page.locator(shot.ready).first().waitFor({ state: "visible" });
      if (shot.act) await shot.act(page);
      // Let the last fetches land and nothing blink: no caret, no hover, no focus ring.
      await page.waitForTimeout(shot.settle ?? 600);
      await page.mouse.move(0, 0);
      await page.evaluate(() => {
        if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
        const s = document.createElement("style");
        s.textContent = "*,*::before,*::after{caret-color:transparent!important;animation:none!important;transition:none!important}";
        document.head.append(s);
      });
      await page.waitForTimeout(200);
      const clip = shot.clip ? await shot.clip(page) : undefined;
      const png = await stableScreenshot(page, clip, shot.name);
      const file = join(o.out, `console-${shot.name}.webp`);
      await sharp(png).webp({ quality: 82, effort: 6, smartSubsample: true }).toFile(file);
      const meta = await sharp(file).metadata();
      console.log(`${relative(process.cwd(), file)}  ${meta.width}x${meta.height}`);
      await context.close();
    }
  } finally {
    await browser.close();
    for (const server of servers.values()) {
      server.child.kill();
      rmSync(server.dir, { recursive: true, force: true });
    }
  }
}

main().catch((e) => {
  console.error(`console-pictures: ${e.message}`);
  process.exit(1);
});

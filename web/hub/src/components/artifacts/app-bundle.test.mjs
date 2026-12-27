import assert from "node:assert/strict";
import { test } from "node:test";
import { bundleApp } from "./app-bundle.ts";

const png = "data:image/png;base64,YQ==";
const files = { "assets/sky blue.png": png };

test("a single HTML file is untouched, even without a doctype", () => {
  const html = "  <p>🌲<script src='old.js'></script>";
  assert.equal(bundleApp(html), html);
  assert.equal(bundleApp(html, {}), html);
});

test("CSS resolves URLs in its own directory, including nested functions, without changing text", () => {
  const html = `<link media=screen href="css/app.css?v=1" rel="StyleSheet">
    <style>p{background:URL(/assets/sky%20blue.png);filter:url(#blur)}</style>
    <img src="./assets/sky blue.png" style="background: url('assets/sky blue.png')">
    <template><img src="assets/sky blue.png"></template>`;
  const result = bundleApp(html, { ...files, "css/app.css": `
    /* url(not-an-image) */ @media screen {
      div { background: image-set(url('../assets/sky blue.png') 1x, url(/assets/sky%20blue.png) 2x); }
      div:after { content: "url(fake)" }
    }` });
  assert.equal(result.split(png).length - 1, 6);
  assert.match(result, /<style media="screen">/);
  assert.match(result, /url\(#blur\)/);
  assert.match(result, /url\(fake\)/);
  assert.doesNotMatch(result, /<link|sky|app\.css/);
});

test("SVG text, pre-encoded icons, and existing data images work without loading the DOM", () => {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg"><text>🌲</text></svg>`;
  const data = `data:image/svg+xml;base64,${Buffer.from(svg).toString("base64")}`;
  const html = `<link rel="shortcut icon" href="/logo.svg"><img src="${png}">
    <svg><image href="copy.svg"/></svg><p style="background:url(logo.svg)">`;
  const result = bundleApp(html, { "logo.svg": svg, "copy.svg": data });
  assert.equal(result.split(data).length - 1, 3);
  assert.ok(result.includes(png));
});

test("classic deferred scripts run after the body in order; Vite modules stay modules", () => {
  const html = `<script defer src="a.js"></script><script src="b.js" defer></script>
    <script type="module" crossorigin src="/assets/main.mjs"></script>
    <script src="c.js"></script><main>Ready</main>`;
  const result = bundleApp(html, {
    "a.js": "first()", "b.js": "second()", "c.js": "now()", "assets/main.mjs": "export const x = 1;",
  });
  assert.match(result, /<script type="module" crossorigin="">export const x = 1;<\/script>/);
  assert.match(result, /now\(\).*Ready.*first\(\).*second\(\).*<\/body>/s);
  assert.doesNotMatch(result, /src=/);
});

test("embedded strings cannot terminate raw HTML elements or create new tags", () => {
  const result = bundleApp(`<link rel=stylesheet href="s.css"><script src="a.js"></script>`, {
    "a.js": `let s = '</ScRiPt ><p>literal';`, "s.css": `p:after { content: '</STYLE><p>literal' }`,
  });
  assert.ok(result.includes("<\\/ScRiPt >"));
  assert.ok(result.includes("<\\/STYLE>"));
  assert.equal(result.match(/<\/(script|style)\b/gi).length, 2);
});

test("missing and remote resources fail with context, including those in local CSS", () => {
  assert.throws(() => bundleApp("<script src=lost.js></script>", files), /Missing file.*lost.js.*index.html/);
  assert.throws(() => bundleApp("<link rel=stylesheet href=css/app.css>", {
    "css/app.css": "div { background: url(no.jpg) }",
  }), /css\/no.jpg.*css\/app.css/);
  for (const src of ["https://example.org/main.js", "//example.org/a.js", "../a.js", "%2e%2e/a.js", "a%2fb.js", "a%GG.js"]) {
    assert.throws(() => bundleApp(`<script src="${src}"></script>`, files), /relative path/);
  }
  assert.throws(() => bundleApp("<img src=constructor>", files), /Missing file/);
  assert.throws(() => bundleApp("<p style='background:url(//example.org/img.png)'>", files), /relative path/);
  assert.throws(() => bundleApp("<img src=bad.png>", { "bad.png": `${png}\"><br>` }), /image file/);
  assert.throws(() => bundleApp("<style>@import 'a.css'</style>", files), /@import/);
  assert.throws(() => bundleApp("<img srcset='img.png 2x'>", files), /srcset/);
});

test("the 150 MB expansion limit counts repeated references before serializing", () => {
  const src = "data:image/webp;base64," + "A".repeat(1_000_000);
  assert.throws(() => bundleApp("<img src=x.webp>".repeat(150), { "x.webp": src }), /150 MB/);
});

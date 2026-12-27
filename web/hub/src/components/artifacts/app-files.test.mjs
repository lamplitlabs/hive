import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";
import { appSources, imagePreview, sourceZip } from "./app-files.ts";

test("preview only accepts base64 data matching an image filename", () => {
  const png = "data:image/png;base64,AAEC/w==";
  assert.equal(imagePreview("img/art.PNG", png), png);
  assert.equal(imagePreview("index.html", png), null);
  assert.equal(imagePreview("style.css", png), null);
  assert.equal(imagePreview("img/art.svg", png), null);
  assert.equal(imagePreview("img/art.png", "data:image/png;base64,not data"), null);
  assert.equal(imagePreview("img/art.png", "data:image/png;base64,AA"), null);
  assert.equal(imagePreview("img/art.png", "images/art.png"), null);
});
import { readAppZip } from "./app-zip.ts";
import { bundleApp } from "./app-bundle.ts";

test("the downloadable animated app imports, keeps edits and reopens after ZIP export", async () => {
  const bytes = await readFile(new URL("../../../public/orbit-example.zip", import.meta.url));
  const draft = await appSources(await readAppZip(new Blob([bytes])));
  assert.deepEqual(Object.keys(draft.files).sort(), ["app.js", "styles.css"]);
  draft.files["app.js"] += "\n// Saved edit 🌙";
  const reopened = await appSources(await readAppZip(await sourceZip(draft)));
  assert.deepEqual(reopened, draft);
  const page = bundleApp(reopened.html, reopened.files);
  assert.match(page, /Saved edit 🌙/);
  assert.match(page, /<style/);
  assert.doesNotMatch(page, /src="app.js"|href="styles.css"/);
});

test("ZIP export writes image bytes, not the internal data URL", async () => {
  const zip = await sourceZip({ html: "<img src='img/test.png'>", files: { "img/test.png": "data:image/png;base64,AAEC/w==" } });
  const files = await readAppZip(zip);
  assert.deepEqual([...files.get("img/test.png")], [0, 1, 2, 255]);
});

import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";
import { appSources, sourceZip } from "./app-files.ts";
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

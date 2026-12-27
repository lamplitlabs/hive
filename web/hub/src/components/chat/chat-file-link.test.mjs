import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";
import { chatArtifactHref, chatFileHref } from "../../lib/api.ts";
import { chatFileLink } from "./chat-file-link.ts";

const id = "chat-123";
const folder = "/Users/me/Desktop/car";
const path = "Car and pipe - action plan.pdf";
const plan = `file://${folder}/Car%20and%20pipe%20-%20action%20plan.pdf`;
const base = `file:///Users/me/.hive/work/chat/${id}/artifacts/`;
const artifacts = [{ name: "Workshop.pdf" }, { name: "Plan preview.png" }];
const files = { folder, changed: [{ path, state: "added" }, { path: "old.pdf", state: "removed" }] };
const resolve = (url) => chatFileLink(url, id, artifacts, files);

test("session file links distinguish Work documents from session artifacts", () => {
  assert.deepEqual(resolve(plan), { path });
  assert.deepEqual(resolve(base + "Workshop.pdf"), { artifact: "Workshop.pdf" });
  assert.deepEqual(chatFileLink(base + "Plan%20preview.png", id, artifacts, null), { artifact: "Plan preview.png" });
  const nested = "quotes/€ + 10%20 #1.pdf";
  assert.deepEqual(chatFileLink(`file://localhost${folder}/quotes/%E2%82%AC%20%2B%2010%2520%20%231.pdf`, id, [], {
    folder: folder + "/", changed: [{ path: nested, state: "changed" }],
  }), { path: nested });
});

test("a filename alone cannot select a file outside this session or a missing file", () => {
  for (const url of [
    plan.replace("/car/", "/car-old/"), plan.replace("file://", "file://elsewhere"),
    plan.replace("/car/", "/car/%2e%2e/car/"), plan.replace("car/", "car%2f"),
    `file://${folder}/old.pdf`, `file://${folder}/Workshop.pdf`, `${base}absent.pdf`,
    `${base}sub/Workshop.pdf`, `${base}invalid%ff`, `${base.replace(id, "other")}Workshop.pdf`,
  ]) assert.equal(resolve(url), undefined, url);
  assert.equal(chatFileLink(plan, id, [], null), undefined);
  assert.equal(chatFileLink(plan, id, [], { ...files, missing: true }), undefined);
});

// The source-only coverage checkout has no React or TypeScript installed.
const React = await import("react").catch(() => null);
const ts = await import("typescript").then(() => true, () => false);
const skip = React && ts ? false : "react and typescript are not installed (npm ci)";
test("Markdown renders real PDF hrefs and a preview, never a link back to the chat", { skip }, async () => {
  register("../project/tsx-test-loader.mjs", import.meta.url);
  const { renderToStaticMarkup } = await import("react-dom/server");
  const { Markdown, MarkdownFiles } = await import("../hive/markdown.tsx");
  const source = `[**Open plan**](<${plan}>) [Workshop](${base}Workshop.pdf) ![preview](${base}Plan%20preview.png)

[unknown](file:///unlisted.pdf) [unsafe](javascript:alert) [normal](https://example.org)`;
  const body = React.createElement(Markdown, { source });
  const value = (url) => {
    const file = resolve(url);
    if (file) return { href: file.path ? chatFileHref(id, file.path) : chatArtifactHref(id, file.artifact) };
  };
  const html = renderToStaticMarkup(React.createElement(MarkdownFiles.Provider, { value }, body));
  assert.ok(html.includes(`href="/api/v1/chat/${id}/file?path=Car+and+pipe+-+action+plan.pdf"`));
  assert.ok(html.includes(`href="/api/v1/chat/${id}/artifacts/Workshop.pdf"`));
  assert.ok(html.includes(`src="/api/v1/chat/${id}/artifacts/Plan%20preview.png"`));
  assert.match(html, /href="https:\/\/example.org"/);
  assert.doesNotMatch(html, /file:|javascript:|href=""/);
  assert.doesNotMatch(renderToStaticMarkup(body), /file:|javascript:|href=""|\/api\//);
});

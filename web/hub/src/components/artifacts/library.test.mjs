import assert from "node:assert/strict";
import { test } from "node:test";
import { automationRequest, caption, draftOf, entryKey, preview, seriesPath, standalone } from "./library.ts";

test("the same scheduled artifact follows later runs, not other projects or individual sessions", () => {
  const run = { kind: "report", id: "a", source: "jobs", schedule: "schedule:SCHED-1", project: "test" };
  assert.equal(entryKey(run), entryKey({ ...run, id: "b" }));
  assert.notEqual(entryKey(run), entryKey({ ...run, project: "other" }));
  assert.equal(seriesPath(entryKey(run), 40), "artifact-reports?schedule=schedule%3ASCHED-1&project=test&limit=40&offset=40");
  assert.equal(entryKey({ ...run, schedule: undefined }), "jobs:a");
  assert.equal(seriesPath("chat:a"), null);
});

test("handoff keeps tracker identity without copying the job list into a prompt", () => {
  const tracker = { kind: "tracker", title: "My jobs", id: "5678", revision: 2, items: [{ title: "Private job", status: "new" }], html: "" };
  assert.equal(caption(tracker), "1 new · 1 job");
  assert.match(automationRequest(tracker), /5678.*Every day/);
  assert.ok(!automationRequest(tracker).includes("Private job"));
  assert.deepEqual(Object.keys(draftOf(tracker)).sort(), ["html", "items", "kind", "title"]);
});

test("export keeps the HTML app inside the same sandbox as the preview", () => {
  const html = '<h1>"Test" &amp; example</h1><script>console.log("test")</script>';
  const doc = standalone(html);
  assert.ok(!doc.includes("<script>"));
  assert.match(doc, /sandbox="allow-scripts"/);
  const src = /srcdoc="([^"]+)"/.exec(doc)[1];
  assert.equal(src.replaceAll("&lt;", "<").replaceAll("&quot;", '"').replaceAll("&amp;", "&"), preview(html));
});

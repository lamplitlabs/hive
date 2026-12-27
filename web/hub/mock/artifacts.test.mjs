import assert from "node:assert/strict";
import test from "node:test";
import { createArtifactsMock, exampleJobReport } from "./artifacts.mjs";

test("artifact summaries and revision-checked edits", () => {
  const route = createArtifactsMock(false);
  const list = () => route("GET", ["artifact-library"]).body.artifacts;
  assert.deepEqual(list().map(a => [a.kind, a.count, a.total]), [["tracker", 2, 5], ["checklist", 2, 3], ["app", 0, 0]]);
  assert.ok(list().every(a => !("items" in a) && !("html" in a)));
  const draft = { kind: "checklist", title: "New list", items: [{ title: "Book tickets", done: true }] };
  const { id, revision } = route("POST", ["artifact-library"], null, draft).body;
  const path = ["artifact-library", id];
  assert.equal(list()[0].count, 1);
  const update = { revision, draft: { ...draft, items: [] } };
  const saved = route("PATCH", path, null, update).body;
  assert.equal(saved.revision, revision + 1);
  assert.equal(list()[0].count, 0);
  assert.equal(route("PATCH", path, null, update).status, 409);
  assert.equal(route("DELETE", path, null, { revision }).status, 409);
  assert.deepEqual(route("GET", path).body, saved);
  assert.deepEqual(route("DELETE", path, null, { revision: saved.revision }).body, { deleted: true });
  assert.equal(route("GET", path).status, 404);
});

test("app updates keep omitted files, explicit replacements and stale revisions are distinct", () => {
  const route = createArtifactsMock(true);
  const root = ["artifact-library"];
  const draft = { kind: "app", title: "App", html: "<p>Hi" };
  const files = { "src/app.js": "Hello", "img/a.png": "data:image/png;base64,YQ==" };
  const { id, revision } = route("POST", root, null, { ...draft, files }).body;
  const path = [...root, id];
  assert.deepEqual(route("GET", path).body.files, files);
  assert.equal(route("GET", root).body.artifacts[0].files, undefined);
  assert.deepEqual(route("PATCH", path, null, { revision, draft }).body.files, files);
  const clear = { revision, draft: { ...draft, files: {} } };
  assert.equal(route("PATCH", path, null, clear).status, 409);
  clear.revision++;
  assert.deepEqual(route("PATCH", path, null, clear).body.files, {});
  for (const invalid of [{ "index.html": "x" }, { "a//b": "x" }, { "x/..": "x" }, { "x\\y": "x" },
    { "x.js": 5 }, { "x.png": "data:image/png;base64,Y" }, Object.fromEntries(Array.from({ length: 500 }, (_, n) => [n, ""]))]) {
    assert.equal(route("POST", root, null, { ...draft, files: invalid }).status, 400);
  }
});

test("report search and pagination show the latest scheduled run; history returns both", () => {
  const route = createArtifactsMock(false);
  const page = params => route("GET", ["artifact-reports"], new URLSearchParams(params)).body;
  const first = page({ limit: 1 });
  assert.equal(first.more, true);
  const latest = first.reports[0];
  assert.deepEqual(page({ q: "azure" }), { reports: [latest], more: false });
  const { reports } = page({ offset: 1 });
  assert.deepEqual(reports.map(r => r.source), ["chat", "jobs"]);
  assert.deepEqual(page({ q: reports[1].id }).reports, [reports[1]]);
  const { schedule, project } = latest;
  const [a, b] = page({ schedule, project }).reports;
  assert.deepEqual(a, latest);
  assert.notEqual(a.id, b.id);
  assert.equal(Date.parse(a.updated_at) - Date.parse(b.updated_at), 6 * 3600000);
  assert.match(exampleJobReport(a.id).bytes, /Example data/);
  assert.notEqual(exampleJobReport(a.id).bytes, exampleJobReport(b.id).bytes);
  assert.deepEqual(page({ schedule, project: "other" }).reports, []);
});

test("fresh install has no example artifacts or reports but supports new work", () => {
  const route = createArtifactsMock(true);
  assert.deepEqual(route("GET", ["artifact-library"]).body.artifacts, []);
  assert.deepEqual(route("GET", ["artifact-reports"], new URLSearchParams()).body, { reports: [], more: false });
  route("POST", ["artifact-library"], null, { kind: "tracker", title: "My search" });
  assert.equal(route("GET", ["artifact-library"]).body.artifacts[0].title, "My search");
});

import assert from "node:assert/strict";
import { test } from "node:test";
import { isReportKey, reportCaption, reportKey, reportLink, reportPagesPath, seriesPath } from "./report-pages-state.ts";

const run = { kind: "report", id: "a", title: "Costs", updated_at: "", source: "jobs", schedule: "schedule:SCHED-1", project: "test" };

test("a scheduled report follows later runs, not other projects or individual sessions", () => {
  assert.equal(reportKey(run), reportKey({ ...run, id: "b" }));
  assert.notEqual(reportKey(run), reportKey({ ...run, project: "other" }));
  assert.equal(seriesPath(reportKey(run), 40), "artifact-reports?schedule=schedule%3ASCHED-1&project=test&limit=40&offset=40");
  assert.equal(reportKey({ ...run, schedule: undefined }), "jobs:a");
  assert.equal(seriesPath("chat:a"), null);
});

test("report links copied from Artifacts are told from artifacts", () => {
  for (const key of ["jobs:a", "chat:chat-1", reportKey(run)]) assert.ok(isReportKey(key), key);
  for (const id of ["", "0a1b2c", "jobs:", "savings"]) assert.ok(!isReportKey(id), id);
});

test("report pages keep the project in their address and their request", () => {
  assert.equal(reportLink(""), "/reports/?view=pages");
  assert.equal(reportLink("chat:a", "demo-app"), "/reports/?view=pages&project=demo-app&id=chat%3Aa");
  assert.equal(reportPagesPath({}), "artifact-reports?offset=0&limit=40&q=");
  assert.equal(reportPagesPath({ project: "demo-app", q: "a b", offset: 40 }), "artifact-reports?offset=40&limit=40&q=a%20b&project=demo-app");
});

test("a report says whose it is", () => {
  assert.equal(reportCaption(run), "test · Scheduled report");
  assert.equal(reportCaption({ ...run, schedule: undefined }), "test · Job report");
  assert.equal(reportCaption({ ...run, schedule: undefined, source: "chat", project: "" }), "Session report");
});

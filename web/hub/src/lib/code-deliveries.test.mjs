import assert from "node:assert/strict";
import { test } from "node:test";
import { codeDeliveriesPath } from "./api.ts";
import { CODE_DELIVERY_PENDING_REASON, codeDeliveryCommitURL, codeDeliveryCoverageText, codeDeliveryEmptyState, codeDeliveryIncompleteWindow, codeDeliveryKpiState, codeDeliveryKpiSub, codeDeliveryWindowLabel, shortCommit } from "./code-deliveries.ts";
import { readFileSync } from "node:fs";
import { createCodeDeliveryMock } from "../../mock/code-deliveries.mjs";

const payload = (overrides = {}) => ({
  scope: { project: null, limit: 100, scanned: 4, has_more: false, next_before: null, ...(overrides.scope || {}) },
  summary: { code_deliveries: 0, code_files: 0, docs_only: 0, non_code: 0, unknown: 0, duplicates: 0, ...(overrides.summary || {}) },
  deliveries: overrides.deliveries || [],
  unavailable: overrides.unavailable || [],
});

test("code delivery path uses the frozen query contract", () => {
  assert.equal(codeDeliveriesPath(), "code-deliveries");
  assert.equal(codeDeliveriesPath({ project: "demo app", limit: 50, before: 123 }), "code-deliveries?project=demo+app&limit=50&before=123");
  assert.equal(codeDeliveriesPath({ project: "", limit: undefined, before: null }), "code-deliveries");
});

test("coverage text does not collapse unknown evidence to zero", () => {
  const text = codeDeliveryCoverageText(payload({ summary: { unknown: 2, docs_only: 1, non_code: 1, duplicates: 1 } }));
  assert.match(text, /2 merges couldn't be checked, so they aren't counted, not even as zero/);
  assert.match(text, /Left out 1 merge that only changed docs and 1 merge with no code in it/);
  assert.match(text, /Counted 1 repeated merge once/);
  assert.doesNotMatch(text, /zero really means none/);
});

test("zero state is explicit only when the window evidence is complete", () => {
  assert.match(codeDeliveryCoverageText(payload()), /Every merge here was checked, so zero really means none/);
  assert.doesNotMatch(codeDeliveryCoverageText(payload({ unavailable: [{ event_seq: 3, project: "demo", at: "2026-09-01T00:00:00Z", reason: "legacy" }] })), /zero really means none/);
});

test("sparse bounded scan is an incomplete search window, not zero", () => {
  const d = payload({ scope: { scanned: 0, has_more: true, next_before: 42 } });
  assert.equal(codeDeliveryIncompleteWindow(d), true);
  assert.match(codeDeliveryCoverageText(d), /The search stopped before it reached any merges/);
  assert.match(codeDeliveryCoverageText(d), /This is not a real zero/);
  assert.doesNotMatch(codeDeliveryCoverageText(d), /zero really means none/);
  assert.deepEqual(codeDeliveryKpiState(d, false, ""), { n: "—", sub: "The search stopped early; older merges are left to check", tone: "warn" });
});

test("KPI and window labels name the bounded window of merges", () => {
  const d = payload({ scope: { project: "demo-lib", scanned: 8 }, summary: { code_deliveries: 2, code_files: 3 } });
  assert.equal(codeDeliveryWindowLabel(d, 2), "Older merges, page 2 in demo-lib: 8 merges checked, up to 100 at a time");
  assert.equal(codeDeliveryWindowLabel(d, 1), "Latest merges in demo-lib: 8 merges checked, up to 100 at a time");
  assert.equal(codeDeliveryKpiSub(d, false, ""), "3 source files changed in 8 merges checked");
  assert.equal(codeDeliveryKpiSub(payload({ summary: { unknown: 1 } }), false, ""), "0 source files changed in 4 merges checked; 1 couldn't be checked");
  assert.equal(codeDeliveryKpiSub(undefined, true, ""), "Loading the latest merges");
  assert.equal(codeDeliveryKpiSub(undefined, false, "offline"), "Couldn't load");
});

test("KPI state marks cached refresh failures stale and warning", () => {
  const d = payload({ summary: { code_deliveries: 1, code_files: 2 } });
  assert.deepEqual(codeDeliveryKpiState(undefined, false, "offline"), { n: "—", sub: "Couldn't load", tone: "warn" });
  assert.deepEqual(codeDeliveryKpiState(d, false, ""), { n: 1, sub: "2 source files changed in 4 merges checked", tone: "ok" });
  assert.deepEqual(codeDeliveryKpiState(d, false, "offline"), { n: 1, sub: "Not refreshed, showing earlier numbers. 2 source files changed in 4 merges checked", tone: "warn" });
});

test("commit display is bounded", () => {
  assert.equal(shortCommit("0123456789abcdef"), "0123456789ab");
  assert.equal(shortCommit(""), "unknown commit");
});

test("commit links use the configured repository and full object ID", () => {
  const sha = "abcdef0123".repeat(4);
  for (const remote of [
    "https://github.com/team/project.git",
    "git@github.com:team/project.git",
    "ssh://git@github.com/team/project.git",
    "git://github.com/team/project.git",
    "http://GitHub.com/team/project/",
  ]) {
    assert.equal(codeDeliveryCommitURL(remote, sha), `https://github.com/team/project/commit/${sha}`, remote);
  }
  assert.equal(codeDeliveryCommitURL("git@gitlab.com:group/subgroup/project.git", sha), `https://gitlab.com/group/subgroup/project/-/commit/${sha}`);
  assert.equal(codeDeliveryCommitURL("https://bitbucket.org/team/project.git", sha), `https://bitbucket.org/team/project/commits/${sha}`);
  assert.equal(codeDeliveryCommitURL("https://github.com/team/other.git", "A".repeat(64)), `https://github.com/team/other/commit/${"a".repeat(64)}`);
});

test("commit links never copy credentials, query tokens or fragments", () => {
  const sha = "a".repeat(40);
  assert.equal(
    codeDeliveryCommitURL("https://user:private-token@github.com/team/project.git?token=private-token#private-token", sha),
    `https://github.com/team/project/commit/${sha}`,
  );
});

test("local-only, unsupported and invalid targets keep an unlinked commit", () => {
  const sha = "a".repeat(40);
  for (const remote of [
    null, undefined, "", "/tmp/project", "file:///tmp/project",
    "javascript:alert(1)", "https://github.com.evil.test/team/project",
    "https://example.test/team/project", "https://github.com/team",
    "https://github.com/team/project/tree/main", "https://github.com/team//project",
    "https://github.com/team/project%2Fother", "https://github.com/team/pro\nject",
    "https://github.com:8443/team/project",
  ]) {
    assert.equal(codeDeliveryCommitURL(remote, sha), null, String(remote));
  }
  for (const commit of ["", "main", "abc123", "g".repeat(40), "a".repeat(41), "a".repeat(63), "a".repeat(65), "../main"]) {
    assert.equal(codeDeliveryCommitURL("https://github.com/team/project", commit), null, commit);
  }
});

// TASK-085: the page showed an empty "Code delivered" though 150 pull
// requests had merged. From the payload the hub serves to what the tile and
// the page say: a merge whose files are still being read, no merges at all,
// and a checked zero each read differently, and only the last is a real zero.
const mockFixture = JSON.parse(readFileSync(new URL("../../mock/api/code-deliveries.json", import.meta.url), "utf8"));
const mock = createCodeDeliveryMock(mockFixture, ["demo-app", "demo-lib", "hive", "old-site", "fresh"]);

test("payload to displayed state: merged pull requests are counted on the tile and the page", () => {
  const { body } = mock.read(new URLSearchParams("limit=100"));
  const kpi = codeDeliveryKpiState(body, false, "");
  assert.equal(kpi.n, 3);
  assert.equal(kpi.sub, "5 source files changed in 8 merges checked; 1 still being read; 1 couldn't be checked");
  assert.equal(codeDeliveryEmptyState(body), null, "deliveries show as cards, not an empty state");
});

test("payload to displayed state: a merge still being read is not a zero", () => {
  const { body } = mock.read(new URLSearchParams("project=hive"));
  assert.equal(body.summary.code_deliveries, 0);
  assert.equal(body.unavailable[0].reason, CODE_DELIVERY_PENDING_REASON);
  const empty = codeDeliveryEmptyState(body);
  assert.equal(empty.kind, "pending");
  assert.equal(empty.title, "Still reading the latest merges");
  assert.match(empty.body, /1 merged pull request in hive is waiting/);
  assert.match(empty.body, /not a real zero/);
  assert.equal(codeDeliveryKpiState(body, false, "").sub, "0 source files changed in 1 merge checked; 1 still being read");
  assert.match(codeDeliveryCoverageText(body), /1 merge is still being read, so it isn't counted yet\./);
  assert.doesNotMatch(codeDeliveryCoverageText(body), /zero really means none|couldn't be checked/);
});

test("payload to displayed state: no merges at all says so instead of 'every merge was checked'", () => {
  const { body } = mock.read(new URLSearchParams("project=fresh"));
  assert.equal(body.scope.scanned, 0);
  const empty = codeDeliveryEmptyState(body);
  assert.equal(empty.kind, "no-merges");
  assert.equal(empty.title, "No merges yet");
  assert.match(empty.body, /No finished work has merged in fresh yet/);
  assert.deepEqual(codeDeliveryKpiState(body, false, ""), { n: 0, sub: "No merges yet", tone: "neutral" });
  assert.match(codeDeliveryCoverageText(body), /No merges were found/);
  assert.doesNotMatch(codeDeliveryCoverageText(body), /zero really means none/);
});

test("payload to displayed state: a checked zero names what was left out", () => {
  const d = payload({ scope: { scanned: 3 }, summary: { docs_only: 2, non_code: 1 } });
  const empty = codeDeliveryEmptyState(d);
  assert.equal(empty.kind, "no-code");
  assert.match(empty.body, /2 merges only changed docs, 1 merge changed no code/);
  assert.match(codeDeliveryCoverageText(d), /zero really means none/);
  assert.equal(codeDeliveryEmptyState(payload({ scope: { scanned: 0, has_more: true, next_before: 9 } })).kind, "incomplete");
  assert.equal(codeDeliveryEmptyState(payload({ summary: { unknown: 1 }, unavailable: [{ event_seq: 1, project: "p", at: "", reason: "legacy" }] })).kind, "unknown");
});

test("the note under the tiles says only what the tiles don't (TASK-176)", async () => {
  const { codeDeliveryNote, codeDeliveryNotCountedSub } = await import("./code-deliveries.ts");
  const d = payload({ summary: { unknown: 2, docs_only: 1, non_code: 1, duplicates: 1 } });
  const note = codeDeliveryNote(d);
  assert.doesNotMatch(note, /Left out|couldn't be checked|still being read|Checked \d/);
  assert.match(note, /Counted 1 repeated merge once\./);
  assert.match(codeDeliveryNote(payload()), /zero really means none/);
  const pending = payload({ summary: { unknown: 2 }, unavailable: [{ event_seq: 3, project: "demo", at: "2026-09-01T00:00:00Z", reason: CODE_DELIVERY_PENDING_REASON }] });
  assert.equal(codeDeliveryNotCountedSub(pending), "1 still being read, 1 couldn't be checked");
  assert.equal(codeDeliveryNotCountedSub(payload()), "Every merge was checked");
});

import assert from "node:assert/strict";
import { test } from "node:test";
import { PAST_LIMIT, computeList, isCurrent, pastQuery } from "./compute.mjs";

// The same cases crates/hive-hub/src/compute_list.rs proves on the hub (TASK-204).
const params = (q = "") => new URLSearchParams(q);

function store() {
  const rows = [];
  for (let i = 0; i < 23; i++) {
    // Three requests share each minute, so ties on `at` fall across page edges.
    const at = "2026-11-01T10:" + String(Math.floor(i / 3)).padStart(2, "0") + ":00Z";
    rows.push({ id: "CR-" + String(i).padStart(3, "0"), project: i % 2 === 0 ? "one" : "two", status: ["failed", "released", "denied"][i % 3], note: "", at, updated_at: at });
  }
  rows.push({ id: "CR-100", project: "one", status: "pending", note: "", at: "2026-11-02T10:00:00Z" });
  rows.push({ id: "CR-101", project: "two", status: "ready", note: "", at: "2026-11-02T11:00:00Z" });
  rows.push({ id: "CR-102", project: "one", status: "provisioning", note: "", at: "2026-11-02T12:00:00Z" });
  // A limit refused it and nobody answered: it waits for the owner, not in the past.
  const hit = { setting: "compute.max_vms", limit: 1, used: 1, asks: 1, raise_to: 2 };
  rows.push({ id: "CR-103", project: "one", status: "failed", note: "Not rented: the limit of 1 machine at once is reached", at: "2026-11-02T13:00:00Z", limit_hit: hit });
  // One the owner answered (Do not rent): past again, and it reads "Not rented", not failed.
  rows.push({ id: "CR-104", project: "two", status: "failed", note: "Not rented: the limit of 1 machine at once is reached", at: "2026-11-02T14:00:00Z" });
  return rows;
}

const ids = (body) => body.requests.map((r) => r.id);
const pastOrder = (rows) => rows.filter((r) => !isCurrent(r)).sort((a, b) => (a.at === b.at ? (a.id < b.id ? 1 : -1) : a.at < b.at ? 1 : -1)).map((r) => r.id);

test("compute lists what still matters and counts the past", () => {
  const rows = store();
  const { status, body } = computeList(rows, params());
  assert.equal(status, 200);
  assert.deepEqual(ids(body), ["CR-100", "CR-101", "CR-102", "CR-103"]);
  assert.equal(body.past_total, 24);
  assert.equal(body.past_failed, 8);
  assert.equal("has_more" in body, false);
  const mine = computeList(rows, params(), "two").body;
  assert.deepEqual(ids(mine), ["CR-101"]);
  assert.equal(mine.past_total, 12);
});

test("past=1 pages newest first through every row once, ties on `at` across page edges included", () => {
  const rows = store();
  const want = pastOrder(rows);
  assert.equal(want[0], "CR-104");
  assert.deepEqual(want.slice(1, 4), ["CR-022", "CR-021", "CR-020"]);
  for (const limit of [1, 2, 3, 4, 5, 7, 24, 50]) {
    const seen = [];
    let before = "";
    let pages = 0;
    for (;;) {
      const { status, body } = computeList(rows, params("past=1&limit=" + limit + (before ? "&before=" + encodeURIComponent(before) : "")));
      assert.equal(status, 200);
      assert.ok(body.requests.length <= limit);
      assert.equal(body.past_total, 24);
      seen.push(...ids(body));
      pages++;
      if (!body.has_more) {
        assert.equal(body.next_before, null);
        break;
      }
      before = body.next_before;
      assert.match(before, /^2026-11-0\dT\d\d:\d\d:00Z~CR-\d{3}$/);
    }
    assert.deepEqual(seen, want, "limit " + limit);
    assert.equal(pages, Math.max(1, Math.ceil(want.length / limit)), "limit " + limit);
  }
  const all = computeList(rows, params("past=1")).body;
  assert.equal(all.limit, PAST_LIMIT);
  assert.deepEqual(ids(all), want);
  assert.equal(all.has_more, false);
});

test("a bad page is a 400", () => {
  for (const q of ["past=1&limit=0", "past=1&limit=-1", "past=1&limit=501", "past=1&limit=2.5", "past=1&limit=many", "past=1&before=2026-11-01T10:00:00Z", "past=1&before=~CR-001", "past=1&before=2026-11-01T10:00:00Z~", "past=yes", "limit=5", "before=2026-11-01T10:00:00Z~CR-001"]) {
    const { status, body } = computeList(store(), params(q));
    assert.equal(status, 400, q);
    assert.ok(body.error, q);
  }
  assert.deepEqual(pastQuery(params("past=1&limit=10&before=2026-11-01T10:00:00Z~CR-001")), { page: { limit: 10, before: { at: "2026-11-01T10:00:00Z", id: "CR-001" } } });
  assert.deepEqual(pastQuery(params()), { page: null });
});

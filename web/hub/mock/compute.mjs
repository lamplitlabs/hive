// GET compute as crates/hive-hub/src/compute_list.rs answers it (TASK-204): the requests
// that still matter plus `past_total` / `past_failed`, or with past=1 a page of the settled
// ones, newest first (`at` then id), with `has_more` and `next_before` (`<at>~<id>`).
// Pure (no server state) so mock/compute.test.mjs can drive it.

export const PAST_LIMIT = 50;
export const PAST_LIMIT_MAX = 500;

const OPEN = new Set(["pending", "approved", "provisioning", "ready"]);

// A request that is not over, or one a limit refused that waits for the owner's answer
// (the mock deletes `limit_hit` once the owner answers, as the hub's refiled/kept-off events do).
export const isCurrent = (r) => OPEN.has(r.status) || (r.status === "failed" && !!r.limit_hit);

const failedPast = (r) => r.status === "failed" && !/^Not rented: /.test(r.note || "");

const newestFirst = (a, b) => (b.at < a.at ? -1 : b.at > a.at ? 1 : b.id < a.id ? -1 : b.id > a.id ? 1 : 0);

const bad = (why) => ({ status: 400, body: { error: "Invalid page of past requests", why, fix: "Send past=1 with limit (1 to 500) and before as the last answer's next_before." } });

// What `past`, `limit` and `before` ask for: { page: null } for the default answer,
// { page: { limit, before } } for past=1, { error } for a 400.
export function pastQuery(q) {
  const past = (q.get("past") ?? "").trim();
  const limit = q.get("limit") ?? "";
  const before = q.get("before") ?? "";
  if (past === "" || past === "0" || past === "false") {
    if (limit !== "" || before !== "") return { error: "limit and before page the past requests: send them with past=1" };
    return { page: null };
  }
  if (past !== "1" && past !== "true") return { error: "past must be 1 or 0" };
  let n = PAST_LIMIT;
  if (limit !== "") {
    if (!/^\d+$/.test(limit) || Number(limit) < 1 || Number(limit) > PAST_LIMIT_MAX) return { error: "limit must be a whole number from 1 to " + PAST_LIMIT_MAX };
    n = Number(limit);
  }
  let cursor = null;
  if (before !== "") {
    const cut = before.indexOf("~");
    const at = cut < 0 ? "" : before.slice(0, cut);
    const id = cut < 0 ? "" : before.slice(cut + 1);
    if (!at.trim() || !id.trim()) return { error: "before must be the next_before of the last page: <time>~<request id>" };
    cursor = { at, id };
  }
  return { page: { limit: n, before: cursor } };
}

// requests: every request the mock holds; project: "" for all. Returns { status, body } where
// body holds the request fields only - the server adds executors, caps and the rest.
export function computeList(requests, q, project = "") {
  const asked = pastQuery(q);
  if (asked.error) return bad(asked.error);
  const mine = requests.filter((r) => !project || r.project === project);
  const past = mine.filter((r) => !isCurrent(r));
  const counts = { past_total: past.length, past_failed: past.filter(failedPast).length };
  if (!asked.page) return { status: 200, body: { requests: mine.filter(isCurrent), ...counts } };
  const { limit, before } = asked.page;
  const after = past.sort(newestFirst).filter((r) => !before || r.at < before.at || (r.at === before.at && r.id < before.id));
  const rows = after.slice(0, limit);
  const has_more = after.length > limit;
  const last = rows[rows.length - 1];
  return { status: 200, body: { requests: rows, has_more, next_before: has_more && last ? last.at + "~" + last.id : null, limit, ...counts } };
}

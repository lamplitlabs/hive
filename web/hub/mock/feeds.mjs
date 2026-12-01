// The paging of the long feeds (TASK-206), as the hub answers it, for the
// mock: the lead chat (GET /messages), a board thread (GET
// /projects/{slug}/threads/{key}), the Sessions list (GET /chat) and a
// task's activity (GET /tasks/{id}/activity). Each answers its latest part
// in reading order with `has_more` and `next_before`; `before` is the page
// before a row; `since` what came after one. Pure, so feeds.test.mjs
// drives it without the server.

export const MESSAGES_PAGE = 100;
export const THREAD_PAGE = 50;
export const ACTIVITY_PAGE = 400;
export const CHAT_PAGE = 50;
export const KEEP_CLOSED_DAYS = 7;

const bad = (what, fix) => ({ status: 400, body: { error: "Invalid " + what, why: what + " must be a whole number.", fix } });

// `limit` as the hub reads it: absent is `dflt`, 0 is everything (where
// `zero` allows it), anything else must be a whole number up to `max`.
function limitOf(q, dflt, max, zero = true) {
  const raw = q.get("limit");
  if (raw === null || raw === "") return dflt;
  if (!/^\d+$/.test(raw)) return null;
  const n = Number(raw);
  if (n > max || (!zero && n === 0)) return null;
  return n;
}

// The newest `limit` of `rows` (oldest first), with whether older are left.
function latest(rows, limit) {
  const more = limit > 0 && rows.length > limit;
  return { rows: more ? rows.slice(rows.length - limit) : rows, more };
}

// GET /messages: `rows` are the messages already filtered to the project
// and task, in the order they were written.
export function pageMessages(rows, q) {
  const limit = limitOf(q, MESSAGES_PAGE, 1000);
  if (limit === null) return bad("limit", "Use ?limit=100, or 0 for all.");
  const since = q.get("since") || "";
  const before = q.get("before") || "";
  let list = rows;
  if (since) {
    const at = list.findIndex((m) => m.id === since);
    // An unknown anchor reads as the rowid subquery does: nothing after it.
    return { status: 200, body: { messages: at < 0 ? [] : list.slice(at + 1), has_more: false, next_before: null } };
  }
  if (before) {
    const at = list.findIndex((m) => m.id === before);
    list = at < 0 ? [] : list.slice(0, at);
  }
  const page = latest(list, limit);
  return { status: 200, body: { messages: page.rows, has_more: page.more, next_before: page.more ? page.rows[0].id : null } };
}

const postKey = (p) => (p.date || "") + "~" + p.id;

// GET /projects/{slug}/threads/{key}: `detail` is the thread fixture,
// `{thread, posts}`, the posts in any order.
export function pageThread(detail, q) {
  const limit = limitOf(q, THREAD_PAGE, 100000);
  if (limit === null) return bad("limit", "Use ?limit=50, or 0 for all.");
  const before = q.get("before") || "";
  const [bDate, bId = ""] = before.split("~");
  let posts = [...(detail.posts ?? [])].sort((a, b) => postKey(a).localeCompare(postKey(b)));
  if (before) posts = posts.filter((p) => (p.date || "") < bDate || ((p.date || "") === bDate && bId !== "" && p.id < bId));
  const page = latest(posts, limit);
  return { status: 200, body: { ...detail, posts: page.rows, has_more: page.more, next_before: page.more ? postKey(page.rows[0]) : null } };
}

// GET /tasks/{id}/activity: `feed` is the whole story as the mock folds it.
// A line that can still change (an unfinished job, the quiet stretch of a
// live run) comes again with every `since` answer.
export function windowActivity(feed, q) {
  const limit = limitOf(q, ACTIVITY_PAGE, 100000);
  if (limit === null) return bad("limit", "Use ?limit=400 or leave it out.");
  const items = feed.items;
  const since = q.get("since") || "";
  const before = q.get("before") || "";
  const out = { ...feed, reset: undefined, next_before: undefined };
  if (since) {
    const at = items.findIndex((i) => i.id === since);
    if (at >= 0) {
      const live = new Set(feed.runs.filter((r) => r.status === "running").map((r) => r.id));
      const changing = (i) => (i.kind === "job" && !["done", "failed", "cancelled"].includes(i.status)) || (i.kind === "quiet" && live.has(i.run_id));
      return { status: 200, body: clean({ ...out, items: items.filter((i, n) => n > at || changing(i)), has_more: false }) };
    }
    const page = latest(items, ACTIVITY_PAGE);
    return { status: 200, body: clean({ ...out, items: page.rows, has_more: page.more, next_before: page.more ? page.rows[0].id : undefined, reset: true }) };
  }
  let list = items;
  if (before) {
    const at = items.findIndex((i) => i.id === before);
    list = at < 0 ? [] : items.slice(0, at);
  }
  const page = latest(list, limit);
  return { status: 200, body: clean({ ...out, items: page.rows, has_more: page.more, next_before: page.more ? page.rows[0].id : undefined }) };
}

function clean(o) {
  for (const k of Object.keys(o)) if (o[k] === undefined) delete o[k];
  return o;
}

const moved = (c) => c.last_at || c.updated_at || c.created_at || "";
const newestFirst = (a, b) => moved(b).localeCompare(moved(a)) || b.id.localeCompare(a.id);
const FINISHED = new Set(["done", "cancelled"]);

// The edge of the default list: a week before `now`.
export function keepSince(now) {
  return new Date(Date.parse(now) - KEEP_CLOSED_DAYS * 86400000).toISOString().replace(/\.\d{3}Z$/, "Z");
}

// GET /chat: the default list is every open session and the ones closed in
// the last week, with `done_total`; `closed=1` / `archived=1` (and `all=1`,
// the archived page as older consoles asked) one page of those, newest
// first - the closed ones from a week back - `before=<time>~<id>` the
// page after it. The closed page carries
// the finished tasks of its stretch of time; the default list the tasks in
// progress and the ones that moved in the week.
export function chatList(conversations, tasks, q, now) {
  const flag = (k) => ["1", "true", "yes"].includes(q.get(k) || "");
  const since = keepSince(now);
  const kind = flag("archived") || flag("all") ? "archived" : flag("closed") ? "closed" : "";
  if (!kind) {
    const rows = conversations.filter((c) => c.status !== "archived" && (c.status !== "closed" || moved(c) >= since)).sort(newestFirst);
    return {
      status: 200,
      body: {
        conversations: rows,
        tasks: tasks.filter((t) => !FINISHED.has(t.status) || (t.updated_at || "") >= since),
        done_total: conversations.filter((c) => c.status === "closed").length,
      },
    };
  }
  const limit = limitOf(q, CHAT_PAGE, 200, false);
  if (limit === null) return bad("limit", "Use ?limit=50.");
  // The closed page starts where the default list stops, a week back.
  const before = q.get("before") || (kind === "closed" ? since : "");
  const [bAt, bId = ""] = before.split("~");
  let rows = conversations.filter((c) => c.status === kind);
  if (before) rows = rows.filter((c) => moved(c) < bAt || (moved(c) === bAt && bId !== "" && c.id < bId));
  rows.sort(newestFirst);
  const more = rows.length > limit;
  const page = rows.slice(0, limit);
  const last = page[page.length - 1];
  let paged = [];
  if (kind === "closed") {
    const to = before ? bAt : since;
    const from = more && last ? moved(last) : "";
    paged = tasks.filter((t) => FINISHED.has(t.status) && (t.updated_at || "") < to && (!from || (t.updated_at || "") >= from));
  }
  return { status: 200, body: { conversations: page, tasks: paged, has_more: more, next_before: more && last ? moved(last) + "~" + last.id : null } };
}

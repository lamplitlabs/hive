// ----- A project's Board lists, as crates/hive-hub/src/board_list.rs answers them -----
// GET projects/{slug}/threads, .../suggestions and .../claims over the raw
// fixture arrays: what is live by default, the finished rows a page at a
// time, newest first. A cursor (`before`) is the `next_before` of the page
// before: "<time>~<key>", split at the first "~"; the time half may be empty,
// the key half may not. `limit` is 1 to 200. Bad input is a 400 with error,
// why and fix, as the hub answers it.

export const BOARD_LIST_MAX = 200;
export const THREAD_STATUSES = ["open", "stale", "closed"];
export const LIVE_SUGGESTIONS = ["eligible", "needs votes"];
export const OVERVIEW_STALE_CLAIMS = 20;
export const OVERVIEW_OPEN_THREADS = 5;

const refuse = (error, why, fix) => ({ status: 400, body: { error, why, fix } });
const text = (row, key) => (row[key] === undefined || row[key] === null ? "" : String(row[key]));
// Newest first: `at` descending, then `key` descending, both as plain text.
const newestFirst = (at, key) => (a, b) => {
  const x = text(a, at),
    y = text(b, at);
  if (x !== y) return x < y ? 1 : -1;
  const i = text(a, key),
    j = text(b, key);
  return i < j ? 1 : i > j ? -1 : 0;
};

// `limit` and `before` from `q`, or the 400 that refuses them.
function pageOf(q, shape) {
  let limit = 0;
  const raw = q.get("limit") || "";
  if (raw) {
    limit = Number(raw);
    if (!/^\d+$/.test(raw) || limit < 1 || limit > BOARD_LIST_MAX) return { bad: refuse("Invalid limit", "limit must be a positive integer within the supported range.", "Send a limit from 1 to " + BOARD_LIST_MAX + ", or leave it out for every row.") };
  }
  const before = q.get("before") || "";
  let cursor = null;
  if (before) {
    const cut = before.indexOf("~");
    const key = cut < 0 ? "" : before.slice(cut + 1);
    if (!key) return { bad: refuse("Invalid before", "before must be " + shape + ", the next_before of an earlier answer.", "Send the next_before of the previous page unchanged, or leave before out to start with the newest row.") };
    cursor = { at: before.slice(0, cut), key };
  }
  return { limit, cursor };
}

// Cut `rows` (sorted newest first) to the page asked for.
function cut(rows, { limit, cursor }, at, key) {
  const after = cursor ? rows.filter((r) => text(r, at) < cursor.at || (text(r, at) === cursor.at && text(r, key) < cursor.key)) : rows;
  const page = limit ? after.slice(0, limit) : after;
  const has_more = page.length < after.length;
  const last = page[page.length - 1];
  return { rows: page, has_more, next_before: has_more && last ? text(last, at) + "~" + text(last, key) : null };
}

/** GET threads for `q` (URLSearchParams) over every thread: { status, body }. */
export function threadList(threads, q, staleDays = 30) {
  const status = q.get("status") || "open";
  const statuses = status === "all" ? THREAD_STATUSES : THREAD_STATUSES.includes(status) ? [status] : null;
  if (!statuses) return refuse("Invalid thread status", "status must be open, stale, closed or all.", "Leave status out for the open threads, or send stale, closed or all.");
  const page = pageOf(q, "<last>~<key>");
  if (page.bad) return page.bad;
  const counts = Object.fromEntries(THREAD_STATUSES.map((s) => [s, threads.filter((t) => t.status === s).length]));
  const areas = [...new Set(threads.map((t) => text(t, "area")))].sort();
  const area = (q.get("in") || "").trim();
  const words = (q.get("q") || "").trim().toLowerCase();
  const matching = threads
    .filter((t) => statuses.includes(t.status))
    .filter((t) => !area || t.area === area)
    .filter((t) => !words || text(t, "key").toLowerCase().includes(words) || text(t, "summary").toLowerCase().includes(words))
    .sort(newestFirst("last", "key"));
  const { rows, has_more, next_before } = cut(matching, page, "last", "key");
  return { status: 200, body: { threads: rows, counts, areas, total: matching.length, has_more, next_before, stale_days: staleDays } };
}

/** GET suggestions for `q` over every suggestion, in the board's rank order. */
export function suggestionList(suggestions, q) {
  const status = (q.get("status") || "live").trim();
  if (!/^[a-z :]+$/.test(status)) return refuse("Invalid suggestion status", "status must be live, finished, all or one suggestion status.", "Leave status out for the live suggestions, or send finished, all, or a status such as built.");
  const page = pageOf(q, "<date>~<id>");
  if (page.bad) return page.bad;
  const live = status === "live";
  if (live && (page.limit || page.cursor)) return refuse("Invalid limit", "The live suggestions come whole, in rank order; only the finished ones come a page at a time.", "Leave limit and before out, or ask for status=finished.");
  const isLive = (s) => LIVE_SUGGESTIONS.includes(s.status);
  const holds = (s) => (live ? isLive(s) : status === "finished" ? !isLive(s) : status === "all" ? true : s.status === status);
  const counts = Object.fromEntries(LIVE_SUGGESTIONS.map((s) => [s, 0]));
  for (const s of suggestions) counts[s.status] = (counts[s.status] || 0) + 1;
  const matching = suggestions.filter(holds);
  const liveN = suggestions.filter(isLive).length;
  const base = { counts, live: liveN, finished: suggestions.length - liveN, total: matching.length };
  if (live) return { status: 200, body: { suggestions: matching, ...base, has_more: false, next_before: null } };
  const { rows, has_more, next_before } = cut([...matching].sort(newestFirst("date", "id")), page, "date", "id");
  return { status: 200, body: { suggestions: rows, ...base, has_more, next_before } };
}

/** GET claims (the ones that ran out) for `q`. */
export function claimList(claims, q) {
  const status = q.get("status") || "";
  if (status && status !== "stale") return refuse("Invalid claim status", "Only the claims that ran out are listed here; the live ones are on the overview.", "Leave status out, or send status=stale.");
  const page = pageOf(q, "<expires>~<id>");
  if (page.bad) return page.bad;
  const all = [...claims].sort(newestFirst("expires", "id"));
  const { rows, has_more, next_before } = cut(all, page, "expires", "id");
  return { status: 200, body: { claims: rows, total: all.length, has_more, next_before } };
}

/** The overview as the hub caps it: the five top open threads (the ones with an open question or handoff first, then the newest) and the 20 newest stale claims; the counts stay whole. */
export function cappedOverview(overview) {
  const waiting = (t) => (t.open_questions || 0) + (t.open_handoffs || 0);
  const byLast = newestFirst("last", "key");
  const open = (overview.open_threads || []).filter((t) => !t.status || t.status === "open");
  return {
    ...overview,
    open_threads: [...open].sort((a, b) => waiting(b) - waiting(a) || byLast(a, b)).slice(0, OVERVIEW_OPEN_THREADS),
    stale_claims: [...(overview.stale_claims || [])].sort(newestFirst("expires", "id")).slice(0, OVERVIEW_STALE_CLAIMS),
  };
}

// ----- a busy board: thousands of finished rows -------------------------------
// The fixtures hold a handful of threads; the mock tests page this one.

const AREAS = ["api", "evolution", "console", "runner"];
const AGENTS = ["iris-7", "atlas-3", "quartz-113", "pallas-113"];
const iso = (ms) => new Date(ms).toISOString().replace(/\.\d+Z$/, "Z");

export function busyBoard(now = Date.parse("2026-11-30T09:00:00Z")) {
  const hour = 3600e3;
  const threads = [];
  const n = { open: 12, stale: 340, closed: 1600 };
  let i = 0;
  for (const [status, count] of Object.entries(n))
    for (let k = 0; k < count; k++, i++) {
      const area = AREAS[i % AREAS.length];
      const thread = status + "-" + String(k).padStart(4, "0");
      const age = status === "open" ? k * 5 * hour : status === "stale" ? (31 * 24 + k * 7) * hour : (k * 3 + 1) * hour;
      threads.push({
        key: area + "/" + thread,
        area,
        thread,
        posts: 2 + (k % 9),
        last: iso(now - age),
        status,
        resolution: status === "closed" ? (k % 3 ? "tested" : "dropped") : "",
        summary: (status === "closed" ? "Settled: " : status === "stale" ? "Went quiet: " : "") + "board paging case " + k + " in " + area,
        participants: [AGENTS[k % AGENTS.length], AGENTS[(k + 1) % AGENTS.length]],
        last_by: AGENTS[k % AGENTS.length],
        last_kind: status === "closed" ? "result" : "finding",
        open_questions: status === "open" && k % 4 === 0 ? 1 : 0,
        open_handoffs: 0,
        active_claims: [],
      });
    }
  const suggestions = [];
  const kinds = [
    ["eligible", 9],
    ["needs votes", 4],
    ["built", 120],
    ["tried", 80],
    ["rejected", 60],
    ["closed", 400],
  ];
  i = 0;
  for (const [status, count] of kinds)
    for (let k = 0; k < count; k++, i++) {
      const live = LIVE_SUGGESTIONS.includes(status);
      const up = live ? (status === "eligible" ? 2 + (k % 2) : 1) : 2;
      const down = status === "rejected" ? 3 : 0;
      suggestions.push({
        id: iso(now - (i * 7 + 1) * hour).replace(/[-:]/g, "").replace("Z", "Z-busy-" + i),
        agent: AGENTS[i % AGENTS.length],
        thread_key: "evolution/idea-" + i,
        date: iso(now - (i * 7 + 1) * hour),
        score: up - down,
        up,
        down,
        voters: up + down,
        status,
        summary: "Idea " + i + ": " + (live ? "page the " + AREAS[i % AREAS.length] + " list" : "an older idea that ended " + status),
        votes: [],
        quorum: 2,
        expiry_days: 14,
      });
    }
  const order = { eligible: 0, "needs votes": 1 };
  suggestions.sort((a, b) => (order[a.status] ?? 3) - (order[b.status] ?? 3) || b.score - a.score || (a.date < b.date ? -1 : a.date > b.date ? 1 : 0));
  const claims = [];
  for (let k = 0; k < 260; k++)
    claims.push({
      id: "busy-claim-" + String(k).padStart(4, "0"),
      agent: AGENTS[k % AGENTS.length],
      thread_key: AREAS[k % AREAS.length] + "/stale-" + String(k).padStart(4, "0"),
      summary: "Picked up board paging case " + k,
      date: iso(now - (k * 9 + 6) * hour),
      expires: iso(now - (k * 9 + 4) * hour),
    });
  const open = threads.filter((t) => t.status === "open");
  const overview = {
    board_present: true,
    posts_without_kind: 0,
    quorum: 2,
    claims_active: 1,
    claims_expired: claims.length,
    threads_open: open.length,
    threads_stale: n.stale,
    threads_closed: n.closed,
    posts: threads.reduce((a, t) => a + t.posts, 0),
    posts_without_provenance: 0,
    suggestions_eligible: 9,
    suggestions_plannable: 3,
    suggestions_needing_votes: 4,
    suggestions_rejected: 60,
    suggestions_expired: 0,
    amendments_open: 0,
    amendments_passed: 0,
    proposals_awaiting: 0,
    proposals_decided: 0,
    active_claims: [{ id: "busy-claim-live", agent: "iris-7", thread_key: "api/open-0000", summary: "Paging the board lists", date: iso(now - hour), expires: iso(now + 3 * hour) }],
    stale_claims: claims,
    open_threads: open,
    recent_posts: [],
    evolution: {},
    kinds: { finding: 900, claim: 1200, result: 1600, suggestion: suggestions.length },
    areas: AREAS,
    agents: AGENTS.map((agent, k) => ({ agent, posts: 400 - k * 50, last: iso(now - k * hour) })),
  };
  return { threads, suggestions, claims, overview };
}

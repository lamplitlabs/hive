// A long feed that reads oldest to newest - the lead chat, a board thread,
// a task's activity - loads its latest part, then grows two ways (TASK-206):
// a poll adds what is new at the bottom, and "Show earlier" adds a page of
// older rows at the top. The hub answers every fetch with the same shape:
// the rows in reading order, `has_more` and `next_before` while older rows
// are left, and `reset` when a `since` anchor is gone. These functions keep
// what the console holds; they are pure, so feed.test.mjs drives them.

export interface Feed<T, M = unknown> {
  rows: T[]; // oldest first
  meta: M; // the rest of the newest answer: lead_work, the thread row, runs
  hasMore: boolean; // rows older than rows[0] are left on the server
  nextBefore: string; // the `before` of the next page back
}

export interface FeedPage<T, M = unknown> {
  rows: T[];
  meta: M;
  hasMore: boolean;
  nextBefore: string;
  reset: boolean;
}

// One hub answer read as a page: `key` names the rows (messages, posts,
// items); everything else in it is the page's meta.
export function pageOf<T, M = Record<string, unknown>>(payload: unknown, key: string): FeedPage<T, M> {
  const p = (payload ?? {}) as Record<string, unknown>;
  const rows = Array.isArray(p[key]) ? (p[key] as T[]) : [];
  const meta = { ...p };
  delete meta[key];
  return {
    rows,
    meta: meta as M,
    hasMore: p.has_more === true,
    nextBefore: typeof p.next_before === "string" ? p.next_before : "",
    reset: p.reset === true,
  };
}

// What a first load holds: the latest page as it came.
export function fromLatest<T, M>(page: FeedPage<T, M>): Feed<T, M> {
  return { rows: page.rows, meta: page.meta, hasMore: page.hasMore, nextBefore: page.hasMore ? page.nextBefore : "" };
}

// A poll's `since` answer laid onto what is held: a row already held is
// replaced where it stands (an activity line that is still changing, a job
// that finished), a new one goes to the bottom. A row older than the first
// held one belongs to a page not loaded yet and waits for it; `older` says
// which (a feed without one never gets such rows). A `reset` answer is the
// latest page: it replaces the lot.
export function appendSince<T, M>(
  held: Feed<T, M>,
  page: FeedPage<T, M>,
  id: (row: T) => string,
  older?: (row: T, first: T) => boolean,
): Feed<T, M> {
  if (page.reset) return fromLatest(page);
  if (!page.rows.length) return { ...held, meta: page.meta };
  const at = new Map(held.rows.map((r, i) => [id(r), i]));
  const rows = [...held.rows];
  const first = held.rows[0];
  for (const r of page.rows) {
    const i = at.get(id(r));
    if (i !== undefined) {
      rows[i] = r;
      continue;
    }
    if (held.hasMore && first !== undefined && older?.(r, first)) continue;
    at.set(id(r), rows.length);
    rows.push(r);
  }
  return { ...held, rows, meta: page.meta };
}

// A poll that fetches the latest page again (a feed whose route takes no
// `since`): the page replaces the held rows from its first row on, and the
// earlier pages the reader opened stay above it. When the page no longer
// reaches a held row (more came than one page holds) it starts over.
export function mergeLatest<T, M>(held: Feed<T, M>, page: FeedPage<T, M>, id: (row: T) => string): Feed<T, M> {
  if (!page.hasMore || !page.rows.length) return fromLatest(page);
  const head = id(page.rows[0]!);
  const i = held.rows.findIndex((r) => id(r) === head);
  if (i < 0) return fromLatest(page);
  return { ...held, rows: [...held.rows.slice(0, i), ...page.rows], meta: page.meta };
}

// A "Show earlier" page laid on top: rows already held are not repeated,
// and the cursor moves to the new oldest row. The meta stays the newest.
export function prependEarlier<T, M>(held: Feed<T, M>, page: FeedPage<T, M>, id: (row: T) => string): Feed<T, M> {
  const have = new Set(held.rows.map(id));
  const fresh = page.rows.filter((r) => !have.has(id(r)));
  return { ...held, rows: [...fresh, ...held.rows], hasMore: page.hasMore, nextBefore: page.hasMore ? page.nextBefore : "" };
}

// A list in the meta that each answer fills only for its own rows - the
// tasks GET /messages names for the messages it returned - kept across
// answers: the newest answer's meta, with `key` holding every row named so
// far, the newest answer's copy of a row winning. Without such a list in
// either, the newest meta as it came.
export function keepNamed<M>(held: M, fresh: M, key: string, id: (row: { id: string }) => string = (r) => r.id): M {
  const h = (held ?? {}) as Record<string, unknown>;
  const f = (fresh ?? {}) as Record<string, unknown>;
  const was = Array.isArray(h[key]) ? (h[key] as { id: string }[]) : [];
  const now = Array.isArray(f[key]) ? (f[key] as { id: string }[]) : [];
  if (!was.length && !Array.isArray(f[key])) return fresh;
  return { ...f, [key]: unionById(now, was, id) } as M;
}

// The `since` of the next poll: the newest row held, or "" before any.
export function sinceOf<T>(held: Feed<T, unknown> | undefined, id: (row: T) => string): string {
  const last = held?.rows[held.rows.length - 1];
  return last === undefined ? "" : id(last);
}

// `path` with one more query parameter.
export function withParam(path: string, key: string, value: string): string {
  return path + (path.includes("?") ? "&" : "?") + encodeURIComponent(key) + "=" + encodeURIComponent(value);
}

// The scroll offset that keeps the reader on the row they were reading
// once rows were added above it: the box grew by the added height, so the
// offset moves by as much. Absolute, so a browser that already anchored
// the scroll ends up at the same place.
export function keptScrollTop(top: number, heightBefore: number, heightAfter: number): number {
  return Math.max(0, top + (heightAfter - heightBefore));
}

// The Sessions list: the default answer (open sessions and the week's
// closed ones) and the older pages the owner asked for, as one list. The
// default answer wins for a session in both - it is the fresh one - and a
// session appears once.
export function unionById<T>(fresh: T[], pages: T[], id: (row: T) => string): T[] {
  const have = new Set(fresh.map(id));
  const out = [...fresh];
  for (const r of pages) {
    const k = id(r);
    if (have.has(k)) continue;
    have.add(k);
    out.push(r);
  }
  return out;
}

// The pages of older rows a list holds beside its default answer (the
// Sessions list's "Show older" and "Show archived", TASK-206).
export interface ListPages<C, T> {
  conversations: C[];
  tasks: T[];
  hasMore: boolean;
  nextBefore: string;
  loaded: boolean; // a first page came back
}

export function noPages<C, T>(): ListPages<C, T> {
  return { conversations: [], tasks: [], hasMore: false, nextBefore: "", loaded: false };
}

// One more page added under the ones held: each row once, the cursor moved.
export function addListPage<C extends { id: string }, T extends { id: string }>(
  held: ListPages<C, T>,
  page: { conversations?: C[]; tasks?: T[]; has_more?: boolean; next_before?: string | null },
): ListPages<C, T> {
  const more = page.has_more === true && !!page.next_before;
  return {
    conversations: unionById(held.conversations, page.conversations ?? [], (c) => c.id),
    tasks: unionById(held.tasks, page.tasks ?? [], (t) => t.id),
    hasMore: more,
    nextBefore: more ? (page.next_before ?? "") : "",
    loaded: true,
  };
}

// How many closed sessions the server has that the list does not show
// yet: its count less the closed ones held.
export function closedLeft(total: number | undefined, held: { status: string }[]): number {
  if (!total) return 0;
  return Math.max(0, total - held.filter((c) => c.status === "closed").length);
}

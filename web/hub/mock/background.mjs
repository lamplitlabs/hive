// GET chat/background and chat/background/<job id> as
// crates/hive-hub/src/chat_background.rs answers them: the sessions the fleet
// runs on its own (self-improvement, reviews, research, lead sittings, votes,
// clean-up), one row per piece of work. A row is a fold - every job of one
// project, kind and title that is not an owner's task's - described by the
// job that comes first: running, then queued in FIFO order, then paused
// or otherwise held up, then the newest that ended.
// Pure (no server state, no clock) so mock/background.test.mjs can drive it;
// the mock's own jobs and runs are in mock/background-fixtures.mjs.

export const CATEGORIES = ["improve", "review", "research", "lead", "vote", "other"];
export const PAGE_LIMIT = 30;
export const MAX_LIMIT = 200;
export const RESULT_CHARS = 240;
export const EARLIER_LIMIT = 20;

const TASK_SOURCE_PREFIX = "task:";
const FINISHED = new Set(["done", "failed", "cancelled"]);
const DAY_MS = 86_400_000;

// The category of a job kind; a kind nobody named, a new one included, is "other".
export function categoryOf(kind) {
  switch (kind) {
    case "improve":
    case "experiment":
    case "baseline":
      return "improve";
    case "review":
      return "review";
    case "reflect":
    case "onboard":
    case "answer":
      return "research";
    case "lead":
      return "lead";
    case "ballot":
      return "vote";
    default:
      return "other";
  }
}

// `text` as one line, cut to `max` characters with "…" when it was longer.
export function oneLine(text, max) {
  const chars = Array.from((text || "").split(/\s+/).filter(Boolean).join(" "));
  return chars.length > max ? chars.slice(0, max).join("") + "…" : chars.join("");
}

// What a run's `steps` number counts on the hub: the tool calls its agent
// made, not the rows of its transcript (messages, results, Hive's notes).
const ACTIONS = new Set(["command", "read", "grep", "glob", "edit", "write", "mcp", "skill", "fetch", "process", "memory", "search", "subagent", "task", "computer"]);
export const stepCount = (steps) => steps.filter((s) => ACTIONS.has(s.kind)).length;

const iso = (ms) => new Date(ms).toISOString().replace(/\.\d{3}Z$/, "Z");
const first = (...values) => values.find((v) => v) ?? "";
const ofTask = (j) => (j.source || "").startsWith(TASK_SOURCE_PREFIX);
const bad = (error, why, fix) => ({ status: 400, body: { error, why, fix } });
// Newest first: greatest created_at, then greatest id.
const newestFirst = (a, b) => (a.created_at === b.created_at ? (a.id < b.id ? 1 : a.id > b.id ? -1 : 0) : a.created_at < b.created_at ? 1 : -1);
const queuedAt = (j) => j.queued_at || j.created_at;
const ready = (j) => j.status === "queued" && !j.lead_paused;
const group = (j) => (j.status === "leased" ? 0 : ready(j) ? 1 : FINISHED.has(j.status) ? 3 : 2);

// The same order picks the job that stands for its fold and lists the folds.
function backgroundOrder(a, b) {
  const byGroup = group(a) - group(b);
  if (byGroup) return byGroup;
  if (!ready(a)) return newestFirst(a, b);
  return Date.parse(queuedAt(a)) - Date.parse(queuedAt(b)) || a.queue_seq - b.queue_seq || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0);
}

// The run a job's row describes: its latest.
function latestRun(sessions, job) {
  let best = null;
  for (const s of sessions)
    if (s.job_id === job && (!best || s.started_at > best.started_at || (s.started_at === best.started_at && s.id > best.id))) best = s;
  return best;
}

function row(job, sessions, runs) {
  const s = latestRun(sessions, job.id);
  return {
    job: job.id,
    project: job.project,
    kind: job.kind,
    category: categoryOf(job.kind),
    title: job.title,
    source: job.source,
    created_by: job.created_by,
    created_at: job.created_at,
    job_status: job.status,
    ...(job.status === "queued" ? { queued_at: queuedAt(job) } : {}),
    ...(job.status === "queued" && job.lead_paused ? { lead_paused: true } : {}),
    ...(job.status === "waiting" ? { wait_until: job.wait_until } : {}),
    agent: first(job.lease_agent, job.agent, s?.agent),
    session: s?.id ?? "",
    status: s?.status ?? "",
    started_at: first(s?.started_at, job.created_at),
    updated_at: first(s?.updated_at, job.finished_at, job.created_at),
    ended_at: first(s?.ended_at, job.finished_at),
    steps: s?.steps ?? 0,
    cost: s?.cost ?? 0,
    runs,
    result: oneLine(job.result, RESULT_CHARS),
  };
}

// Every fold of `project` ("" for all): the job that stands for it and how many jobs it holds.
function folds(jobs, project) {
  const by = new Map();
  for (const [index, job] of jobs.entries()) {
    if (ofTask(job) || (project && job.project !== project)) continue;
    // In place of an events table, a mock job can supply its queue sequence;
    // otherwise its position in the fixtures stands in for the job's rowid.
    const j = ready(job) ? { ...job, queue_seq: job.queue_seq ?? index + 1 } : job;
    const key = j.project + "\n" + j.kind + "\n" + j.title;
    const f = by.get(key);
    if (!f) by.set(key, { job: j, runs: 1 });
    else {
      f.runs++;
      if (backgroundOrder(j, f.job) < 0) f.job = j;
    }
  }
  return [...by.values()];
}

// The list the Sessions page polls. Without `before`: every fold still going
// (leased, ready FIFO, then held up; none counts against `limit`), then
// the newest `limit` finished ones. With `before` (`<created_at>~<job id>`):
// the finished folds older than it and nothing else. `counts` (the folds of
// the last 24 hours or still going) and `working` follow `project` and never
// `category`.
export function backgroundList(jobs, sessions, q, nowIso) {
  const rawLimit = q.get("limit") ?? "";
  if (rawLimit !== "" && !/^\d{1,15}$/.test(rawLimit))
    return bad("Invalid limit", "limit must be a non-negative integer within the supported range.", "Use a valid limit query parameter.");
  const limit = Math.min(Math.max(rawLimit === "" ? PAGE_LIMIT : Number(rawLimit), 1), MAX_LIMIT);
  const category = q.get("category") ?? "";
  if (category && !CATEGORIES.includes(category))
    return bad("Invalid category", "category must be one of " + CATEGORIES.join(", ") + ".", "Name one of them, or leave category out for every background session.");
  const before = q.get("before") ?? "";
  const cut = before.indexOf("~");
  const cursor = cut > 0 && cut < before.length - 1 ? { at: before.slice(0, cut), id: before.slice(cut + 1) } : null;
  if (before && !cursor)
    return bad("Invalid before", "before must be <created_at>~<job id>, as next_before gave it.", "Send the next_before of the page before this one.");

  const all = folds(jobs, q.get("project") ?? "");
  const now = Date.parse(nowIso);
  const since = Number.isFinite(now) ? iso(now - DAY_MS) : null;
  const counts = { all: 0, ...Object.fromEntries(CATEGORIES.map((c) => [c, 0])) };
  let working = 0;
  for (const f of all) {
    if ((since !== null && f.job.created_at >= since) || !FINISHED.has(f.job.status)) {
      counts.all++;
      counts[categoryOf(f.job.kind)]++;
    }
    if (f.job.status === "leased") working++;
  }

  const picked = all.filter((f) => !category || categoryOf(f.job.kind) === category).sort((a, b) => backgroundOrder(a.job, b.job));
  let open = picked.filter((f) => !FINISHED.has(f.job.status));
  let done = picked.filter((f) => FINISHED.has(f.job.status));
  if (cursor) {
    open = [];
    done = done.filter((f) => f.job.created_at < cursor.at || (f.job.created_at === cursor.at && f.job.id < cursor.id));
  }
  const hasMore = done.length > limit;
  done = done.slice(0, limit);
  const last = done[done.length - 1];
  return {
    status: 200,
    body: {
      sessions: [...open, ...done].map((f) => row(f.job, sessions, f.runs)),
      counts,
      working,
      has_more: hasMore,
      next_before: hasMore && last ? last.job.created_at + "~" + last.job.id : null,
    },
  };
}

// One job as the page opens it: its row with the whole brief and result and
// its branch, every run of it oldest first, and the other jobs of its fold
// newest first (the first EARLIER_LIMIT of `earlier_total`). Any job
// answers, a task's too; `only` names the one project a scoped hub serves.
export function backgroundDetail(jobs, sessions, id, only = "") {
  const job = id ? jobs.find((j) => j.id === id) : null;
  if (!job || (only && job.project !== only))
    return { status: 404, body: { error: "No such session", why: "There is no background session for job " + id + ".", fix: "Pick one from the list." } };
  const others = jobs
    .filter((j) => j.id !== job.id && j.project === job.project && j.kind === job.kind && j.title === job.title && ofTask(j) === ofTask(job))
    .sort(newestFirst);
  const runs = sessions
    .filter((s) => s.job_id === job.id)
    .sort((a, b) => (a.started_at === b.started_at ? (a.id < b.id ? -1 : 1) : a.started_at < b.started_at ? -1 : 1));
  return {
    status: 200,
    body: {
      session: { ...row(job, sessions, others.length + 1), brief: job.brief, result: job.result, branch: job.branch },
      runs,
      earlier: others.slice(0, EARLIER_LIMIT).map((j) => ({
        job: j.id,
        job_status: j.status,
        agent: first(j.lease_agent, j.agent, latestRun(sessions, j.id)?.agent),
        at: first(j.finished_at, j.created_at),
        result: oneLine(j.result, RESULT_CHARS),
      })),
      earlier_total: others.length,
    },
  };
}

// The console's Stop on a background job (POST jobs/<id>/stop {requeue}),
// done at once where the runner would do it a moment later: the run ends
// cancelled, and the job is cancelled by the owner or, with `requeue`, back
// in the queue. null when `bg` holds no such job, so the caller can answer
// its own 404. Changes `bg` in place.
export function stopBackground(bg, id, requeue, nowIso) {
  const job = bg.jobs.find((j) => j.id === id);
  if (!job) return null;
  if (job.status !== "leased")
    return { status: 409, body: { error: "Job " + job.id + " is " + job.status + " with no run in flight", why: "The job has no run in flight to stop.", fix: "Refresh: the run may have ended already." } };
  const run = latestRun(bg.sessions, job.id);
  if (run) {
    Object.assign(run, { status: "cancelled", exit_status: "cancelled", error: "cancelled by the owner", ended_at: nowIso, updated_at: nowIso, cancel_requested_at: nowIso });
    const steps = (bg.steps[run.id] ??= []);
    steps.push({ n: steps.length, at: nowIso, kind: "exit", content: "cancelled", command: "", exit_code: null, duration_ms: 0, prompt_tokens: 0, completion_tokens: 0, model: "" });
    delete bg.pending?.[run.id];
  }
  if (requeue) {
    const seq = bg.jobs.reduce((n, j) => Math.max(n, j.queue_seq ?? 0), bg.jobs.length) + 1;
    Object.assign(job, { status: "queued", queued_at: nowIso, queue_seq: seq, lease_agent: "", finished_at: "", result: "" });
  } else Object.assign(job, { status: "cancelled", finished_at: nowIso, result: "cancelled by the owner" });
  return { status: 200, body: { job: job.id, run: run?.id ?? "", executor: run?.executor || "local", requeue }, run: run?.id ?? "" };
}

// A run that is still going does one more step: the next of the steps its
// fixture holds back moves into the transcript, dated now. True when a step
// moved. The server calls it every few seconds while someone reads, so the
// page's live view has something to follow.
export function advanceBackground(bg, nowIso) {
  let moved = false;
  for (const [id, waiting] of Object.entries(bg.pending ?? {})) {
    const run = bg.sessions.find((s) => s.id === id);
    if (!run || run.status !== "running" || !waiting.length) continue;
    const steps = (bg.steps[id] ??= []);
    const step = { ...waiting.shift(), n: steps.length, at: nowIso };
    steps.push(step);
    run.steps = stepCount(steps);
    run.updated_at = nowIso;
    if (step.kind === "assistant") run.calls++;
    moved = true;
  }
  return moved;
}

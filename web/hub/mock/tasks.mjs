export const TASK_WORK_TITLE = "Await the price lookup before reading the total";
export const TASK_WORK_ID = "TASK-002";

const countKeys = ["jobs_total", "jobs_queued", "jobs_blocked", "jobs_running", "jobs_done", "jobs_failed"];

const stamp = (at, offset = 0) => new Date(Date.parse(at) + offset).toISOString();

function taskDefaults(task) {
  return {
    ...task,
    jobs_total: task.jobs_total ?? 0,
    jobs_queued: task.jobs_queued ?? 0,
    jobs_blocked: task.jobs_blocked ?? 0,
    jobs_running: task.jobs_running ?? 0,
    jobs_done: task.jobs_done ?? 0,
    jobs_failed: task.jobs_failed ?? 0,
    working: Array.isArray(task.working) ? task.working : [],
  };
}

function counts(jobs) {
  const out = { jobs_total: jobs.length, jobs_queued: 0, jobs_blocked: 0, jobs_running: 0, jobs_done: 0, jobs_failed: 0 };
  for (const job of jobs) {
    if (job.status === "queued") out.jobs_queued += 1;
    else if (job.status === "blocked") out.jobs_blocked += 1;
    else if (job.status === "leased" || job.status === "running") out.jobs_running += 1;
    else if (job.status === "done") out.jobs_done += 1;
    else if (job.status === "failed") out.jobs_failed += 1;
  }
  return out;
}

export function taskWorkFocus(detail, at) {
  const job = detail?.jobs?.find((j) => j.title === TASK_WORK_TITLE);
  if (!job) return null;
  return {
    job: job.id,
    kind: "improve",
    title: TASK_WORK_TITLE,
    agent: "cinder",
    since: stamp(at, -540_000),
    executor: "local",
  };
}

// The owner's task whose queued step the daemon named as waiting past ten
// minutes (job.owner-wait, crates/hive-runner/src/owner_wait.rs): its wait
// line says since when and what held it.
export const TASK_WAIT_ID = "TASK-001";

export function taskWaitFocus(detail, at) {
  const job = detail?.jobs?.find((j) => j.status === "queued");
  if (!job) return null;
  const since = stamp(at, -2_820_000);
  return {
    job: job.id,
    project: job.project,
    title: job.title,
    since,
    at: stamp(since, 600_000),
    reasons: ["lanes full", "load 27 > 24"],
  };
}

export function taskDetailScenario(detail, at) {
  const task = taskDefaults(detail.task || {});
  if (task.id === TASK_WAIT_ID) {
    const waiting = taskWaitFocus(detail, at);
    return waiting ? { ...detail, task: { ...task, waiting } } : { ...detail, task };
  }
  if (task.id !== TASK_WORK_ID) return { ...detail, task };
  const work = taskWorkFocus(detail, at);
  if (!work) return { ...detail, task };
  const jobs = (detail.jobs || []).map((job) => job.id === work.job ? { ...job, status: "leased", agent: "cinder" } : job);
  return {
    ...detail,
    jobs,
    task: {
      ...task,
      ...counts(jobs),
      working: [work],
    },
  };
}

export function taskScenarios(payload, at, details = {}) {
  return {
    ...payload,
    tasks: (payload.tasks || []).map((raw) => {
      const task = taskDefaults(raw);
      if (task.id === TASK_WAIT_ID) {
        const waiting = details[task.id] && taskWaitFocus(details[task.id], at);
        return waiting ? { ...task, waiting } : task;
      }
      if (task.id !== TASK_WORK_ID) return task;
      const detail = taskDetailScenario(details[task.id] || { task, jobs: [] }, at);
      return { ...task, ...Object.fromEntries(countKeys.map((key) => [key, detail.task[key]])), working: detail.task.working };
    }),
  };
}

// ----- GET /tasks: the list, as crates/hive-hub/src/task_list.rs answers it -----
// Newest change first (updated_at, then id, both descending, the id as plain
// text); `status` is one task status or a group (active = not done and not
// cancelled, closed = done or cancelled); `q` is one piece of text looked for in
// the id, the title and the brief, whatever its case; `limit` (1 to 200) and
// `before` (the `next_before` of the page before: "<updated_at>~<id>") page it.
// `counts` names every status in the project's scope and nothing else moves it.

export const TASK_STATUSES = ["open", "planned", "in_progress", "review", "done", "cancelled"];
export const TASK_LIST_MAX = 200;

const closedStatus = (s) => s === "done" || s === "cancelled";
const newestFirst = (a, b) => (a.updated_at === b.updated_at ? (a.id < b.id ? 1 : a.id > b.id ? -1 : 0) : a.updated_at < b.updated_at ? 1 : -1);
const refuse = (error, why, fix) => ({ status: 400, body: { error, why, fix } });

/**
 * `tasks` of GET /messages, as the hub answers it: the id, title and status
 * of each task `messages` are about and of the one asked for with `task=`
 * even before anybody wrote in it, inside `project` when one is named, by id.
 */
export function messageTasks(tasks, messages, project, task) {
  const about = new Set(messages.map((m) => m.task_id).filter(Boolean));
  if (task) about.add(task);
  return tasks
    .filter((t) => about.has(t.id) && (!project || t.project === project))
    .map(({ id, title, status }) => ({ id, title, status }))
    .sort((a, b) => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
}

/** The answer to GET /tasks for `q` (URLSearchParams) over `tasks`: { status, body }. */
export function taskList(tasks, q) {
  const project = q.get("project") || "";
  const status = q.get("status") || "";
  if (status && status !== "active" && status !== "closed" && !TASK_STATUSES.includes(status))
    return refuse("Invalid task status", "The requested status is not a task state.", "Use open, planned, in_progress, review, done or cancelled, or the groups active and closed.");
  let limit = 0;
  if (q.get("limit")) {
    limit = Number(q.get("limit"));
    if (!/^\d+$/.test(q.get("limit")) || limit < 1 || limit > TASK_LIST_MAX) return refuse("Invalid limit", "limit must be a positive integer within the supported range.", "Use a valid limit query parameter.");
  }
  let cursor = null;
  if (q.get("before")) {
    const cut = q.get("before").indexOf("~");
    const at = cut < 0 ? "" : q.get("before").slice(0, cut);
    const id = cut < 0 ? "" : q.get("before").slice(cut + 1);
    if (!at || !id) return refuse("Invalid before", "before is the next_before of an earlier answer: a task's updated_at, a ~ and its id.", "Send next_before back unchanged, or leave before out for the first page.");
    cursor = { updated_at: at, id };
  }
  const scope = tasks.filter((t) => !project || t.project === project);
  const counts = Object.fromEntries(TASK_STATUSES.map((s) => [s, scope.filter((t) => t.status === s).length]));
  const checking = scope.filter((t) => t.status === "review" && t.checking).length;
  const words = (q.get("q") || "").trim().toLowerCase();
  const matching = scope
    .filter((t) => !status || (status === "active" ? !closedStatus(t.status) : status === "closed" ? closedStatus(t.status) : t.status === status))
    .filter((t) => !words || [t.id, t.title, t.brief || ""].some((x) => x.toLowerCase().includes(words)))
    .sort(newestFirst);
  const after = cursor ? matching.filter((t) => newestFirst(cursor, t) < 0) : matching;
  const page = limit ? after.slice(0, limit) : after;
  const has_more = page.length < after.length;
  const last = page[page.length - 1];
  return { status: 200, body: { tasks: page, counts, checking, total: matching.length, has_more, next_before: has_more && last ? last.updated_at + "~" + last.id : null } };
}

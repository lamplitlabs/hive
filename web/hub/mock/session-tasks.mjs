// A session's own task, as the hub answers it (crates/hive-store/src/session_tasks.rs,
// crates/hive-hub/src/session_tasks.rs). Every top-level Code session of a
// project has one row in the tasks, so the Tasks page lists what the owner
// asked for in a session beside what they gave the project's team:
//
//   origin   "session:<session id>" - the task IS that session's work
//   session  { id, status }: the session's own status now
//   title    the session's title; brief: the owner's first message
//   lead "", job_id "", no steps, no workers: nobody but the session works on it
//   status   follows the session: in_progress (running, idle, ended), review
//            (waiting: it asked the owner something), done (closed),
//            cancelled (archived unfinished)
//
// The hub refuses to amend, cancel, move or message it and says where that
// is done instead; the Sessions page's task groups leave it out.

export const SESSION_ORIGIN = "session:";

/** The id of the session a task is the work of; null for every other task. */
export function sessionOf(task) {
  const o = String(task?.origin ?? "");
  return o.startsWith(SESSION_ORIGIN) ? o.slice(SESSION_ORIGIN.length) || null : null;
}

/** The task status a session status stands for (`task`: the task's status until now). */
export function sessionTaskStatus(session, task = "") {
  if (session === "waiting") return "review";
  if (session === "closed") return "done";
  if (session === "archived") return task === "done" ? "done" : "cancelled";
  return "in_progress";
}

// The two sessions of the demo that carry a task on the Tasks page, by the
// ids the Sessions page's fixtures (api/chat.json) already have. The first
// one stands idle in those fixtures while its sub-session works; `status`
// says running here so the card's "Working now" can be looked at. The
// second waits on the owner (it asked for access) in the fixtures themselves.
export const SESSION_TASK_SEEDS = [
  { id: "TASK-015", session: "chat-20261018T100200-b9c0de", status: "running" },
  { id: "TASK-016", session: "chat-20261018T105000-0b1d55" },
];

/**
 * The task row of a session: `conversation` is its row (id, title, project,
 * status, created_at, updated_at), `brief` the owner's first message,
 * `status` the session's status when it is not the row's own. `_session` is
 * the mock's own field (never served): the session status the row follows.
 */
export function sessionTaskRow({ id, conversation, brief = "", status }) {
  const now = status ?? conversation.status ?? "idle";
  return {
    id,
    project: conversation.project,
    title: conversation.title,
    status: sessionTaskStatus(now),
    priority: 10,
    lead: "",
    job_id: "",
    created_by: "human",
    created_at: conversation.created_at,
    updated_at: conversation.updated_at || conversation.created_at,
    current_rev: 1,
    brief,
    origin: SESSION_ORIGIN + conversation.id,
    jobs_total: 0,
    jobs_queued: 0,
    jobs_blocked: 0,
    jobs_running: 0,
    jobs_done: 0,
    jobs_failed: 0,
    working: [],
    _session: now,
  };
}

/** The demo's session tasks, from the conversations the fixtures hold; `first(id)` is a session's first message. */
export function seedSessionTasks(conversations, first = () => "", seeds = SESSION_TASK_SEEDS) {
  const rows = [];
  for (const seed of seeds) {
    const conversation = (conversations || []).find((c) => c.id === seed.session);
    // A task belongs to a project, and a sub-session is a step of its parent's work.
    if (!conversation || !conversation.project || conversation.parent) continue;
    rows.push(sessionTaskRow({ id: seed.id, conversation, brief: first(seed.session), status: seed.status }));
  }
  return rows;
}

/** Moves a session's task to where its session stands now; true when that changed it. */
export function followSession(task, status, at) {
  if (!sessionOf(task) || task._session === status) return false;
  task._session = status;
  task.status = sessionTaskStatus(status, task.status);
  if (at) task.updated_at = at;
  return true;
}

/** A task as it is served: `origin` on every one, `session` on a session's. */
export function servedTask(task) {
  const id = sessionOf(task);
  const out = { ...task, origin: task.origin ?? "" };
  return id ? { ...out, session: { id, status: task._session ?? "" } } : out;
}

/** The word for the write a task route asks for ("amended", "cancelled", "finished", "moved"). */
export function writeWord(action, body = {}) {
  if (action === "amend") return "amended";
  if (action === "cancel") return "cancelled";
  if (action === "status") return body?.status === "done" ? "finished" : body?.status === "cancelled" ? "cancelled" : "moved";
  return "changed";
}

/** Why amend, cancel and status are refused on a session's task, as fail() takes it; null for any other task. */
export function writeRefusal(task, what) {
  const session = sessionOf(task);
  if (!session) return null;
  return [
    409,
    task.id + " is a session's work and is not " + what + " here",
    "It follows its session: in progress while the session is open, done when the session is finished, cancelled when it is archived unfinished.",
    "Open the session (" + session + ") and write, finish or archive it there.",
  ];
}

/** Why a message on a session's task is refused; null for any other task. */
export function messageRefusal(task) {
  const session = sessionOf(task);
  if (!session) return null;
  return [
    400,
    task.id + " is the work of session " + session + "; a message on it would reach nobody",
    "a session's task follows its session: in progress while the session is open, done when it is finished, cancelled when it is archived unfinished",
    "write in the session, finish it or archive it there (the console's Sessions page, or hive session wake --id " + session + " '...')",
  ];
}

/** The Sessions page's task groups: every task but the sessions' own (`own`: their ids). */
export function withoutSessionTasks(tasks, own = []) {
  const ids = new Set(own);
  return (tasks || []).filter((t) => !sessionOf(t) && !ids.has(t.id));
}

/** The task of a session, "" when it has none: a conversation's `task_id`. */
export function taskIdOf(tasks, session) {
  return (tasks || []).find((t) => sessionOf(t) === session)?.id ?? "";
}

// Split a session, the way the hub's POST /chat with `split_from` does
// (crates/hive-harness conversation.rs `Manager::split`): a new top-level
// session that starts with the source's conversation. Its kind, folder,
// model, effort, approval and lockdown are the source's; a Code session may
// name another project. One note opens the new transcript and one is left
// in the source, each naming the other.

// The rows the new session's agent reads again: what was said, not the
// hub's own notes.
const carriedRow = (m) =>
  m.role === "question" ||
  m.role === "answer" ||
  ((m.role === "user" || m.role === "assistant") && String(m.content ?? "").trim() !== "") ||
  (m.role === "user" && [m.extra?.attachments, m.extra?.images].some((l) => Array.isArray(l) && l.length > 0));

const titleFrom = (text) => {
  const line = text.split("\n").find((l) => l.trim())?.trim() ?? text;
  return line.length > 120 ? line.slice(0, 119) + "\u2026" : line;
};

// Either a refusal as [status, what, why, fix], or the new session as GET
// chat/<id> answers it (`started`) and the note for the source (`note`,
// without its `n`: the caller numbers it after the source's newest row).
export function splitSession({ source, sourceId, id, at, text, body, projects = null, home = "/home/owner" }) {
  if (String(body.parent ?? "").trim())
    return [
      400,
      "A split session is not a sub-session",
      "The request names split_from " + sourceId + " and parent " + String(body.parent).trim() + ": a session split off another stands on its own at the top level, and a sub-session works for its parent.",
      "Send split_from alone for a new session that carries the conversation, or parent alone for a sub-session.",
    ];
  const upto = body.upto ?? 0;
  if (typeof upto !== "number" || !Number.isInteger(upto) || upto < 0)
    return [400, "Invalid upto", "upto is the number of the last message to carry: a whole number, 0 or more.", "Send upto as a JSON number, or leave it out to carry the whole conversation."];
  if (!source?.conversation) return [409, "no such session: " + sourceId, "The store could not complete this request.", "Refresh the page and check the request."];
  const src = source.conversation;
  const rows = Array.isArray(source.messages) ? source.messages : [];
  const newest = rows.reduce((m, x) => Math.max(m, x.n), 0);
  if (upto > newest)
    return [400, "That message is not in the session", "Session " + sourceId + " has no message " + upto + ": its transcript ends at " + newest + ".", "Name a message of the session, or 0 to carry the whole conversation."];
  const carried = rows.filter((m) => upto === 0 || m.n <= upto);
  const work = src.mode === "work";
  const named = String(body.project ?? "").trim();
  if (work && named)
    return [
      400,
      "A work session has no project",
      "Session " + sourceId + " is a work session, and the request names project " + named + ".",
      "Leave the project out: the new session is a work session like the one it is split from.",
    ];
  if (named && Array.isArray(projects) && !projects.includes(named)) return [409, "no such project: " + named, "The store could not complete this request.", "Refresh the page and check the request."];
  const project = work ? "" : named || src.project || "";
  const title = String(body.title ?? "").trim() || titleFrom(text);
  const folder = work ? src.folder || "" : "";
  const cwd = work ? folder || home + "/.hive/work/chat/" + id + "/files" : project ? home + "/.hive/work/chat/" + id + "/tree" : home + "/.hive/work/chat/" + id + "/scratch";
  const conversation = {
    id,
    title,
    project,
    ...(work ? { mode: "work", folder } : {}),
    work_project: work ? src.work_project || "" : "",
    cwd,
    branch: project ? "hive/chat-" + id.slice(-6) : "",
    status: "idle",
    session_id: "",
    provider: src.provider || "copilot",
    model: src.model || "",
    reasoning: src.reasoning || "",
    auto_approve: src.auto_approve !== false,
    lockdown: src.lockdown === true,
    created_by: "owner",
    created_at: at,
    updated_at: at,
    last_at: at,
    turns: 0,
    cost: 0,
    note: "",
    parent: "",
  };
  const started = {
    conversation,
    live: { status: "idle", note: "", stream: "", pending: null, queued: [], steered: [], background: [], turn_from: 0, turn_started_at: "", auto_approve: conversation.auto_approve, lockdown: conversation.lockdown, version: 1, session_id: "" },
    session_id: "",
    messages: [
      {
        conversation_id: id,
        n: 1,
        at,
        role: "note",
        content: "Split from: " + src.title,
        extra: (() => {
          const said = carried.filter(carriedRow);
          // Longer than an agent is handed at the start (conversation.rs
          // TRANSCRIPT_CARRY_CHARS): the note says so.
          const long = said.reduce((n, m) => n + String(m.content ?? "").length, 0) > 120_000;
          return { split_from: sourceId, title: src.title, upto: carried.reduce((m, x) => Math.max(m, x.n), 0), messages: said.length, ...(long ? { long: true } : {}) };
        })(),
      },
      { conversation_id: id, n: 2, at, role: "user", content: text, extra: {} },
    ],
    since: 0,
    steps: [],
    after: 0,
    artifacts: [],
    changes: null,
    ...(work ? { files: { folder: cwd, own: !folder, originals: "none", truncated: false, missing: false, changed: [] } } : {}),
    parent_title: "",
    children: [],
  };
  return { started, note: { conversation_id: sourceId, at, role: "note", content: "Split off a new session: " + title, extra: { split: id, title } } };
}

// A source's rows with the notes its splits left, numbered after its newest row.
export function withSplitNotes(messages, notes) {
  if (!Array.isArray(messages) || !notes?.length) return messages;
  const next = messages.reduce((m, x) => Math.max(m, x.n), 0) + 1;
  return [...messages, ...notes.map((x, i) => ({ ...x, n: next + i }))];
}

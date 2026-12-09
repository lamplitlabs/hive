// The access card (crates/hive-hub/src/chat.rs, POST chat/<id>/access): a
// session's agent asks the owner for a place macOS keeps from it, or for
// 1Password, and the owner answers one of five ways. Pure: the mock's
// server (mock/server.mjs) keeps the state and calls these; access.test.mjs
// drives the route.
//
//   MOCK_ACCESS=blocked   "I switched it on" always finds the place still
//                         refused, so the card's "macOS still refuses it"
//                         face can be looked at.
//   MOCK_ACCESS=unopened  "Open macOS settings" answers `opened: false`
//                         (System Settings did not open), so the card's
//                         "open it yourself" words can be looked at.
//   MOCK_COMPUTER=remote  the console as the team's address serves it: the
//                         card is whole and `local_only`, and the route
//                         answers 403.

/** The hub's limits for a handed-over file: those of an attachment. */
export const ACCESS_FILE_LIMIT = 8 * 1024 * 1024;
export const ACCESS_FILES_MAX = 12;

const FOLDER = ["files", "open", "check", "deny"];
const ONE_PASSWORD = ["allow", "deny"];

/**
 * The card as the team's address sends it: whole (the session's steps name
 * the same path) and marked `local_only`, so it shows no buttons.
 */
export function remoteAccess(pending) {
  if (!pending || pending.kind !== "access") return pending;
  return { ...pending, local_only: true };
}

/** The name an upload is kept under: numbered when it is taken, as the hub does. */
export function keptName(taken, name) {
  const base = String(name).split(/[\\/]/).pop() || "file";
  if (!taken.includes(base)) return base;
  const dot = base.lastIndexOf(".");
  const [stem, ext] = dot > 0 ? [base.slice(0, dot), base.slice(dot)] : [base, ""];
  for (let n = 2; ; n++) {
    const next = stem + "-" + n + ext;
    if (!taken.includes(next)) return next;
  }
}

const refuse = (status, error, why, fix) => ({ refuse: { status, error, why, fix } });

/**
 * One POST chat/<id>/access. `pending` is what waits in the session now,
 * `body` the request's { id, decision, files?, reason? }, `memo` what this
 * mock run remembers of the session ({ opened, uploads }), which `open`
 * changes. Answers one of:
 *   { refuse: { status, error, why, fix } }
 *   { keep: { opened } | { granted: false } }      the card stays
 *   { answered: { decision, how, files?, reason }, also?: { granted: true } }
 */
export function answerAccess(pending, body, memo, { blocked = false, unopened = false } = {}) {
  // The hub's order (chat.rs chat_access, then conversation.rs
  // Manager::access): the team's address first, then the body's shape,
  // then the card that waits, then whether the answer fits it.
  if (pending?.kind === "access" && pending.local_only)
    return refuse(403, "This is answered on the Mac that runs Hive", "It opens that Mac's files or its 1Password to an agent, so the team front does not answer it.", "Open the console on 127.0.0.1 on that Mac.");
  const decision = typeof body?.decision === "string" ? body.decision.trim() : "";
  if (!decision)
    return refuse(400, "Missing decision", "The request needs a decision.", "Send files, open, check, allow or deny.");
  const raw = String(body.id ?? "").trim();
  const card = Number.parseInt(raw, 10);
  if (!(card >= 0 && String(card) === raw))
    return refuse(400, "Invalid id", "id is the number of the access card the answer is for.", "Send the id of the card that is waiting.");
  if (body.files != null && !(Array.isArray(body.files) && body.files.every((f) => typeof f === "string")))
    return refuse(400, "Invalid files", "files is a list of the names the uploads were kept under.", "Upload each file with POST /api/v1/chat/ID/upload, then send the names it answered.");
  if (!pending || pending.kind !== "access")
    return refuse(409, "No access card waits in this session", "The agent is not asking for access now: the card was answered, or its turn was stopped.", "Refresh the page.");
  if (card !== pending.id)
    return refuse(409, "That card was already answered", "Another card waits in this session now.", "Refresh the page, read the card that shows, then answer it.");
  const onePassword = pending.what === "1password";
  if (!(onePassword ? ONE_PASSWORD : FOLDER).includes(decision))
    return refuse(
      400,
      "Invalid decision: " + JSON.stringify(decision),
      onePassword ? "a 1Password card takes allow or deny." : "a folder card takes files, open, check or deny.",
      "send one of those.",
    );
  if (decision === "files") {
    const files = body.files ?? [];
    if (!files.length || files.length > ACCESS_FILES_MAX)
      return refuse(400, "Invalid files: " + files.length + " named", "one card hands over 1 to " + ACCESS_FILES_MAX + " files.", "pick fewer files, or open the folder instead.");
    const missing = files.find((f) => !(memo.uploads ?? []).includes(f));
    if (missing !== undefined)
      return refuse(400, "Invalid files: no file named " + JSON.stringify(missing) + " in this session", "a file is handed over after it was uploaded.", "upload it first, then name it.");
    // Named twice, handed over once.
    return { answered: { decision: "allow", how: "files", files: new Set(files).size, reason: "" } };
  }
  if (decision === "open") {
    // The owner may flip the switch by hand when System Settings did not
    // open, so "I switched it on" finds the place readable either way.
    memo.opened = true;
    return { keep: { opened: !unopened } };
  }
  if (decision === "check") {
    // The mock's macOS: the place can be read once the settings were opened.
    if (!memo.opened || blocked) return { keep: { granted: false } };
    return { answered: { decision: "allow", how: "folder", reason: "" }, also: { granted: true } };
  }
  if (decision === "allow") return { answered: { decision: "allow", how: "session", reason: "" } };
  // The owner's reason on one line, as the hub passes it on.
  return { answered: { decision: "deny", how: "", reason: String(body.reason ?? "").split(/\s+/).filter(Boolean).join(" ") } };
}

/** What `chatDecided` keeps of an answered access card: the transcript row's content and extra. */
export function accessDecided(pending, answered, at) {
  return {
    id: pending.id,
    tool: "access",
    summary: pending.what === "1password" ? "1Password" : pending.path || pending.label || "",
    decision: answered.decision,
    reason: answered.reason,
    at,
    row: { tool: "access", what: pending.what, ...answered },
  };
}

// In-memory files for reusable Work sessions only. Neither upload bytes nor
// generated HTML belong in the session JSON. No file is read as instructions.
import { keptName } from "./access.mjs";
import { messageSession } from "./work.mjs";

const uploads = new WeakMap();

export function keepAgentUpload(session, requested, bytes) {
  const files = uploads.get(session) ?? new Map();
  const name = keptName([...files.keys()], requested);
  const attachment = { name, size: bytes.length, path: `${session.conversation.cwd}/.hive/attachments/${name}` };
  files.set(name, { bytes, attachment });
  uploads.set(session, files);
  return attachment;
}

export function agentUpload(session, name) {
  return uploads.get(session)?.get(name)?.bytes;
}

export function agentMessage(session, { text, attachments = [] }, at) {
  const files = uploads.get(session);
  if (!Array.isArray(attachments) || attachments.some((name) => !files?.has(name)))
    return [400, "Unknown attachment", "Use the names of files uploaded to this session.", "Upload the file first."];
  const sent = attachments.map((name) => files.get(name).attachment);
  const result = messageSession(session, text, at, sent);
  if (sent.length) {
    const size = Buffer.byteLength(agentPage(session));
    // A second drop must refresh even when it lands in the same second.
    const previous = session.artifacts[0]?.modified;
    const modified = new Date(Math.max(Date.parse(at), previous ? Date.parse(previous) + 1 : 0)).toISOString();
    session.artifacts = [{ name: "app.html", size, modified }];
    session.live.version++;
  }
  return result;
}

// Only exercise the artifact lifecycle: echo the goal and sent file names as
// escaped text, without interpreting the goal or reading the file contents.
export function agentPage(session) {
  const names = session.messages.flatMap((m) => (m.extra?.attachments ?? []).map((a) => a.name));
  const text = [session.messages[0].content, ...names].join("\n");
  const escaped = text.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;");
  return `<!doctype html><meta charset="utf-8"><title>Test data</title><pre>Test data\n${escaped}</pre>`;
}

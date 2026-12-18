import type { Artifact, Draft, Report, Summary } from "./types";

export type Entry = Summary | Report;
export type Kind = Entry["kind"];
export const names = { tracker: "Job tracker", checklist: "Checklist", app: "App", report: "Report" };
export const filters = { all: "All", tracker: "Trackers", checklist: "Checklists", app: "Apps", report: "Reports" };

export function entryKey(entry: Entry) {
  if (entry.kind !== "report") return entry.id;
  return entry.schedule ? `${entry.schedule}:${entry.project}` : `${entry.source}:${entry.id}`;
}

export function seriesPath(id: string, offset = 0) {
  const parts = /^(schedule:[^:]+):(.+)$/.exec(id);
  if (!parts) return null;
  return `artifact-reports?schedule=${encodeURIComponent(parts[1])}&project=${encodeURIComponent(parts[2])}&limit=40&offset=${offset}`;
}

export function artifactLink(key: string) {
  return `/artifacts/?id=${encodeURIComponent(key)}`;
}

export function caption(entry: Entry | Artifact) {
  if (entry.kind === "report" && entry.schedule) return `${entry.project} · Scheduled report`;
  if (entry.kind === "report") return [entry.project, entry.source === "chat" ? "Session report" : "Job report"].filter(Boolean).join(" · ");
  if (entry.kind === "app") return "Interactive app";
  const total = "total" in entry ? entry.total : entry.items.length;
  if (entry.kind === "checklist") {
    const done = "count" in entry ? entry.count : entry.items.filter(i => i.done).length;
    return total ? `${done} of ${total} done` : "No steps yet";
  }
  const fresh = "count" in entry ? entry.count : entry.items.filter(i => i.status === "new").length;
  return total ? `${fresh} new · ${total} ${total === 1 ? "job" : "jobs"}` : "No jobs yet";
}

export function automationRequest({ id, title, kind }: Artifact) {
  const ask = kind === "tracker"
    ? "Every day at 9 am, look for jobs matching my preferences. Ask me for those preferences first. Add new matches with their links, skip duplicates and keep my statuses and notes."
    : kind === "checklist" ? "Help me keep the steps up to date. Preserve what I’ve checked off." : "Help me improve this app. Keep its source files and local assets.";
  return `Use the artifact tool to read and update “${title}” (id: ${id}). ${ask}`;
}

export function draftOf({ title, kind, items, html, files }: Artifact): Draft {
  return { title, kind, items, html, ...(files && { files }) };
}

// Use the same opaque-origin sandbox in the hub and in exported HTML.
// The preview runs inline code only. No access to Hive, popups or form posts.
export function preview(html: string) {
  return `<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; font-src data:; base-uri 'none'; form-action 'none'"><meta name="referrer" content="no-referrer">${html}`;
}

export function standalone(html: string) {
  const src = preview(html).replaceAll("&", "&amp;").replaceAll('"', "&quot;").replaceAll("<", "&lt;");
  return `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Hive demo</title><style>body{margin:0}iframe{display:block;width:100%;height:100dvh;border:0}</style><iframe title="Demo" sandbox="allow-scripts" srcdoc="${src}"></iframe>`;
}

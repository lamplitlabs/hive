// The report pages finished sessions, jobs and schedules leave, as the
// Reports page lists them. No runtime imports: node --test loads this file.

export type Report = {
  kind: "report";
  id: string;
  title: string;
  updated_at: string;
  source: "chat" | "jobs";
  project: string;
  schedule?: string;
};
export type ReportPage = { reports: Report[]; more: boolean };

// A scheduled report is one entry whatever its run; the others are their own.
export function reportKey(r: Report): string {
  return r.schedule ? `${r.schedule}:${r.project}` : `${r.source}:${r.id}`;
}

// The keys above, told from an artifact's id: reports were once listed under
// Artifacts, so links copied then still say /artifacts/?id=KEY.
export function isReportKey(id: string): boolean {
  return /^(jobs|chat|schedule):.+/.test(id);
}

export function seriesPath(id: string, offset = 0): string | null {
  const parts = /^(schedule:[^:]+):(.+)$/.exec(id);
  if (!parts) return null;
  return `artifact-reports?schedule=${encodeURIComponent(parts[1])}&project=${encodeURIComponent(parts[2])}&limit=40&offset=${offset}`;
}

export function reportPagesPath({ project = "", q = "", offset = 0, limit = 40 }: { project?: string; q?: string; offset?: number; limit?: number }): string {
  return `artifact-reports?offset=${offset}&limit=${limit}&q=${encodeURIComponent(q)}` + (project ? `&project=${encodeURIComponent(project)}` : "");
}

export function reportLink(key: string, project = ""): string {
  return "/reports/?view=pages" + (project ? `&project=${encodeURIComponent(project)}` : "") + (key ? `&id=${encodeURIComponent(key)}` : "");
}

export function reportCaption(r: Report): string {
  const kind = r.schedule ? "Scheduled report" : r.source === "chat" ? "Session report" : "Job report";
  return [r.project, kind].filter(Boolean).join(" · ");
}

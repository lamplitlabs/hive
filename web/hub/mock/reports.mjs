// The mock /api/v1/reports: the done tasks of mock/api/reports.json, newest
// first, filtered by project and paged by limit and a before cursor the way hive-hub's
// reports.rs answers (unknown project 404, a bad limit 400, at most 200).
export function createReportsMock(fixture, projects = []) {
  const reports = [...(fixture.reports || [])].sort((a, b) => (a.done_at === b.done_at ? (a.id < b.id ? 1 : a.id > b.id ? -1 : 0) : String(a.done_at) < String(b.done_at) ? 1 : -1));
  const known = new Set(projects.length ? projects : reports.map((r) => r.project));
  return {
    read(q) {
      const project = q.get("project") || "";
      if (project && !known.has(project)) return { status: 404, body: { error: "no such project", why: project + " is not registered in the mock store", fix: "Choose a registered project." } };
      const raw = q.get("limit");
      let limit = 50;
      if (raw !== null && raw !== "") {
        if (!/^\d+$/.test(raw) || Number(raw) <= 0 || Number(raw) > 200) return { status: 400, body: { error: "invalid limit", why: "limit must be a whole number from 1 to 200", fix: "Use limit=200 or less." } };
        limit = Number(raw);
      }
      const scoped = reports.filter((r) => !project || r.project === project);
      // `before` is the `<done_at>|<id>` of the last task of the page above,
      // as reports.rs pages (TASK-207); a malformed cursor is a 400.
      const before = q.get("before") || "";
      let rest = scoped;
      if (before) {
        const cut = before.lastIndexOf("|");
        if (cut <= 0 || cut === before.length - 1) return { status: 400, body: { error: "invalid before", why: "before must be <done_at>|<task id> from scope.next_before", fix: "Use the next_before of the page above." } };
        const at = before.slice(0, cut);
        const id = before.slice(cut + 1);
        rest = scoped.filter((r) => String(r.done_at) < at || (String(r.done_at) === at && r.id < id));
      }
      const page = rest.slice(0, limit);
      const has_more = rest.length > limit;
      const last = page[page.length - 1];
      const next_before = has_more && last ? last.done_at + "|" + last.id : null;
      return { status: 200, body: { scope: { project, limit, total: scoped.length, has_more, next_before }, reports: page } };
    },
  };
}

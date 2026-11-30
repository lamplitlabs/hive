// The mock's Experiments so far (TASK-207): the hub sends the newest page of
// evolution_archive rows (at DESC, id DESC, 30 a page) with the counts of
// every row, and projects/<slug>/evolution/archive?before=<at>|<id> serves
// the older pages, the way crates/hive-hub/src/evolution.rs answers.
export const ARCHIVE_PAGE = 30;

const isBaseline = (r) => r.hypothesis === "baseline";
const newestFirst = (a, b) => (a.at === b.at ? (a.id < b.id ? 1 : a.id > b.id ? -1 : 0) : a.at < b.at ? 1 : -1);

export function archivePage(all, before = "", limit = ARCHIVE_PAGE) {
  let rows = [...all].sort(newestFirst);
  if (before) {
    const cut = before.lastIndexOf("|");
    if (cut <= 0 || cut === before.length - 1) return null;
    const at = before.slice(0, cut);
    const id = before.slice(cut + 1);
    rows = rows.filter((r) => r.at < at || (r.at === at && r.id < id));
  }
  const page = rows.slice(0, limit);
  const last = page[page.length - 1];
  return { rows: page, next_before: rows.length > limit && last ? last.at + "|" + last.id : null };
}

// The archive block of the evolution payload: the first page, its cursor
// and the counts of every row.
export function archiveView(archive = {}) {
  const all = archive.rows || [];
  const { rows, next_before } = archivePage(all);
  const baseline = [...all].sort(newestFirst).find(isBaseline) || null;
  const out = { ...archive, rows, total: all.length, baselines: all.filter(isBaseline).length, kept: all.filter((r) => !isBaseline(r) && (r.kept === 1 || r.kept === true)).length, baseline };
  if (next_before) out.next_before = next_before;
  return out;
}

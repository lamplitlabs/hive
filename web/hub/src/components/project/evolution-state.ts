// The Experiments so far panel's pure logic (TASK-207): the hub sends the
// newest page of archive rows plus the counts of every row, and the panel
// reads older pages from evolution/archive. No React and no "@/" imports,
// so node --test covers it (evolution-state.test.mjs).

import { isBaselineRow, type Evolution, type EvolutionArchiveRow } from "../../lib/api";
import { plural } from "../../lib/format";

const kept = (r: EvolutionArchiveRow) => r.kept === 1 || r.kept === true;
const score = (n: number) => (Number.isFinite(n) ? n.toFixed(3).replace(/\.?0+$/, "") : "—");

// The tallies above the table: from the hub's counts of every row when it
// sends them, else (an older hub, which sent every row) from the rows.
export function archiveTally(archive: Evolution["archive"] | undefined): { experiments: number; kept: number; baseline: EvolutionArchiveRow | null; line: string } {
  const rows = archive?.rows ?? [];
  const cycles = rows.filter((r) => !isBaselineRow(r));
  const experiments = archive?.total !== undefined ? archive.total - (archive.baselines ?? 0) : cycles.length;
  const keptN = archive?.kept !== undefined ? archive.kept : cycles.filter(kept).length;
  const baseline = archive?.baseline !== undefined ? archive.baseline : (rows.find(isBaselineRow) ?? null);
  const line = plural(experiments, "experiment") + (experiments ? ", " + keptN + " kept" : "") + (baseline ? ", starting score " + score(baseline.variant_score) : "");
  return { experiments, kept: keptN, baseline, line };
}

// The rows on screen: the payload's newest page, then every older page read
// so far, without a row twice (a new experiment shifts the pages under a
// cursor, never the cursor itself).
export function archiveRows(first: readonly EvolutionArchiveRow[], older: readonly EvolutionArchiveRow[]): EvolutionArchiveRow[] {
  const seen = new Set<string>();
  const out: EvolutionArchiveRow[] = [];
  for (const r of [...first, ...older]) {
    if (seen.has(r.id)) continue;
    seen.add(r.id);
    out.push(r);
  }
  return out;
}

// The older page's path: the project's evolution/archive with the cursor.
export function archivePagePath(slug: string, before: string): string {
  return "projects/" + encodeURIComponent(slug) + "/evolution/archive?before=" + encodeURIComponent(before);
}

// What the line under the table says: how many rows show of how many.
export function archiveShown(shown: number, total: number | undefined): string {
  if (total === undefined || shown >= total) return "";
  return shown + " of " + total + " shown, newest first.";
}

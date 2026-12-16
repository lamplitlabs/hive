import type { MachineResources, SweepNote } from "../../lib/api";
import { plural, sizeText } from "../../lib/format";

function free(mb: number | null) {
  if (mb == null || mb < 0) return "";
  return mb < 1024 ? `${mb} MiB free` : `${(mb / 1024).toFixed(1)} GiB free`;
}

// The runner knows the configured disk floor and OS memory pressure. Don't
// invent a second set of thresholds or treat a missing reading as zero.
export function resourceWarnings(data?: MachineResources) {
  const warnings: { label: "Storage low" | "Memory low"; value: string }[] = [];
  if (data?.storage_low) warnings.push({ label: "Storage low", value: free(data.storage_free_mb) });
  if (data?.memory_low) warnings.push({ label: "Memory low", value: free(data.memory_free_mb) });
  return warnings;
}

export function sweepSummary(note: SweepNote): string {
  const removed = Object.values(note.removed).reduce((n, count) => n + count, 0);
  const result = removed || note.bytes
    ? `Removed ${plural(removed, "item")}. Freed ${sizeText(note.bytes)}.`
    : note.errors ? "No files removed." : "Nothing to sweep.";
  return note.errors ? `${result} ${plural(note.errors, "error")} during cleanup.` : result;
}

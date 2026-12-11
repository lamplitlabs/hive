// What a diverged default branch costs, for a project's card (TASK-258).
// The hub sends the line `hive status` prints - "proj: 2 finished jobs
// cannot be delivered until main follows origin/main" - or null; the card
// already names the project, so the slug goes and the rest reads as a
// sentence: "2 finished jobs cannot be delivered until main follows
// origin/main." Empty when nothing waits on it.
export function divergedLine(p: { slug: string; diverged?: string | null }): string {
  const line = (p.diverged ?? "").trim();
  if (!line) return "";
  const prefix = p.slug + ": ";
  const rest = line.startsWith(prefix) ? line.slice(prefix.length) : line;
  const said = rest.replace(/\s+/g, " ");
  return said.charAt(0).toLocaleUpperCase("en-US") + said.slice(1) + (/[.!?]$/.test(said) ? "" : ".");
}

// Pure helpers for the Connections page (spec "Connections"): a tool's
// state as an icon + word, its tool count, where a skill applies and when
// it was last used. No React and no "@/" imports so node --test can load
// it straight.

// A sign-in the provider refused to renew, or that ran out and cannot be
// renewed: only signing in again helps. An older hub sends no `state`, so
// nothing reads as expired there.
export function signInExpired(c: { auth?: string | null; sign_in?: { state?: string | null } | null }): boolean {
  return c.auth === "oauth" && c.sign_in?.state === "expired";
}

export type ConnectionKind = "connected" | "sign_in" | "failed" | "unchecked" | "off";

// What a tool card says about a connection, as the StatusBadge wants it:
// `status` is a word statusKind maps (connected → done, waiting → waits
// on you in marigold, neutral → grey Off, failed, pending → queued "not
// checked yet") and `label` the words beside the icon.
export function connectionState(c: { status?: string | null; auth?: string | null; last_check_at?: string | null; last_check_ok?: boolean | null; last_check_note?: string | null; sign_in?: { signed_in?: boolean | null; note?: string | null; state?: string | null; why?: string | null } | null }): { kind: ConnectionKind; status: string; label: string; detail: string } {
  const detail = ((c.last_check_note || "").split("\n")[0] ?? "").trim();
  if ((c.status || "").toLowerCase() === "disabled") return { kind: "off", status: "neutral", label: "Off", detail };
  // Before the last check: a check that passed last week says nothing about a sign-in that has expired since.
  if (signInExpired(c)) return { kind: "sign_in", status: "waiting", label: "Sign-in expired", detail: (c.sign_in?.why || "").trim() };
  if (c.auth === "oauth" && c.sign_in && c.sign_in.signed_in === false) return { kind: "sign_in", status: "waiting", label: "Needs sign-in", detail: c.sign_in.note || detail };
  if (c.last_check_ok === false) {
    if (c.auth === "oauth" && /hive mcp login|sign in|signed in|unauthori[sz]ed|401/i.test(detail)) return { kind: "sign_in", status: "waiting", label: "Needs sign-in", detail };
    return { kind: "failed", status: "failed", label: "Failed", detail };
  }
  if (c.last_check_ok === true) return { kind: "connected", status: "connected", label: "Connected", detail };
  return { kind: "unchecked", status: "pending", label: "Not checked yet", detail };
}

// How many tools the last check found ("name 1.2: 12 tools: a, b"); null
// when the note does not say.
export function toolCount(note: string | null | undefined): number | null {
  const m = /\b(\d+)\s+tools?\b/i.exec(note || "");
  if (m) return Number(m[1]);
  const list = /\btools?:\s*([^]+)$/.exec(note || "");
  if (!list) return null;
  return list[1].split(",").map((s) => s.trim()).filter(Boolean).length;
}

// "12 tools", "1 tool", or "" when the count is unknown.
export function toolCountText(note: string | null | undefined): string {
  const n = toolCount(note);
  if (n === null) return "";
  return n + (n === 1 ? " tool" : " tools");
}

// The projects a connection or skill serves: [] is every project ("" or
// "*"); a comma-separated list is the named ones.
export function servesProjects(project: string | null | undefined): string[] {
  const p = (project || "").trim();
  if (!p || p === "*") return [];
  return p
    .split(",")
    .map((s) => s.trim())
    .filter(Boolean);
}

// When a skill was last used, in words: skills carry a use count and an
// updated_at, not a last-used time, so "Used 3 times" with the update time
// is the closest truth. `uses` 0 is "Not used yet".
export function skillUseText(k: { uses?: number | null }): string {
  const n = k.uses ?? 0;
  if (!n) return "Not used yet";
  if (n === 1) return "Used once";
  return "Used " + n + " times";
}

// ----- skills: who can use one, and where it comes from ----------------------

// A skill as these helpers read it. `project` "" is shared with every
// project. `origin` "repo:<path>" means a SKILL.md in the repository of
// `project` keeps the skill: agents of every project can use it, and
// `project` then says where it comes from, not who may use it. A skill
// added by hand for one project (`origin` "") stays that project's only.
export interface SkillRow {
  project: string;
  origin?: string | null;
  created_by?: string | null;
}

const REPO_ORIGIN = "repo:";

// The SKILL.md a repository keeps the skill in; "" for one added by hand.
// The same rule as lib/api's skillRepoPath, written here so this file loads
// with no import (the test holds the two together).
export function skillFile(k: Pick<SkillRow, "origin">): string {
  return k.origin?.startsWith(REPO_ORIGIN) ? k.origin.slice(REPO_ORIGIN.length) : "";
}

// Who can use a skill and where it comes from. `serves` is the project
// whose agents can use it, "" for every project; `home` is the project
// whose repository keeps it and `path` its file there, both "" for a skill
// added by hand.
export interface SkillReach {
  serves: string;
  home: string;
  path: string;
}

export function skillReach(k: SkillRow): SkillReach {
  const path = skillFile(k);
  return path ? { serves: "", home: k.project || "", path } : { serves: k.project || "", home: "", path: "" };
}

// Who can use it, as a label of its own: "All projects" or "Only demo-app".
export function skillServesTitle(k: SkillRow): string {
  const { serves } = skillReach(k);
  return serves ? "Only " + serves : "All projects";
}

// The same inside a sentence: "Agents of all projects …", "Agents of demo-app …".
export function skillAudience(k: SkillRow): string {
  return skillReach(k).serves || "all projects";
}

// Who keeps the skill: the repository of its project, or whoever added it.
// "" when nothing is known.
export function skillKeptBy(k: SkillRow): string {
  const { home, path } = skillReach(k);
  if (path) return home ? "Kept by " + home + "'s repository" : "Kept by the repository";
  const by = k.created_by === "human" || k.created_by === "owner" ? "you" : k.created_by || "";
  return by ? "Added by " + by : "";
}

// The same with the file named, for a tooltip.
export function skillKeptByTitle(k: SkillRow): string {
  const path = skillFile(k);
  const by = skillKeptBy(k);
  return path ? by + ": " + path : by;
}

// The words in front of the time a skill last changed, in the open skill:
// "Kept by demo-app's repository, updated " + the time.
export function skillUpdatedLead(k: SkillRow): string {
  const by = skillKeptBy(k);
  return by ? by + ", updated " : "Updated ";
}

// The second thing a card says about a skill a repository keeps: where it
// comes from, as a word and the project ("from" demo-app), with the file
// in the tooltip.
export interface SkillOrigin {
  lead: string;
  project: string;
  title: string;
}

// null for a skill added by hand, which says who can use it and nothing more.
export function skillFrom(k: SkillRow): SkillOrigin | null {
  const { home, path } = skillReach(k);
  if (!path || !home) return null;
  return { lead: "from", project: home, title: skillKeptByTitle(k) };
}

// What the open skill says under its text when a repository keeps it: the
// file (the page sets it in code type), then where to edit it, who can use
// it and what turning it off does. null for a skill added by hand.
export function skillFileNote(k: SkillRow): { before: string; path: string; after: string } | null {
  const { home, path } = skillReach(k);
  if (!path) return null;
  const whose = home ? home + "'s" : "the project's";
  return {
    before: " The text lives in ",
    path,
    after:
      " on " +
      whose +
      " default branch: edit it there and commit; Hive loads the new text by itself. Agents of every project can use it; in another project they apply it with that project's own paths, commands and settings. Turning it off here turns it off for every project, until the next commit that changes " +
      whose +
      " skill folders or Hive file; to drop it, delete the folder.",
  };
}

// The skills in the order the page lists them, which is the order the hub
// sends them in. With no project picked: the shared ones, then each
// project's by name. With one picked: the shared ones, then its own, then
// the ones other projects' repositories keep, by project then name.
export function skillsInView<T extends { project: string; name: string }>(rows: T[], project: string): T[] {
  const rank = (r: T) => (r.project === "" ? 0 : !project || r.project === project ? 1 : 2);
  return [...rows].sort((a, b) => rank(a) - rank(b) || a.project.localeCompare(b.project) || a.name.localeCompare(b.name));
}

// The sentence after the count in the Skills section's heading: what
// agents do with a skill, or, once a project is picked, what the list
// holds. "The ones every project can use" are the shared ones and the ones
// a repository keeps, the two kinds whose cards say "All projects". One
// short sentence: the heading holds it on one line beside the count.
export function skillsViewNote(project: string): string {
  return project ? " Showing " + project + "'s own and the ones every project can use." : " Agents read one before work it covers.";
}

// The suggestions row shows each tool once, even when several projects
// want it; the first project's reason stays and the others are counted.
export function dedupeSuggestions<T extends { name: string; project: string }>(rows: T[]): (T & { also: string[] })[] {
  const seen = new Map<string, T & { also: string[] }>();
  for (const r of rows) {
    const key = r.name.toLowerCase();
    const have = seen.get(key);
    if (have) {
      if (r.project && !have.also.includes(r.project) && r.project !== have.project) have.also.push(r.project);
    } else seen.set(key, { ...r, also: [] });
  }
  return [...seen.values()];
}

// Suggestions already connected (a server of the same name, in the same
// project or shared) are not suggested again.
export function unconnectedSuggestions<T extends { name: string; project: string }>(rows: T[], servers: { name: string; project: string }[]): T[] {
  const have = new Set(servers.map((s) => s.name.toLowerCase() + "\u0000" + (s.project || "")));
  const shared = new Set(servers.filter((s) => !s.project).map((s) => s.name.toLowerCase()));
  return rows.filter((r) => !shared.has(r.name.toLowerCase()) && !have.has(r.name.toLowerCase() + "\u0000" + (r.project || "")));
}

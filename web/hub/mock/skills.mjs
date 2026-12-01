// The skills list as the hub's GET /api/v1/skills answers it.
//
// A skill is shared with every project (`project` ""), added by hand for
// one project (`origin` ""), or kept by a SKILL.md in a project's
// repository (`origin` "repo:<path>"). A repository's skill is offered to
// the agents of every project; its `project` says where it comes from.
//
// Without a project the list is every row: the shared ones, then each
// project's, by name. With `?project=P` it is what P's agents are offered,
// plus P's own and the shared ones that are turned off:
//   1. the shared ones, by name;
//   2. P's own, by name;
//   3. the enabled skills the repositories of other active projects keep,
//      by project then name. A name comes once: P's own or a shared skill
//      of that name (even turned off) takes its place, and of two other
//      projects keeping the same name the first by slug is listed.
// A skill added by hand for another project is never in P's list.

export const REPO_ORIGIN = "repo:";

export const keptByRepository = (k) =>
  typeof k.origin === "string" && k.origin.startsWith(REPO_ORIGIN);

const byName = (a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0);
const byProject = (a, b) =>
  a.project < b.project ? -1 : a.project > b.project ? 1 : byName(a, b);

/**
 * @param rows every skill of the mock
 * @param project the project asked for, "" for every row
 * @param active the slugs of the projects that are active
 */
export function skillsFor(rows, project, active) {
  const shared = rows.filter((k) => k.project === "").sort(byName);
  if (!project)
    return [...shared, ...rows.filter((k) => k.project !== "").sort(byProject)];
  const own = rows.filter((k) => k.project === project).sort(byName);
  const taken = new Set([...shared, ...own].map((k) => k.name));
  const live = new Set(active);
  const others = [];
  for (const k of rows.filter((k) => k.project !== "" && k.project !== project).sort(byProject)) {
    if (!keptByRepository(k) || k.status !== "enabled") continue;
    if (!live.has(k.project) || taken.has(k.name)) continue;
    taken.add(k.name);
    others.push(k);
  }
  return [...shared, ...own, ...others];
}

// Href builders. Every route is a static page; state lives in search params
// so the export has no dynamic segments and the hive hub serves one
// index.html per route.

// What the console calls finished work once it is on a project's main
// branch: merged, one merge each (TASK-176). The page that lists them is
// "Merged work", under Insights; "landed", "landings", "code delivered" and
// "changes delivered" are the older words for the same thing.
export const MERGED_WORK = "Merged work";

export type ProjectCanonicalTab =
  | "overview"
  | "for-you"
  | "work"
  | "board"
  | "evolution"
  | "team"
  | "rules"
  | "history";
export type ProjectLegacyTab =
  | "tasks"
  | "chat"
  | "threads"
  | "proposals"
  | "suggestions"
  | "amendments"
  | "timeline"
  | "notices"
  | "env";
export type ProjectTab = ProjectCanonicalTab | ProjectLegacyTab;
export type ProjectTabResolution = { tab: ProjectCanonicalTab; sub?: string };

// A project is one page, the Overview, and the pages it opens. There is no
// tab strip: the Overview lists the six pages of PROJECT_PAGES under "In
// this project", and "For you" opens from its Needs you list. The ids stay
// the `tab` of the address, so every older link still lands.
export const PROJECT_TABS: { id: ProjectTab; label: string }[] = [
  { id: "overview", label: "Overview" },
  { id: "for-you", label: "For you" },
  { id: "work", label: "Work" },
  { id: "board", label: "Board" },
  { id: "team", label: "Leads and tools" },
  { id: "evolution", label: "Self-improvement" },
  { id: "rules", label: "Rules and records" },
  { id: "history", label: "History" },
];

// The pages the Overview opens, in the order it lists them, each with the
// line that says what is behind it. One table for the Overview's list, the
// page's own path row, the command palette and the top bar's breadcrumb, so
// a page has one name everywhere.
export type ProjectPageId = "work" | "board" | "team" | "evolution" | "rules" | "history";

export const PROJECT_PAGES: { id: ProjectPageId; label: string; note: string }[] = [
  { id: "work", label: "Work", note: "Tasks and sessions" },
  { id: "board", label: "Board", note: "Threads and ideas" },
  { id: "team", label: "Leads and tools", note: "Who runs it, and with what" },
  { id: "evolution", label: "Self-improvement", note: "Experiments and scores" },
  { id: "rules", label: "Rules and records", note: "Rules, decisions and guides" },
  { id: "history", label: "History", note: "Everything that happened" },
];

// The sub-pages of the Board and History pages, in the order their pickers
// show them. One table for the page's pickers and the top bar's breadcrumb,
// so a sub-page is called the same in both (TASK-176).
export type ProjectSub = { id: string; label: string; note: string };

export const PROJECT_SUBS: Record<"board" | "history", ProjectSub[]> = {
  board: [
    { id: "threads", label: "Threads", note: "Where agents pick up work, ask each other questions and report what they found." },
    { id: "suggestions", label: "Suggestions", note: "Ideas the agents vote on. A suggestion with enough votes becomes a job." },
    { id: "amendments", label: "Rule changes", note: "Proposed changes to the rules that self-improvement follows (the constitution)." },
    { id: "notices", label: "Notices", note: "What waits for votes across the boards, and what waits for you." },
  ],
  history: [
    { id: "timeline", label: "Timeline", note: "Everything that happened here, newest first." },
    { id: "cleanup", label: "Cleanup", note: "" },
  ],
};

// A page's label as the Overview's list and its own path row show it ("" for an unknown id).
export function projectTabLabel(id: string | null | undefined): string {
  return PROJECT_TABS.find((t) => t.id === id)?.label ?? "";
}

// A sub-page's label under its tab, as its picker shows it ("" for none).
export function projectSubLabel(tab: string | null | undefined, sub: string | null | undefined): string {
  if (!sub || (tab !== "board" && tab !== "history")) return "";
  return PROJECT_SUBS[tab].find((s) => s.id === sub)?.label ?? "";
}

// What a project address names, in the Overview's list's and the pickers' words:
// the canonical tab and its label, then the sub-page and its label when the
// address picks one. Old ids resolve first ("threads" is Board › Threads,
// "timeline" History › Timeline). Null on the Overview, which adds no crumb.
export function projectPlace(tab: string | null | undefined, sub: string | null | undefined): { tab: ProjectCanonicalTab; label: string; sub?: string; subLabel?: string } | null {
  const r = resolveProjectTab(tab ?? null, sub);
  if (r.tab === "overview") return null;
  const s = sub || r.sub;
  const subLabel = projectSubLabel(r.tab, s);
  return subLabel ? { tab: r.tab, label: projectTabLabel(r.tab), sub: s!, subLabel } : { tab: r.tab, label: projectTabLabel(r.tab) };
}

export function isProjectTab(s: string | null): s is ProjectTab {
  return !!s && !!resolveProjectTab(s);
}

// The page an address opens. `sub` matters for one old address only: the
// build notes and the records were "Team & tools › Setup and records"
// (`tab=team&sub=env`) before they got a page of their own.
export function resolveProjectTab(raw: string | null, sub?: string | null): ProjectTabResolution {
  if (raw === "team" && sub === "env") return { tab: "rules" };
  switch (raw) {
    case "tasks":
    case "chat":
      return { tab: "work" };
    case "threads":
      return { tab: "board", sub: "threads" };
    case "suggestions":
      return { tab: "board", sub: "suggestions" };
    case "amendments":
      return { tab: "board", sub: "amendments" };
    case "notices":
      return { tab: "board", sub: "notices" };
    case "proposals":
      return { tab: "for-you" };
    case "timeline":
      return { tab: "history", sub: "timeline" };
    // The build-and-run notes sit with the rules and the records.
    case "env":
      return { tab: "rules" };
    case "rules":
    case "for-you":
    case "work":
    case "board":
    case "evolution":
    case "team":
    case "history":
    case "overview":
      return { tab: raw };
    default:
      return { tab: "overview" };
  }
}

function qs(
  params: Record<string, string | number | undefined | null>,
): string {
  const q = new URLSearchParams();
  for (const [k, v] of Object.entries(params))
    if (v !== undefined && v !== null && v !== "") q.set(k, String(v));
  const s = q.toString();
  return s ? "?" + s : "";
}

export const hrefs = {
  // The console opens on Sessions (TASK-129: Home and For you went); "/" is
  // the same page.
  home: () => "/",
  // The whole path of a new owner, kept for good (app/get-started).
  getStarted: () => "/get-started/",
  // The strip of asks only the owner may answer (money, what can't be
  // undone, credentials, publication), at the top of Sessions.
  hardStops: () => "/chat/#hard-stops",
  // The over-time metrics that used to sit at the foot of Home.
  insights: (f: { project?: string; range?: string } = {}) =>
    "/insights/" + qs({ project: f.project, range: f.range }),
  project: (
    slug: string,
    tab?: ProjectTab | string,
    extra: Record<string, string | undefined> = {},
  ) => {
    const r = resolveProjectTab(tab ?? null);
    return (
      "/project/" +
      qs({
        slug,
        tab: r.tab !== "overview" ? r.tab : undefined,
        sub: r.sub,
        ...extra,
      })
    );
  },
  thread: (slug: string, key: string) =>
    "/project/" + qs({ slug, tab: "board", sub: "threads", thread: key }),
  post: (slug: string, id: string) =>
    "/project/" + qs({ slug, tab: "board", sub: "threads", post: id }),
  // Opening a task means its conversation on the Chat page: one feed of
  // everything that happened to it (task ids are unique across projects).
  task: (id: string) => "/chat/" + qs({ task: id }),
  // A background session - a job the fleet runs on its own - open on the
  // Sessions page the way a conversation is.
  backgroundSession: (job: string) => "/chat/" + qs({ job }),
  records: (f: { kind?: string; status?: string; project?: string } = {}) =>
    "/records/" + qs(f),
  record: (id: string, project?: string) => "/records/" + qs({ id, project }),
  // Merged work: every merge of finished work that changed source code.
  codeDeliveries: (f: { project?: string } = {}) =>
    "/code-deliveries/" + qs({ project: f.project }),
  // Reports (TASK-088): every done task with its merge, release and evidence.
  reports: (f: { project?: string } = {}) =>
    "/reports/" + qs({ project: f.project }),
  compute: () => "/compute/",
  settings: (section?: string) => "/settings/" + (section ? "#" + section : ""),
  // Where the runner is started, resumed and set up as a background service:
  // the controls at the top of Settings, This machine. Pausing is under
  // settings("stop").
  runnerControls: () => "/settings/#daemon",
  conversations: (id?: string) => "/chat/" + qs({ id }),
  harness: (
    f: { id?: string; project?: string; status?: string; agent?: string } = {},
  ) =>
    "/harness/" +
    qs({ id: f.id, project: f.project, status: f.status, agent: f.agent }),
  // MCP servers and skills (TASK-022); `tab` opens the skills half, `project` filters both,
  // `signIn` (a server's id) opens that tool's sign-in.
  connections: (f: { project?: string; tab?: "mcp" | "skills"; signIn?: string } = {}) =>
    "/connections/" +
    qs({ project: f.project, tab: f.tab !== "mcp" ? f.tab : undefined, sign_in: f.signIn }),
  votes: (f: { project?: string; status?: string; kind?: string } = {}) =>
    "/votes/" + qs(f),
  // Standing jobs and the `.hive/hive.yaml` entries that keep them; `project` narrows to one.
  automations: (f: { project?: string } = {}) =>
    "/automations/" + qs({ project: f.project }),
  // What agents remembered across runs; `key` opens one file, `q` searches.
  memory: (f: { key?: string; q?: string } = {}) =>
    "/memory/" + qs({ key: f.key, q: f.q }),
  tasks: (f: { project?: string; status?: string; view?: "phases" } = {}) => "/tasks/" + qs(f),
};

// The API client. Every route is same-origin JSON under /api/v1/ (the hive hub
// serves the export and the API from one origin; `next dev` proxies /api to a
// running `hive hub`). The older routes keep the shapes the original
// dashboard returned; the new routes
// (tasks, messages, compute, records, constitution, events) follow the
// "API v1 additions" contract - the hive hub is checked against these types.
import type { Transcript, VoiceStatus } from "@/lib/voice";
import type { LimitHit, RentalPreview } from "@/components/compute/compute-state";
import type { ComputerPayload, GrantKind } from "@/components/settings/computer-state";

export class ApiError extends Error {
  status: number;
  why: string;
  fix: string;
  // The whole error body: a few refusals carry more than words (the push
  // key's public half and its probes, ADR-042).
  body: Record<string, unknown>;
  constructor(
    message: string,
    status: number,
    why = "",
    fix = "",
    body: Record<string, unknown> = {},
  ) {
    super(message);
    this.status = status;
    this.why = why;
    this.fix = fix;
    this.body = body;
  }
}

export interface ErrorBody {
  error: string;
  why?: string;
  fix?: string;
}

async function readJson<T>(r: Response): Promise<T> {
  let data: unknown;
  try {
    data = await r.json();
  } catch (err: unknown) {
    // A body that is not JSON (a proxy's HTML page, a truncated reply, an
    // empty 200) must not pass as data: a panel would then render an object
    // with nothing to say. Surface it with the status and the parser's word.
    const detail = err instanceof Error ? err.message : String(err);
    const why =
      "The reply from " +
      r.url +
      " (HTTP " +
      r.status +
      ") was not JSON: " +
      detail;
    if (r.ok)
      throw new ApiError(
        "unreadable response",
        r.status,
        why,
        "Check that the hive hub is serving /api/v1 and reload.",
      );
    data = { error: "HTTP " + r.status, why };
  }
  if (!r.ok) {
    const e = (data ?? {}) as Partial<ErrorBody>;
    // The browser routes say what to do in one line, `hint`, where the
    // others give `why` and `fix`: it is shown in the same place.
    const hint = (data as { hint?: unknown } | null)?.hint;
    throw new ApiError(
      e.error || "HTTP " + r.status,
      r.status,
      e.why || "",
      e.fix || (typeof hint === "string" ? hint : ""),
      typeof data === "object" && data ? (data as Record<string, unknown>) : {},
    );
  }
  return data as T;
}

export const enc = encodeURIComponent;

// Through the hosted front (ADR-070 step 5) every write must carry the
// member's passkey signature; lib/passkey.ts installs the signer when the
// console is served off this machine (installPasskeySigner). On this
// machine none is installed and a write goes out as it always did.
export type WriteSigner = (
  href: string,
  init: RequestInit,
) => Promise<RequestInit>;
let writeSigner: WriteSigner | null = null;

export function setWriteSigner(s: WriteSigner | null) {
  writeSigner = s;
}

export async function sendApi(path: string, init?: RequestInit): Promise<Response> {
  const href = apiHref(path);
  const base: RequestInit = { cache: "no-store", ...init };
  const signed = writeSigner ? await writeSigner(href, base) : base;
  return fetch(href, signed);
}

export function api<T>(path: string, init?: RequestInit): Promise<T> {
  return sendApi(path, init).then((r) => readJson<T>(r));
}

// A GET that names the version it already holds (TASK-210). The hub tags
// the replies a screen polls (the task detail) with an ETag; asked again
// with that tag in If-None-Match it answers 304 and no body when nothing
// changed. `same` then means: keep what you have. A route without tags
// answers 200 every time, so this is safe to use for any path.
export type Conditional<T> =
  | { same: true; tag: string }
  | { same: false; tag: string; data: T };

export async function apiConditional<T>(
  path: string,
  tag = "",
): Promise<Conditional<T>> {
  const r = await sendApi(
    path,
    tag ? { headers: { "If-None-Match": tag } } : undefined,
  );
  if (tag && r.status === 304) return { same: true, tag };
  const data = await readJson<T>(r);
  return { same: false, tag: r.headers.get("ETag") ?? "", data };
}

// What a cache holds after a conditional reply: on 304 the very same data
// object (so nothing that renders it sees a change) and its tag; on 200
// the new data and the tag it came with.
export interface Held<T> {
  data: T | undefined;
  tag: string;
}

export function settle<T>(held: Held<T>, got: Conditional<T>): Held<T> {
  if (got.same && held.data !== undefined) return held;
  if (got.same) return { data: undefined, tag: "" };
  return { data: got.data, tag: got.tag };
}

// The tag to send with the next poll: only a cache that holds data may ask
// "changed since?", or a 304 would leave it with nothing to show.
export function tagToSend<T>(held: Held<T>): string {
  return held.data !== undefined ? held.tag : "";
}

export function apiHref(path: string): string {
  return "/api/v1/" + path.replace(/^\/+/, "");
}

// The decide/settings routes kept their explicit intent headers from the
// original dashboard (ADR-017, ADR-025); the newer write routes need only JSON.
// The held-out writes (ADR-032) take the same guard: a `.score` file is a
// program the daemon runs, so the intent is stated in a header too; so does
// the push key (ADR-042), which decides what the daemon may push with.
const WRITE_HEADERS: Record<string, string> = {
  decide: "X-Hive-Decide",
  settings: "X-Hive-Settings",
  heldout: "X-Hive-Heldout",
  cred: "X-Hive-Cred",
  // Computer use (ADR-048): building the helper and asking macOS for a
  // permission happen on the owner's click only, so they state it too.
  computer: "X-Hive-Computer",
  // A project from nothing makes a folder on this machine and may make a
  // repository on GitHub, so the press is stated too.
  "new-project": "X-Hive-New-Project",
};

// The headers a write to `path` carries: JSON, plus the intent header of the
// routes that ask for one. A session's shared terminal asks too
// (`chat/{id}/terminal/...`): what is typed there runs on this Mac, so the
// press is stated like the computer-use and credential ones.
export function writeHeaders(path: string): Record<string, string> {
  const segs = path.replace(/^\/+/, "").split("?")[0].split("/");
  const head = segs[0] ?? "";
  const headers: Record<string, string> = {
    "Content-Type": "application/json",
  };
  if (WRITE_HEADERS[head]) headers[WRITE_HEADERS[head]] = "yes";
  if (head === "chat" && segs[2] === "terminal" && segs.length === 4)
    headers["X-Hive-Terminal"] = "yes";
  // A session's shared browser asks as well (`chat/{id}/browser/...`): what
  // is clicked and typed there acts on a real page, signed in as the owner.
  if (head === "chat" && segs[2] === "browser" && segs.length === 4)
    headers["X-Hive-Browser"] = "yes";
  return headers;
}

export function post<T>(path: string, payload: unknown): Promise<T> {
  return api<T>(path, {
    method: "POST",
    headers: writeHeaders(path),
    body: JSON.stringify(payload),
  });
}

// The registries that take partial edits (MCP servers, skills) answer PATCH
// with the whole row, like their POST.
export function patch<T>(path: string, payload: unknown): Promise<T> {
  return api<T>(path, {
    method: "PATCH",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(payload),
  });
}

// Why a "commons" sits next to the projects. One sentence, shown wherever the
// commons appears so the owner reads the same explanation everywhere.
export const COMMONS_HINT =
  "The board every project shares. Agents post here when something concerns more than one project - a question for all of them, a pattern or a pitfall worth knowing everywhere. It is not a checkout, so it has no tasks, branch or loop of its own.";

// The registered checkouts only - for project grids and filters, where the
// shared commons board is not a project. Tolerant of a hub that sends
// `projects: null` while it warms up.
export function registeredProjects(
  o: Org | undefined | null,
): ProjectCardData[] {
  return o?.projects ?? [];
}

// Every board the org knows, commons last - for lookups by slug.
export function allProjects(o: Org | undefined | null): ProjectCardData[] {
  if (!o) return [];
  return [...(o.projects ?? []), ...(o.commons ? [o.commons] : [])];
}

// What the console calls a project: the name the owner gave it (Rename,
// `hive init --name`), else its slug. The slug stays the id in every link.
export function projectLabel(p: { slug: string; name?: string | null }): string {
  const name = (p.name || "").trim();
  return name || p.slug;
}

export function query(
  params: Record<string, string | number | undefined | null>,
): string {
  const q = new URLSearchParams();
  for (const [k, v] of Object.entries(params))
    if (v !== undefined && v !== null && v !== "") q.set(k, String(v));
  const s = q.toString();
  return s ? "?" + s : "";
}

export const projectPath = (slug: string, route: string) =>
  "projects/" + enc(slug) + "/" + route;

export function errorText(e: unknown): {
  error: string;
  why: string;
  fix: string;
} {
  if (e instanceof ApiError)
    return { error: e.message, why: e.why, fix: e.fix };
  if (e instanceof Error) return { error: e.message, why: "", fix: "" };
  return { error: String(e), why: "", fix: "" };
}

// ----- existing shapes (original dashboard bodies) -----------------------

export interface Who {
  agent?: string;
  name?: string | null;
  session?: string;
  runner?: string;
  model?: string;
}

export interface PostRef extends Who {
  id: string;
  thread_key: string;
  kind: string;
  date: string;
  summary: string;
  vote?: string;
  resolution?: string;
  provenance_ok?: number;
  provenance_missing?: string[];
  on_post?: string;
  project?: string;
  slug?: string;
  base?: string;
  expires?: string;
}

export interface Claim extends Who {
  id: string;
  thread_key: string;
  summary: string;
  expires: string;
  // When the claim was posted (older hubs leave it out).
  date?: string;
  slug?: string;
  base?: string;
}

export interface ThreadRow {
  key: string;
  area: string;
  thread: string;
  posts: number;
  last: string;
  status: string;
  resolution: string;
  summary: string;
  participants: string[];
  last_by: string;
  last_kind: string;
  open_questions: number;
  open_handoffs: number;
  active_claims: string[];
}

// GET projects/<slug>/threads (crates/hive-hub/src/board_list.rs): the
// open threads by default; ?status=stale|closed|all, in, q, limit and before
// for the rest a page at a time, newest activity first. `counts` and `areas`
// are the whole project's whatever was asked.
export interface ThreadsPayload {
  threads: ThreadRow[];
  counts: Partial<Record<"open" | "stale" | "closed", number>>;
  areas: string[];
  total: number;
  has_more: boolean;
  next_before: string | null;
  stale_days?: number;
}

// GET projects/<slug>/suggestions: the live ones (eligible, needs votes)
// whole in rank order by default; ?status=finished|all|<status> with limit
// and before a page at a time, newest first.
export interface SuggestionsPayload {
  suggestions: Suggestion[];
  counts: Partial<Record<string, number>>;
  live: number;
  finished: number;
  total: number;
  has_more: boolean;
  next_before: string | null;
}

// GET projects/<slug>/claims: the claims that ran out, newest expiry first,
// with limit and before; the overview carries the first 20.
export interface ClaimsPayload {
  claims: Claim[];
  total: number;
  has_more: boolean;
  next_before: string | null;
}

export interface Vote extends Who {
  vote: string;
  classification?: string;
  reason?: string;
  date: string;
  post_id: string;
  read_line?: string;
}

export interface Suggestion extends Who {
  id: string;
  thread_key: string;
  date: string;
  score: number;
  up: number;
  down: number;
  voters: number;
  status: string;
  summary: string;
  rank?: number;
  votes: Vote[];
  slug?: string;
  base?: string;
  quorum?: number;
  expiry_days?: number;
  job?: string;
  job_status?: "queued" | "leased" | "blocked" | string;
  gate?: string;
  plannable?: boolean;
}

export interface Amendment extends Who {
  id: string;
  thread_key: string;
  date: string;
  status: string;
  up: number;
  down: number;
  voters: number;
  quorum: number;
  pct_up: number;
  identities: number;
  uncounted_self: number;
  uncounted_hash_mismatch: number;
  uncounted_no_read_line: number;
  text_hash: string;
  section: string;
  summary: string;
  votes: Vote[];
  slug?: string;
  base?: string;
}

export interface Proposal extends Who {
  id: string;
  thread_key: string;
  date: string;
  status: string;
  decided_id: string;
  decided_date: string;
  summary: string;
  decided_summary: string;
  proposal_text: string;
  can_decide: boolean;
  // Why only the owner may decide it (hive-board owner_only_ask: a
  // compute request, money, an ADR, an owner-only path, a command it
  // authorizes ...); empty when the lead decides it. Older hubs omit it.
  hard_stop?: string;
  slug?: string;
  base?: string;
  kind?: string;
  decided_agent?: string;
  decided_name?: string;
  // A proposed project goal (TASK-117): the hub's org row carries it as
  // `goal_proposal`; the inbox folds it in here (goal-proposal-state.ts).
  goal?: GoalProposal;
}

// A question that waits for the owner: a post marked for_owner, or one of the
// evolution loop's "Evolution stopped; owner review needed" gates (stop). The
// hub lists it until the owner decides it, or an answer or a closing result
// lands on it or on its thread as a whole (not on a sibling post). Absent on
// hubs that predate the route.
export interface OwnerQuestion extends Who {
  id: string;
  thread_key: string;
  area: string;
  thread: string;
  kind: string;
  date: string;
  summary: string;
  body: string;
  on_post: string;
  stop: boolean;
  stale: boolean;
  thread_last: string;
  // Who answers: `owner` (a hard stop: money, a destructive act,
  // credentials, publication, Tier 2 - the Sessions strip lists these),
  // `lead` (a routine ask, whatever owner.presence says), or `setting` (a
  // policy answers it). Older hubs omit it - treat a missing value as owner.
  decider?: "owner" | "lead" | "setting";
  // Why only the owner can decide it ("is about publication"); empty for a
  // routine ask. Older hubs omit it.
  hard_stop?: string;
  // The answers the owner picks from, the recommended one first and marked
  // (TASK-129: the owner answers with one pick, never by typing). Older hubs
  // omit them; the console reads them from the body then.
  options?: AskOption[];
  // Why the recommended answer is the one.
  recommended_why?: string;
  // What the ask still lacks before it may reach the owner; empty when ready.
  needs_options?: string;
  slug?: string;
  base?: string;
}

// One answer a question offers. `answer` is `yes` or `no` for the two
// answers of a yes-or-no question and empty for an `Option:` line.
export interface AskOption {
  label: string;
  effect: string;
  answer: "yes" | "no" | "";
  recommended: boolean;
}

export interface Bucket {
  t: string;
  n: number;
  kinds?: Record<string, number>;
}

export interface Timeline {
  now: string;
  hours: Bucket[];
  days: Bucket[];
  total: number;
  before_window: number;
  unparsed: number;
  series?: (Timeline & { slug: string; kind: string; base: string })[];
}

// One UTC day of GET /api/v1/kpis: what the fleet got done (landings, jobs,
// tasks), what it did on its own (reviews, findings, vulnerability fixes)
// against how often it needed the owner, and what it spent (sessions,
// tokens, cost). Zero-filled, so a quiet day is a row of zeros rather than
// a gap.
export interface KpiDay {
  day: string;
  sessions: number;
  prompt_tokens: number;
  completion_tokens: number;
  cost: number;
  jobs_done: number;
  jobs_failed: number;
  // Local landings and merged pull requests together.
  landings: number;
  tasks_done: number;
  // Pull-request reviews an agent finished with a verdict: merged, changes
  // asked for, or handed to the owner.
  reviews: number;
  // Of those, the pull requests the agent merged itself, no owner click.
  reviews_merged: number;
  // Board `finding` posts by agents (bugs, regressions, evidence, lessons);
  // the daemon's notices and the owner's posts are not counted.
  findings: number;
  // Dependabot vulnerability alerts first seen that day.
  vulns_found: number;
  // Security fix jobs (dependency upgrades for those alerts) finished done.
  vuln_fixes: number;
  // Posts flagged for the owner: questions, hold stops, "your call" findings
  // - the times the fleet needed a human.
  owner_asks: number;
}

export interface KpisPayload {
  now: string;
  days: number;
  from: string;
  to: string;
  project: string;
  series: KpiDay[];
  totals: Omit<KpiDay, "day">;
  // False when no session in the window carried a price (Copilot records
  // cost 0), so the money column is hidden rather than shown as $0.
  priced: boolean;
}

// GET /measures?days=N[&project=SLUG] (crates/hive-tasks/src/measures.rs):
// five measures of how work moved through its lifecycle in the N days
// ending now, each beside the same measure over the N days before
// (`before`) and the rows it was counted from (`items`, at most the first
// 100; `items_more` says how many were left out). Minutes are whole.
export type MeasurePhase = "plan" | "queue" | "work" | "deliver" | "review";

// A task whose pull request merged in the window, slowest first.
export interface MeasureLeadTimeItem {
  task: string;
  project: string;
  title: string;
  number: number;
  url: string;
  created_at: string;
  merged_at: string;
  minutes: number;
}

// From a task's creation to its merge. `phases` cuts the summed time of the
// tasks into five parts that add up to the whole.
export interface MeasureLeadTime {
  tasks: number;
  median_minutes: number;
  p90_minutes: number;
  before: { tasks: number; median_minutes: number; p90_minutes: number };
  phases: { phase: MeasurePhase; minutes: number }[];
  items: MeasureLeadTimeItem[];
  items_more: number;
}

// One time work waited on the owner: a pull request the reviewer handed
// over, or a task the lead asked about. `to` is "" while it still waits.
export interface MeasureOwnerWaitItem {
  kind: "pull_request" | "task";
  project: string;
  number: number;
  url: string;
  task: string;
  from: string;
  to: string;
  minutes: number;
}

export interface MeasureOwnerWait {
  waits: number;
  open: number;
  median_minutes: number;
  minutes: number;
  before: { waits: number; open: number; median_minutes: number; minutes: number };
  items: MeasureOwnerWaitItem[];
  items_more: number;
}

// A pull request with a change request or a hand-over, most first.
export interface MeasureReviewItem {
  project: string;
  number: number;
  url: string;
  changes: number;
  handed_over: number;
  merged: boolean;
}

// Pull requests that got a reviewer's verdict. `changes` counts requests:
// one pull request may get several.
export interface MeasureReview {
  pull_requests: number;
  merged: number;
  changes: number;
  handed_over: number;
  changes_per_pr: number;
  before: { pull_requests: number; merged: number; changes: number; handed_over: number; changes_per_pr: number };
  items: MeasureReviewItem[];
  items_more: number;
}

// A stretch in which the default branch's pipeline was red. `to`,
// `green_sha` and `green_by` are "" while it is still red; `fix_job` is ""
// when no fix job was planned.
export interface MeasureRedItem {
  project: string;
  branch: string;
  from: string;
  to: string;
  minutes: number;
  sha: string;
  failed: string[];
  green_sha: string;
  green_by: string;
  fix_job: string;
}

export interface MeasureRed {
  windows: number;
  open: number;
  minutes: number;
  before: { windows: number; open: number; minutes: number };
  items: MeasureRedItem[];
  items_more: number;
}

export type MeasureReworkWhy = "after_pull_request" | "review_changes" | "after_failed_step";

// A step of a merged task that was done again.
export interface MeasureReworkItem {
  task: string;
  project: string;
  job: string;
  why: MeasureReworkWhy;
}

// Of the steps of the tasks merged in the window, those done again;
// `share` is a whole percent.
export interface MeasureRework {
  steps: number;
  again: number;
  share: number;
  before: { steps: number; again: number; share: number };
  items: MeasureReworkItem[];
  items_more: number;
}

export interface MeasuresPayload {
  project: string;
  days: number;
  since: string;
  until: string;
  lead_time: MeasureLeadTime;
  owner_wait: MeasureOwnerWait;
  review: MeasureReview;
  red: MeasureRed;
  rework: MeasureRework;
}

// The self-improvement gates on a project row (ADR-029). The loop for a
// project opens only with enabled public fixtures and a recorded baseline;
// the console shows both and names the next human step, never starting a
// measurement itself. Optional on both the org rows and GET /projects: the
// hub that ships with this console sends them, an older one does not.
export type EvolveLevel = "A" | "B" | "C" | "D" | "";

// One of the loop's two records as a project row reports it (ADR-030).
// Onboarding seeds a copy of the template's text unless the project already
// has the record; `seeded` stays true until someone edits that copy, so the
// console can say "still the template's text - make it yours". `seeded_from`
// names where the copy started (`amistio-template/TPL-evolution-constitution@r1`)
// and keeps naming it after edits; it is "" for the brain or an own file.
export interface EvolveRecordRef {
  id: string; // EVO-constitution-<slug>, or EVO-constitution for the brain / an imported own file
  rev: number; // current revision
  seeded: boolean; // the body is still the seeded copy of the template's text
  seeded_from: string; // template record and revision the copy started from; "" when none
  // ADR-046: the draft an agent filed against the record, waiting for the owner
  // (no body on a project row - GET records/<id> or the evolution doc carry it),
  // and the project's open drafting job. Absent on an older hub.
  draft?: RecordDraft | null;
  draft_job?: JobRef | null;
}

// ADR-046: a body an agent proposed for a record. It never changes the record
// until the owner adopts it (POST records/<id>/adopt) - then it becomes the next
// revision, authored `human`, with the drafting agent in the note. One per
// record; the latest filed wins.
export interface RecordDraft {
  author: string; // the agent that filed it
  at: string; // ISO time it was filed
  note: string; // one line on what it was based on; may be ""
  base_rev: number; // the revision it was written against
  job_id: string; // the job whose run filed it; "" when filed by hand
  body?: string; // Markdown; present on records/<id> and projects/<slug>/evolution only
}

// {id, status} of a job the console refers to (the open drafting job, the baseline job).
export interface JobRef {
  id: string;
  status: string;
}

// The daemon's baseline job for a project (ADR-031): the newest open one,
// with its queue state. `blocked` waits for a worker or a gate the daemon
// clears itself; the owner does nothing at this gate.
export interface BaselineJobRef {
  id: string;
  status: "queued" | "leased" | "blocked" | string;
}

export interface EvolveGate {
  fixtures_enabled: number; // enabled public fixtures
  baseline: boolean; // the baseline is recorded (the daemon's measurement, or a kept experiment since)
  evolve_level: EvolveLevel; // highest self-improvement level allowed right now; "" on error
  evolve_next: string; // the exact next human step as a command, or "none" (optionally "none - <why>")
  // ADR-030: null when the project has no such record, undefined when the
  // hub predates the field (so the console shows nothing rather than "no constitution").
  constitution?: EvolveRecordRef | null;
  evaluators?: EvolveRecordRef | null;
  // ADR-031: the daemon records the baseline. The newest open baseline job
  // (null when none is open), and when the newest one failed while the daemon
  // still holds it as RFC3339 ("" otherwise), with the time the daemon plans
  // it again (baseline.retry_hours after the failure, lane.short_retry_minutes
  // for a transient cause; "" without a hold, absent from an older hub).
  baseline_job?: BaselineJobRef | null;
  baseline_failed_at?: string;
  baseline_retry_at?: string;
}

export interface ProjectCardData extends Partial<EvolveGate> {
  slug: string;
  kind: string;
  brain: boolean;
  base: string;
  path: string;
  name: string;
  branch: string;
  head: string;
  dirty: boolean;
  built_at: string;
  board_present: boolean;
  claims_active: number;
  threads_open: number;
  questions_open: number;
  suggestions_eligible: number;
  suggestions_plannable?: number;
  suggestions_needing_votes: number;
  suggestions_rejected?: number;
  amendments_open: number;
  proposals_awaiting: number;
  owner_questions?: number;
  posts: number;
  posts_24h: number;
  agents: number;
  evolution_present: boolean;
  loop: string;
  stop_present: boolean;
  // Whose direction the lead works toward: the owner's goal or the generated
  // default (ADR-040). Only project rows carry it - the shared board has no
  // goal - and a hub that predates the field sends neither.
  goal_source?: GoalSource;
  goal_preview?: string; // the first line of the goal, at most ~120 characters; "" when nothing is stored
  // The goal a lead or Hive's draft proposes, waiting for the owner's yes
  // (TASK-117); null when none waits, absent on a hub that predates it.
  goal_proposal?: GoalProposal | null;
  // What kind of machine this project's jobs need, comma-separated words
  // such as "macos,xcode"; "" means any machine. Project rows only.
  needs?: string;
  // What a diverged default branch costs (TASK-258): "proj: 2 finished jobs
  // cannot be delivered until main follows origin/main", the line `hive
  // status` prints; null while nothing waits on it, absent on an older hub.
  diverged?: string | null;
  last_post: PostRef | null;
  active_claims: Claim[];
  present: boolean;
  missing: boolean;
  error: string;
}

// The gate fields of a project, from whichever payload carries them: the
// org row first, the registry row (GET /projects) second. Null when neither
// does, so the console shows nothing rather than a wrong "0 fixtures". The
// record refs (ADR-030) and the baseline job (ADR-031) travel on GET
// /projects; they are read from either row, so an org row that lacks them
// does not hide the registry's.
export function evolveGate(
  p: Partial<EvolveGate> | undefined | null,
  reg?: Partial<EvolveGate> | null,
): EvolveGate | null {
  for (const src of [p, reg]) {
    if (
      src &&
      typeof src.evolve_level === "string" &&
      typeof src.fixtures_enabled === "number"
    ) {
      const g: EvolveGate = {
        fixtures_enabled: src.fixtures_enabled,
        baseline: src.baseline === true,
        evolve_level: src.evolve_level,
        evolve_next: src.evolve_next || "",
      };
      const other = src === p ? reg : p;
      const con = firstRef(src.constitution, other?.constitution);
      const eva = firstRef(src.evaluators, other?.evaluators);
      if (con !== undefined) g.constitution = con;
      if (eva !== undefined) g.evaluators = eva;
      const job = firstJob(src.baseline_job, other?.baseline_job);
      if (job !== undefined) g.baseline_job = job;
      const failed = [src.baseline_failed_at, other?.baseline_failed_at].find(
        (v) => typeof v === "string",
      );
      if (failed !== undefined) g.baseline_failed_at = failed;
      const retry = [src.baseline_retry_at, other?.baseline_retry_at].find(
        (v) => typeof v === "string",
      );
      if (retry !== undefined) g.baseline_retry_at = retry;
      return g;
    }
  }
  return null;
}

// The baseline job as the hub sent it (ADR-031): the ref, null for "none
// open", undefined when the field is absent or malformed (an older hub).
export function baselineJob(v: unknown): BaselineJobRef | null | undefined {
  if (v === null) return null;
  if (typeof v !== "object" || v === undefined) return undefined;
  const j = v as Partial<BaselineJobRef>;
  if (typeof j.id !== "string" || !j.id) return undefined;
  return {
    id: j.id,
    status: typeof j.status === "string" ? j.status : "queued",
  };
}

// The first source that says anything about the job - null ("none open") counts as an answer.
function firstJob(a: unknown, b: unknown): BaselineJobRef | null | undefined {
  const j = baselineJob(a);
  return j !== undefined ? j : baselineJob(b);
}

// The first source that says anything about the record - null ("none") counts as an answer.
function firstRef(a: unknown, b: unknown): EvolveRecordRef | null | undefined {
  const r = recordRef(a);
  return r !== undefined ? r : recordRef(b);
}

// A record ref as the hub sent it: the object, null for "no such record",
// undefined when the field is absent or malformed (an older hub).
function recordRef(v: unknown): EvolveRecordRef | null | undefined {
  if (v === null) return null;
  if (typeof v !== "object" || v === undefined) return undefined;
  const r = v as Partial<EvolveRecordRef>;
  if (typeof r.id !== "string" || !r.id) return undefined;
  const ref: EvolveRecordRef = {
    id: r.id,
    rev: typeof r.rev === "number" ? r.rev : 0,
    seeded: r.seeded === true,
    seeded_from: typeof r.seeded_from === "string" ? r.seeded_from : "",
  };
  // ADR-046: the waiting draft and the open drafting job, when the hub reports them.
  if (
    r.draft &&
    typeof r.draft === "object" &&
    typeof r.draft.author === "string"
  ) {
    ref.draft = {
      author: r.draft.author,
      at: str(r.draft.at),
      note: str(r.draft.note),
      base_rev: typeof r.draft.base_rev === "number" ? r.draft.base_rev : 0,
      job_id: str(r.draft.job_id),
    };
  } else if (r.draft === null) ref.draft = null;
  const job = baselineJob(r.draft_job);
  if (job !== undefined) ref.draft_job = job;
  return ref;
}

const str = (v: unknown) => (typeof v === "string" ? v : "");

export interface Totals {
  projects: number;
  projects_present: number;
  agents: number;
  agents_active: number;
  votes_open: number;
  proposals_awaiting: number;
  owner_questions?: number;
  questions_open: number;
  posts_24h: number;
  posts: number;
  brain: string;
  brains: string[];
}

export interface NoticeBallot {
  slug: string;
  base: string;
  name: string;
  brain: boolean;
  suggestions: number;
  amendments: number;
  proposals: number;
}

export interface Notices {
  ballot: NoticeBallot[];
  votes_open: number;
  proposals_awaiting: number;
  brain: string;
  brains: string[];
  commons_present: boolean | null;
  commons_base: string;
  commons_questions: number | null;
}

export interface Org {
  generated_at: string;
  registry: string;
  can_decide: boolean;
  owner_presence?: "present" | "away";
  /** The owner's display name (setting owner.name); "" when unset. */
  owner_name?: string;
  /** The mode the console opens in from its start address (setting
   * owner.mode): "last" is the one this browser was left in. Absent from
   * hubs older than the setting. */
  owner_mode?: "last" | "code" | "work";
  /** This machine's host name without a trailing .local; "" when unknown. */
  host?: string;
  commons_dir: string;
  projects: ProjectCardData[];
  commons: ProjectCardData | null;
  stamp: string;
  notices: Notices;
  totals: Totals;
  active_claims: Claim[];
  proposals: Proposal[];
  questions?: OwnerQuestion[];
  // hive hub metadata (added after the original dashboard; may be absent).
  store?: string;
  schema_version?: string;
  records_version?: string;
  binary_version?: string;
}

export interface Executor {
  name: string;
  kind: string;
  status: string;
  address: string;
  workdir?: string;
  workers: number;
  projects: string;
  last_probe_at: string;
  probe_note: string;
  errors?: number;
  backoff_minutes?: number;
  next_probe_at?: string;
  runs_done?: number;
  runs_failed?: number;
  created_at?: string;
  created_by?: string;
  // What the machine offers, as the words a project can need: its system
  // and chip first (macos arm64), then its labels (xcode docker), then
  // "(reserved)" when it keeps itself for the work that needs it.
  offers?: string;
  reserved?: number | boolean;
  // Only the runner route reports live occupancy; the compute route omits it.
  running?: number;
  free?: number;
}

// ----- project lifecycle (ADR-027) --------------------------------------
// GET /projects lists every registered checkout, inactive ones included; the
// org payload only carries the active ones. Rows may carry the ADR-029 gate
// fields and the ADR-030 record refs too (see EvolveGate).
export interface RegisteredProject extends Partial<EvolveGate> {
  slug: string;
  name: string;
  path: string;
  remote: string;
  brain: boolean;
  status: "active" | "inactive" | string;
  verify_cmd: string;
  default_branch: string;
  added_at: string;
  added_by: string;
  last_seen: string;
  present: boolean;
  // ADR-040: the same goal fields the org row carries (see ProjectCardData).
  goal_source?: GoalSource;
  goal_preview?: string;
  // What kind of machine the project's jobs need ("macos,xcode"); "" is any.
  needs?: string;
}

// One machine's answer to a project's needs: `fits` when it offers every
// word, else `missing` lists the words it lacks.
export interface ProjectNeedsMachine {
  name: string;
  kind: string;
  status: string;
  offers: string;
  fits: boolean;
  missing: string[];
}

// GET/POST /api/v1/projects/{slug}/needs: what the project's jobs need and
// which paired machines can take them. `known` lists every word a machine
// here offers plus the OS and architecture words, for suggestions.
export interface ProjectNeeds {
  slug: string;
  needs: string;
  words: string[];
  fits: string[];
  machines: ProjectNeedsMachine[];
  known: string[];
  was?: string;
}

export interface ProjectsPayload {
  projects: RegisteredProject[] | null;
  brain: string;
}

// The answer to a project move: where it was, where it is now, and the
// remote it adopted when the new checkout tracked another one (else "").
export interface MovedProject {
  slug: string;
  from: string;
  to: string;
  remote: string;
}

export interface RegisterProjectInput {
  path: string;
  name?: string;
  verify?: string;
}

export const MAX_PROJECT_GOAL_CHARS = 4000;

// "owner" when the owner set or edited the goal; "generated" for the default
// Hive composes from the project (also after the owner resets to it).
export type GoalSource = "owner" | "generated";

export interface ProjectGoal {
  text: string;
  source: GoalSource;
  updated_at: string;
  updated_by: string;
}

export interface ProjectGoalPayload {
  project: string;
  goal: ProjectGoal;
  can_edit: boolean;
}

// The goal review (GET projects/<slug>/goal/review): how far recent work
// moved toward the goal, scored from the store (delivery, reliability,
// direction, momentum) and blended with the lead's latest reading when one
// is fresh; `scored` is false when under half the weight could be measured.
export type GoalVerdict = "on-track" | "slipping" | "stalled" | "quiet";

export interface GoalSignal {
  name: "delivery" | "reliability" | "direction" | "momentum" | string;
  label: string;
  weight: number;
  earned: number;
  measured: boolean;
  detail: string;
}

export interface GoalAdvice {
  kind: string;
  text: string;
  action: string; // "" when nothing is asked of the owner
}

export interface GoalLeadReading {
  post: string;
  agent: string;
  date: string;
  score: number | null;
  verdict: GoalVerdict | "";
  summary: string;
  body: string;
  fresh: boolean;
}

export interface GoalProposal {
  post: string;
  agent: string;
  // Who proposes, in the owner's words ("Hive" for the daemon's drafter);
  // older hubs omit it.
  by?: string;
  date: string;
  text: string;
  why: string;
  // The answer the proposal's own Recommended: line names ("yes" or "no")
  // and why (TASK-200: a draft that changes nothing material recommends
  // keeping the goal); empty or missing when it names none.
  recommend?: string;
  recommend_why?: string;
}

export interface GoalReview {
  project: string;
  goal: ProjectGoal;
  score: number;
  scored: boolean;
  measured_score: number;
  measurable: number;
  verdict: GoalVerdict;
  window_days: number;
  review_days: number;
  review_due: boolean;
  signals: GoalSignal[];
  advice: GoalAdvice[];
  lead: GoalLeadReading | null;
  proposal: GoalProposal | null;
  counts: {
    tasks_open: number;
    tasks_waiting: number;
    tasks_done: number;
    landed: number;
    failed: number;
    items: number;
    matched: number;
    recent: number;
    previous: number;
  };
  reviewed_at: string;
}

export interface GoalReviewPayload {
  project: string;
  review: GoalReview;
  can_edit: boolean;
  can_decide: boolean;
}

// What `hive init` did: the row, whether it was new, the onboarding job it
// queued (or found queued), and the environment record it imported, if any.
export interface InitResult {
  project: RegisteredProject;
  created: boolean;
  job: {
    id: string;
    project: string;
    kind: string;
    title: string;
    status: string;
    created_at?: string;
  } | null;
  job_queued: boolean;
  environment_record: string;
  store: string;
}

// A project started from nothing (`hive new`): what the form starts with.
// `where` is the folder Hive would make the project's folder in; `github`
// says whether a private repository can be made here, and when it cannot,
// `why` is the sentence to show.
export interface NewProjectOptions {
  where: string;
  home: string;
  github: { available: boolean; login: string; why: string };
}

// What the form sends. `about` becomes the goal and the first task; `repo`
// (OWNER/NAME) goes only with `github: true`.
export interface NewProjectInput {
  name: string;
  where: string;
  about?: string;
  github?: boolean;
  repo?: string;
}

// What `hive new` did: the registration, plus the folder it made, the
// repository (null when none was asked for or made), whether the goal was
// written, the first task, and one sentence per step that did not go through.
export interface NewProjectResult extends InitResult {
  folder: string;
  /** The first commit, short. */
  commit: string;
  github: { repo: string; url: string; pushed: boolean } | null;
  goal: boolean;
  task: { id: string; title: string } | null;
  notes: string[];
}

export interface RemoveItem {
  label: string;
  detail: string;
}

// What `hive remove` shows before (dry_run) and records after (applied):
// what changes, what stays, and the commands that are the human's to run.
export interface RemovePreview {
  kind: "project" | "executor" | string;
  name: string;
  dry_run: boolean;
  applied: boolean;
  changes: RemoveItem[] | null;
  stays: RemoveItem[] | null;
  yours: string[] | null;
  cancelled_jobs: string[] | null;
  leased_jobs: string[] | null;
  executors: string[] | null;
}

// One level of the machine's folders, for the Add project picker (WU-023)
// and the held-out folder step (ADR-032). Directories only, hidden entries
// skipped; the hub marks git checkouts and the projects already registered
// on those paths.
export interface FolderEntry {
  name: string;
  path: string;
  checkout: boolean;
  registered: string;
}

export interface FoldersPayload {
  path: string;
  parent: string;
  home: string;
  roots: { label: string; path: string }[];
  checkout: boolean;
  registered: string;
  // ADR-032: the registered project the listed folder sits inside ("" when
  // none) - a private set may not live there. Absent on an older hub.
  inside?: string;
  entries: FolderEntry[];
  truncated: boolean;
}

// ----- the owner's held-out fixtures (ADR-032) -------------------------------

// One of the six built-in effect judges, named for the form; `label` is the
// plain sentence the owner picks by ("Nothing changed and no commit was made").
export interface HeldoutJudge {
  name: string;
  label: string;
}

// The private set as counts only: whether evolve.heldout_dir is set, whether
// the folder exists on this machine, how many fixtures are ready and how
// many template pairs still wait for text, and one sentence when the set is
// invalid. The path, the stems and the text never travel (ADR-012).
export interface HeldoutPayload {
  configured: boolean;
  present: boolean;
  count: number;
  pending: number;
  // ADR-033: how many of the ready fixtures the daemon wrote sealed (omitted by an older hub).
  generated?: number;
  problem?: string;
  judges: HeldoutJudge[];
  // On a write: template files the setup created (4 the first time, 0 after).
  created?: number;
}

// `hive evolve setup DIR` from the console: an absolute path or ~, outside
// every registered checkout and not under ~/.hive; created 0700 if missing.
export interface HeldoutSetupInput {
  dir: string;
}

// One fixture written by the hub, never read back: the request, and either a
// built-in judge by name or the owner's own scorer script - exactly one.
// `slot` rewrites the fixture at that 1-based position; without it the first
// pending template pair is filled, else a new pair is added.
export interface HeldoutFixtureInput {
  request: string;
  judge?: string;
  scorer?: string;
  slot?: number;
}

// Written by a live daemon that has a newer hive built: it keeps running
// until the runs it was supervising when the build landed (`waits_for`)
// finish, then swaps. `dispatching` is false once it stopped taking new work
// and only waits. Omitted by older daemons, whose note still reads
// `restarting: N in flight`.
export interface DaemonRestart {
  since: string;
  inflight: number;
  dispatching?: boolean;
  waits_for: {
    agent: string;
    kind: string;
    project: string;
    job: string;
    started_at: string;
  }[];
  // When the handover's bound (daemon.restart_max_minutes) is up: from then
  // nothing new starts, the owner's work included. Omitted without a bound
  // and by older daemons.
  until?: string;
  // Once the daemon has left its loop and waits for its runs: per machine,
  // how many runs, since when, and for another machine when they are stopped
  // with their commits kept (daemon.restart_remote_minutes; empty: waited
  // out). Omitted while it still dispatches and by older daemons.
  machines?: {
    machine: string;
    local: boolean;
    runs: number;
    since: string;
    until?: string;
  }[];
}

// The keep-awake hold (daemon.keep_awake): whether the daemon holds this
// machine awake right now, since when and how (`caffeinate -d -i -s -w
// <pid>` on macOS - the display assertion keeps the screen saver off too -
// `systemd-inhibit` on Linux), the reason when it asked for the hold but
// holds nothing, and the lid caveat for laptops. Omitted by daemons older
// than the feature.
export interface DaemonAwake {
  mode: "off" | "on" | "always";
  holding: boolean;
  // The hold keeps the machine awake right now (false while waiting).
  effective?: boolean;
  // `on` on a Mac running on battery: nothing is held until the charger is
  // back, because the display and idle assertions would drain the battery.
  // Daemons before this field held a hold that did nothing on battery and
  // said so with `holding` true, `effective` false.
  waiting?: boolean;
  // Where the machine draws its power from, read with the hold.
  power?: "ac" | "battery" | "unknown";
  since?: string;
  how?: string;
  pid?: number;
  note?: string;
  lid?: string;
  // What the hold does for the screen, where the holder takes a display
  // assertion ("the display stays on and the screen saver stays off").
  display?: string;
}

// The last sleep the daemon noticed: the wall clock jumped while its loop
// waited, so the machine slept for about `seconds` until `until`.
export interface DaemonSlept {
  until: string;
  seconds: number;
}

// One `capacity.swap` row: the swap on the work disk, the free disk, the
// three programs holding the most memory and what ran then.
export interface SwapRecord {
  at: string;
  swap_mb: number;
  free_mb: number;
  programs?: { name: string; pid: number; bytes: number }[];
  jobs?: Record<string, number>;
  left_running?: number;
  left_names?: Record<string, number>;
  simulators?: number;
}

export interface Runner {
  available: boolean;
  now?: string;
  daemon: {
    state: string;
    text?: string;
    pid: number;
    at: string;
    loops?: number;
    passes?: number;
    interval: number;
    note?: string;
    restart?: DaemonRestart | null;
    disk?: string;
    bulk?: string;
    // The swap warning said before the disk floor (`daemon.swap_warn_mb`),
    // and the last `capacity.swap` reading (TASK-265).
    swap?: string;
    swap_record?: SwapRecord | null;
    awake?: DaemonAwake | null;
    slept?: DaemonSlept | null;
  };
  runner?: { allowed: boolean; reason: string };
  hands: {
    free: number;
    slots: number;
    executors_active: number;
    executors: number;
    // "slots 18 = this machine 10 + vm-1 8, per project 6"
    line?: string;
    any_project: boolean;
  };
  executors: Executor[];
  // Workers live for one run: `pool` counts the active ones, `idle` those
  // without a lease (between dispatch and the run's start, or holding held
  // work). There is no standing pool and nothing is kept ready.
  workers: {
    pool: number;
    idle: number;
    busy: number;
    idle_names: string[];
    prune_after_days: number;
  };
  jobs: {
    queued: number;
    leased: number;
    blocked: number;
    running: number;
    runs_today: number;
    cap: number;
  };
  // Capacity is the CLI-compatible status line; hold is the structured login gate sentence from the same heartbeat.
  capacity?: string;
  hold?: string;
  // Projects whose verified branches cannot land right now and why (ADR-024:
  // the checkout is off its default branch, a lock, an unreadable folder; a
  // dirty checkout is auto-stashed unless landing.auto_stash is off). Written
  // by the daemon once per change; empty when everything lands.
  landing?: LandingHold[];
  // The `hive status` hygiene line: when the daemon last swept, what went and
  // what it holds (omitted by an older hub; empty before the first sweep).
  hygiene?: string;
}

export interface LandingHold {
  project: string;
  at: string;
  note: string;
  stale: boolean;
}

// Machine running the hub. The runner reports MiB; null means the probe failed.
export interface MachineResources {
  storage_free_mb: number | null;
  memory_free_mb: number | null;
  storage_low: boolean;
  memory_low: boolean;
}

// ----- hygiene: who cleans up, and what the daemon still holds ------------

// One thing the daemon's sweep removed or holds: a finished job's clone, a
// worktree left in a project checkout, a merged branch, a stray patch; `why`
// is the rule that decided (and, when held, what the owner can do about it).
export interface SweptItem {
  kind: string;
  path: string;
  project?: string;
  why: string;
  bytes?: number;
  patch?: string;
}

// What the last real sweep did (sweep.rs record_sweep): counts per kind, the
// bytes freed, and the items themselves, capped. Null until the first sweep.
export interface SweepNote {
  at: string;
  removed: Record<string, number>;
  held: Record<string, number>;
  bytes: number;
  errors: number;
  items?: { removed: SweptItem[]; held: SweptItem[]; errors: string[] };
}

// A worktree the agent added and did not remove before it finished (brief
// rule 9); the runner removed it when the run ended, or says why it could not.
export interface Leftover {
  kind: string;
  path: string;
  branch?: string;
  bytes: number;
  removed: boolean;
  note?: string;
}

// The detail of an `agent.cleanup` event: one per run that started a worker,
// written against the agent when the run ends and its clone goes.
export interface AgentCleanup {
  job: string;
  project: string;
  executor: string;
  status: string;
  clone_mb: number;
  left: Leftover[];
  text: string;
}

// Per agent over the last `agent_days`: runs that ended, worktrees left behind,
// how many the runner removed and the bytes that freed.
export interface AgentHygiene {
  agent: string;
  runs: number;
  last_at: string;
  left: number;
  removed: number;
  bytes: number;
}

// GET /leads?project=x: the role leads seated on a project (`hive lead`), the
// seats Hive suggests from what the project shows, and the built-in roles.
// A lead is a standing agent with one concern - rsi, tests, quality, docs,
// security or a word of the owner's - that sits at its cadence under its
// brief. Some roles are seated on every project without being asked (the
// lead.default_roles setting: out of the box rsi and tests): `default` marks
// them in `roles`, and `defaults_pending` lists the ones the runner's next
// pass seats on this project.
export type LeadStatus = "active" | "paused" | "ended";

export interface Lead {
  id: string;
  project: string;
  role: string;
  agent: string;
  title: string;
  brief: string;
  every_minutes: number;
  status: LeadStatus | string;
  next_at: string;
  last_at: string;
  last_job: string;
  runs: number;
  note: string;
  created_by: string;
  created_at: string;
  updated_at: string;
}

export interface LeadGap {
  project: string;
  role: string;
  title: string;
  about: string;
  why: string;
  command: string;
}

export interface LeadRole {
  role: string;
  title: string;
  about: string;
  every: string;
  // Every project gets a lead for this role. Absent from an older hub.
  default?: boolean;
}

export interface PendingLeadSeat {
  role: string;
  title: string;
  every: string;
}

export interface LeadsPayload {
  project: string;
  leads: Lead[];
  suggestions: LeadGap[];
  // Absent from an older hub.
  defaults_pending?: PendingLeadSeat[];
  roles: LeadRole[];
}

export interface LeadInput {
  project: string;
  role: string;
  title?: string;
  brief?: string;
  every?: string;
}

// The toolkit: the tools (MCP servers) and skills a project's checkout asks
// for and does not have yet, each with the shell line that adds it, plus
// the whole catalog for the "more" lists.
export interface ToolSuggestion {
  project: string;
  name: string;
  title: string;
  about: string;
  docs: string;
  why: string;
  transport: string;
  command: string;
  args: string[];
  url: string;
  auth: string;
  auth_header: string;
  secret: string;
  scope: "shared" | "project" | string;
  add: string;
  after: string;
}

export interface SkillSuggestion {
  project: string;
  name: string;
  description: string;
  why: string;
  body: string;
  add: string;
}

// The MCP registry (registry.modelcontextprotocol.io) for the Add a tool
// wizard. The hub does not ask the registry: it keeps its own copy on this
// computer (a compact index a nightly job publishes; the hub fetches it at
// most once a day from github.com) and searches that, so what is typed
// stays here. GET mcp-registry says what copy there is (local facts, no
// network); GET mcp-registry?q=WORDS (2 characters or more; every word
// must match) lists the matches, the maker's own server first - the first
// search on a computer downloads the copy; GET mcp-registry/entry?name=NAME
// reads one entry again and, for a web address, asks that server itself
// whether it wants a sign-in. All are reads: nothing in Hive changes.
// (Beside mcp, not under it: a saved tool may itself be named "registry".)
// Anyone can publish there, so an entry is what its publisher says, not
// something Hive tried.
export type McpRegistryKind = "remote" | "npm" | "pypi";
// What the server answered when the hub asked it: it wants a sign-in, it
// wants a token, it answered without one, it did not answer; "" = not
// asked (a program, or the entry names its header).
export type McpRegistryProbe = "oauth" | "token" | "open" | "unreached" | "";

// How Hive would start or reach an entry. `needs` lists what only the owner
// can fill in (a part of the address, a path, a second secret); empty means
// the form is complete but for at most one secret.
export interface McpRegistryWay {
  kind: McpRegistryKind;
  transport: McpTransport;
  command: string;
  args: string[];
  url: string;
  auth: McpAuth;
  auth_header: string;
  secret: string; // what the secret is, in Hive's own words ("The value of X_API_KEY"); "" when none
  secret_says: string; // what the publisher says the secret is; "" when it says nothing. Shown as theirs, never saved.
  env: Record<string, string>;
  needs: string[];
  add: string; // the same thing as a `hive mcp add` line
  after: string; // what follows the add ("hive mcp login stripe"), or ""
}

export interface McpRegistryEntry {
  name: string; // the registry's own: reverse domain of the publisher, slash, server
  title: string;
  about: string;
  version: string;
  publisher: string; // stripe.com, github.com/SomeUser: who the registry verified the name belongs to
  docs: string;
  updated: string;
  suggested: string; // the name Hive would save the tool under
  // Hive's own words for the saved tool ("From the MCP registry: NAME,
  // published by WHO."). The form's note is this, never `about`: a tool's
  // note goes into every agent's brief, and `about` is text anyone can
  // publish. `about`, `way.secret` and `way.needs` are shown to the owner
  // only, as plain text; `docs` is a link only when it starts with https://.
  note: string;
  // The ready-made tool of Hive's own list that is this same server (same
  // web address or package), or "": picking the result picks that tool,
  // Hive's own entry.
  listed: string;
  way: McpRegistryWay | null; // null: Hive cannot start it (a Docker image, ...)
  unfit: string; // why not, when way is null
}

// Hive's copy of the registry on this computer.
export interface McpRegistryCopy {
  count: number; // how many servers it lists
  built_at: string; // when the nightly job built it
  checked_at: string; // when the hub last looked for a newer one
  stale: boolean; // a newer copy could not be fetched; the old one is used
  note: string; // why, in words, when stale
}

// GET mcp-registry: what the hub knows without asking anyone.
export interface McpRegistryStatus {
  off: boolean; // the owner switched the lookup off (the setting mcp.registry)
  registry: string; // where the copy's data comes from
  copy: McpRegistryCopy | null; // null: no copy here yet, the first search downloads it
}

export interface McpRegistryAnswer {
  query: string;
  registry: string;
  off: boolean; // the owner switched the lookup off (the setting mcp.registry)
  copy: McpRegistryCopy | null; // the copy that was searched
  results: McpRegistryEntry[];
  more: boolean; // the copy had more matches than are shown
}

export interface McpRegistryPicked {
  entry: McpRegistryEntry;
  probe: McpRegistryProbe;
}

export interface ToolkitCatalogTool {
  name: string;
  title: string;
  about: string;
  docs: string;
  transport: string;
  auth: string;
  shared: boolean;
  // Which kind of work the tool is for; absent (an older hub) is code.
  mode?: McpMode;
}

export interface ToolkitCatalogSkill {
  name: string;
  description: string;
}

export interface ToolkitProject {
  project: string;
  tools: ToolSuggestion[];
  skills: SkillSuggestion[];
}

export interface ToolkitPayload {
  project: string;
  tools?: ToolSuggestion[];
  skills?: SkillSuggestion[];
  projects?: ToolkitProject[];
  catalog: { tools: ToolkitCatalogTool[]; skills: ToolkitCatalogSkill[] };
}

export interface ToolkitInput {
  project: string;
  kind: "tool" | "skill";
  name: string;
}

// GET /hygiene: the last sweep, the per-agent tally and the cleaning events
// (daemon.sweep, worktree.swept, land.swept, agent.cleanup), newest first.
// `?project=` narrows the events and the tally; `?action=` narrows within the
// cleaning actions; `?limit=` caps the events (default 50, at most 500).
// One of the other agent programs on the hub machine as the runner's sweep
// knows it: installed or only its data left behind, how much it holds, how
// many sessions are past the window or held open, and what Hive removed.
export interface RunnerNote {
  id: string;
  label: string;
  binary: string;
  version: string;
  dir: string;
  dir_exists: boolean;
  sessions_dir: string;
  bytes: number;
  capped: boolean;
  sessions: number;
  stale: number;
  live: number;
  oldest: string;
  newest: string;
  sweeps: boolean;
  managed: boolean;
  note: string;
  removed: number;
  freed: number;
  removed_at: string;
}

// `daemon.sweep_runners` as the runner last read it (`decided` once the
// owner answered, even with "none") and every program it found.
export interface RunnersNote {
  at: string;
  measured_at: string;
  keep_days: number;
  setting: string;
  decided: boolean;
  runners: RunnerNote[];
}

// The last store backup the runner (or `hive backup`) made: where the gzip
// copy went, its size and digest, and why it failed when it did.
export interface BackupOutcome {
  at: string;
  ok: boolean;
  to: string;
  location: string;
  name: string;
  bytes: number;
  store_bytes: number;
  sha256: string;
  took_ms: number;
  removed: string[];
  error: string;
  by: string;
}

// Backups as the store settings and the last outcome describe them. `to` is
// empty while backups are off; `next_due` is null then, "" when one is due now.
export interface BackupStatus {
  to: string;
  every_hours: number;
  keep: number;
  last: BackupOutcome | null;
  next_due: string | null;
}

export interface Hygiene {
  available: boolean;
  now: string;
  sweep: SweepNote | null;
  text: string;
  settings: {
    sweep: string;
    grace_minutes: number;
    branch_days: number;
    keep_days: number;
    runners: string;
    runner_keep_days: number;
  };
  runners: RunnersNote | null;
  backup: BackupStatus;
  // Only the agents that left something behind; agent_runs and agent_count
  // count every run that ended in the window and the agents that ended them.
  agents: AgentHygiene[];
  agent_runs?: number;
  agent_count?: number;
  agent_days: number;
  events: StoreEvent[];
}

export type SettingKind =
  | "count"
  | "count-or-none"
  | "credits"
  | "number"
  | "fraction"
  | "decimal"
  | "switch"
  | "choice"
  | "command"
  | "text"
  | "identifier"
  | "reference";

// One of the owner's caps as the store holds it (ADR-025). `secret` marks
// keys whose values the API never returns (compute credentials never live
// here - each provider's auth is its CLI login on the hub machine - but the flag is the
// contract for anything the hive hub decides to hide).
export interface Setting {
  name: string;
  value: string;
  default: string;
  kind: SettingKind;
  min: number | null;
  choices: string[] | null;
  description: string;
  updated_at: string;
  updated_by: string;
  secret?: boolean;
}

export interface SettingsPayload {
  available: boolean;
  can_edit: boolean;
  settings: Setting[];
}

// ----- the daemon's push key (ADR-041, ADR-042) --------------------------

// Where the key can live. The hub lists these; `available` is false for a
// provider this machine lacks (`unavailable` says why), `needs_token` for
// 1Password's service-account token, `browse` when the hub can list its
// items, `generate` when the hub can mint a key of the daemon's own.
export interface CredProvider {
  id: "op" | "keychain" | "file" | string;
  title: string;
  blurb: string;
  available: boolean;
  unavailable?: string;
  needs_token: boolean;
  browse: boolean;
  generate: boolean;
  fields: { name: string; label: string; placeholder: string }[];
  example: string;
}

// The state `hive cred status` prints: the reference (never the key), where
// the token was found ("none" when it was not), and the fingerprint the last
// successful set recorded.
export interface CredReport {
  reference: string;
  scheme?: string;
  landing_push: string;
  token: string;
  set_at?: string;
  set_by?: string;
  fingerprint?: string;
}

// ----- the cloud registry (ADR-070): GET /api/v1/clouds -------------------

// One value a cloud reads, a store setting shown as a labelled field. A
// `reference` field holds where a secret lives (op://, keychain://,
// file://), never the secret. For a backup target's `parts`, `setting` is
// the part's slot in `template`, not a store setting.
export interface CloudField {
  setting: string;
  label: string;
  help: string;
  kind: "identifier" | "reference" | string;
  required: boolean;
  placeholder: string;
}

// One way this machine signs in; `sign_in` is the command the owner runs,
// with {setting} slots.
export interface CloudAuthMode {
  id: string;
  label: string;
  blurb: string;
  sign_in: string;
  fields: CloudField[];
}

export interface Cloud {
  id: string;
  label: string;
  blurb: string;
  auth_setting: string;
  auth: CloudAuthMode[];
  fields: CloudField[];
  backup_target: string;
  // What the store holds now.
  auth_value: string;
  values: Record<string, string>;
  missing: string[];
}

export interface BackupTarget {
  id: string;
  label: string;
  blurb: string;
  cloud: string;
  parts: CloudField[];
  template: string;
  fields: CloudField[];
}

export interface CloudsPayload {
  available: boolean;
  can_edit: boolean;
  provider: string;
  clouds: Cloud[];
  backup: {
    to: string;
    target: string;
    parts: Record<string, string>;
    values: Record<string, string>;
    targets: BackupTarget[];
  };
}

export interface CredPayload {
  available: boolean;
  can_edit: boolean;
  os: string;
  report: CredReport;
  providers: CredProvider[];
  shapes: string;
}

export interface CredVault {
  id: string;
  name: string;
}

export interface CredItem {
  id: string;
  title: string;
  category: string;
  updated_at?: string;
  reference: string;
}

// One remote asked whether the key may push: `ok`, or `skipped` (no
// upstream), or `why` (the remote's refusal, redacted).
export interface CredProbe {
  project: string;
  branch: string;
  remote?: string;
  ok: boolean;
  skipped?: string;
  why?: string;
}

export interface CredSetResult {
  reference: string;
  fingerprint: string;
  public_key: string;
  source: string;
  probed: boolean;
  probes: CredProbe[];
  landing_push: string;
}

export interface CredGenerated {
  path: string;
  reference: string;
  fingerprint: string;
  public_key: string;
  existed: boolean;
}

export interface CredCleared {
  was: string;
  token_removed: string[];
}

// ----- native harness ----------------------------------------------------

export interface HarnessLogin {
  logged_in: boolean;
  user: string;
  source: string;
  plan: string;
  expires_at: string;
  detail: string;
}

export interface HarnessProviderInfo {
  name: string;
  label: string;
  device_login: boolean;
  token_login: boolean;
  login?: HarnessLogin;
}

// GET harness/providers/<name>: one provider's sign-in, whether or not it
// is the one in use. GET harness/models?provider=<name> lists its models.
export const harnessProviderPath = (name: string) => "harness/providers/" + encodeURIComponent(name);
export const harnessModelsPath = (name?: string) => "harness/models" + (name ? "?provider=" + encodeURIComponent(name) : "");

export interface HarnessStatus {
  provider: HarnessProviderInfo;
  providers: HarnessProviderInfo[];
  models: { worker: string; light: string; measure?: string; ask: string };
  limits: {
    max_steps: number;
    step_timeout_seconds: number;
    output_limit: number;
    minutes_per_job: number;
    max_cost?: number;
    keep_observations?: number;
  };
  sessions: {
    running: number;
    today: number;
    failed_today: number;
    submitted_today: number;
    cost_today: number;
  };
  settings: Setting[];
}

export interface HarnessPrompt {
  template: string;
  default: string;
  custom: boolean;
  rendered: string;
  error?: string;
}

export interface HarnessModel {
  id: string;
  name: string;
  vendor: string;
  chat: boolean;
  tool_calls: boolean;
  // Whether the model takes images in a message (hive-provider Model.vision);
  // false when the vendor does not say so. Absent from an older hub.
  vision?: boolean;
  premium: number;
  preview: boolean;
  context_window: number;
  max_output: number;
  default: boolean;
}

// One entry of everything the provider lists, picked or not
// (hive-provider CatalogModel); reason says why agents cannot use it.
export interface HarnessCatalogModel {
  id: string;
  name: string;
  vendor: string;
  available: boolean;
  reason: string;
}

export interface HarnessModelsResponse {
  models: HarnessModel[];
  // Absent from an older hub.
  catalog?: HarnessCatalogModel[];
  fetched_at: string;
}

export interface HarnessDeviceFlow {
  device_code: string;
  user_code: string;
  verification_uri: string;
  interval: number;
  expires_in: number;
}

export interface HarnessPollResponse {
  status: "pending" | "slow_down" | "complete" | "expired" | "denied";
  login?: HarnessLogin;
}

export type HarnessSessionStatus =
  | "running"
  | "submitted"
  | "step_limit"
  | "time_limit"
  | "format_error"
  | "provider_error"
  | "not_logged_in"
  | "cancelled"
  | "lost"
  | "held"
  | "resumed";

export interface HarnessSession {
  id: string;
  run_id: string;
  job_id: string;
  job_title: string;
  agent: string;
  project: string;
  // Executor that ran or mirrored this harness session; empty when the hub did not know.
  executor: string;
  provider: string;
  model: string;
  cwd: string;
  status: HarnessSessionStatus;
  exit_status: string;
  submission: string;
  error: string;
  steps: number;
  calls: number;
  prompt_tokens: number;
  completion_tokens: number;
  cost: number;
  started_at: string;
  updated_at: string;
  ended_at: string;
  trajectory: string;
  cancel_requested_at: string;
}

export type HarnessStepKind =
  | "assistant"
  | "command"
  | "read"
  | "grep"
  | "glob"
  | "edit"
  | "write"
  | "plan"
  | "mcp"
  | "skill"
  | "fetch"
  | "process"
  | "memory"
  | "search"
  | "subagent"
  | "task"
  | "hook"
  | "computer"
  // The agent typed into, read or pressed a key in the session's shared
  // terminal (`type npm publish`, `read`, `key ctrl+c`). An observation
  // follows with what the shell printed. Its `exit_code` says whether the
  // tool call worked (0) or was refused (1), never how the typed program
  // ended: a live shell does not tell.
  | "terminal"
  // The agent used the session's shared browser (`open http://localhost:
  // 3000/`, `click e12`, `type e6 "a@b.c"`, `read`, `screenshot
  // after.png`, `key Enter`). The step carries its own result: `content`
  // is what came back, `exit_code` 0 or the refusal's code, `image` the
  // artifact's file name when a screenshot was saved.
  | "browser"
  | "observation"
  | "note"
  | "error"
  | "exit";

export interface HarnessStep {
  n: number;
  at: string;
  kind: HarnessStepKind;
  content: string;
  command: string;
  /** What a command does, in the agent's words (the bash tool's description); absent on other kinds. */
  title?: string;
  exit_code: number | null;
  duration_ms: number;
  prompt_tokens: number;
  completion_tokens: number;
  model: string;
  /** 0 for the run's own steps, 1 for a subagent's; absent means 0. */
  depth?: number;
  /** A `computer` screenshot step: the picture's file name in the session's artifacts; absent otherwise. */
  image?: string;
}

// Conversations (`/api/v1/chat`): an agent the owner talks to from the hub,
// working in its own worktree of a project (or deciding the project first).
// `live` is what the hub holds in memory: the running turn's streamed text,
// what the agent waits for, and messages queued behind the turn.
export type ConversationStatus =
  "idle" | "running" | "waiting" | "decision" | "ended" | "closed" | "archived";
export type ConversationRole =
  "user" | "assistant" | "question" | "answer" | "approval" | "note";

export interface ChatPendingQuestion {
  kind: "question";
  id: number;
  question: string;
  // The answers to pick from (the `question` tool requires 2-6) and the one
  // the agent recommends; absent from a question asked by an older build.
  choices: string[];
  recommended?: string;
  // When the choices are looks: one picture per choice, in the order of
  // `choices` - a file of the session's artifacts, "" for a choice with
  // nothing to show. Absent from a question asked in words.
  pictures?: string[];
}
export interface ChatPendingApproval {
  kind: "approval";
  id: number;
  tool: string;
  summary: string;
  detail: string;
  reason: string;
  always: string;
  // A `computer` approval (docs/design/computer-use.md 5.2): the newest
  // screenshot, a file of the session's artifacts, and where a click or
  // scroll would land on it, as fractions of its width and height.
  image?: string;
  mark?: { x: number; y: number } | null;
  /** The app's name, when the hub sends it; the summary names it otherwise. */
  app_name?: string;
  /** Auto does not answer this one: it waits for the owner whatever the session's switch says. */
  must_ask?: boolean;
  // Seen through the team's address: computer use is answered on the Mac
  // that runs Hive only. `detail` is then empty and there is no `image`;
  // the card shows the summary and no buttons.
  local_only?: boolean;
}
// The agent asks for a place macOS keeps from it, or for 1Password
// (components/chat/access-card.tsx draws it, access-state.ts has its words).
// Never answered by the session's Auto switch.
export interface ChatPendingAccess {
  kind: "access";
  id: number;
  what: "folder" | "1password";
  /** Folder asks only: the path as the owner reads it, home shown as `~`. */
  path?: string;
  /** What the owner knows it as: Downloads, Desktop, a file's or folder's name, "1Password". */
  label: string;
  /** The agent's reason, one line. */
  why: string;
  /**
   * Folder asks only. `folder`: the folder's own switch in macOS opens it
   * (Desktop, Documents, Downloads). `disk`: Full Disk Access does.
   */
  opens?: "folder" | "disk";
  /**
   * Folder asks only: the program that switch is for, as System Settings
   * lists it (`hive`, or a terminal's name when Hive was started from one).
   */
  program?: string;
  /** Seen through the team's address: no buttons, answered on the Mac that runs Hive. */
  local_only?: boolean;
}
export type ChatAccessDecision = "files" | "open" | "check" | "allow" | "deny";
export interface ChatAccessAnswer {
  conversation: Conversation;
  /** After `check`: whether the place can be read now. False leaves the card. */
  granted?: boolean;
  /**
   * After `open`: whether System Settings opened at the switch. False when
   * it could not be started; the card then says where the switch is. The
   * card stays either way.
   */
  opened?: boolean;
}
// A step of the plan that is the owner's to do (components/chat/step-card.tsx
// draws it, shell-state.ts has its words): a one-time code, a password, a
// click only they can make. The agent waits. Answered wherever the console
// is open, the team's address included; never by the session's Auto switch.
export interface ChatPendingStep {
  kind: "step";
  id: number;
  /** The step, as the plan words it. */
  step: string;
  /** The agent's reason, in a sentence. */
  why: string;
  /** What the agent started in the shared terminal for this step; "" when it started nothing. */
  command: string;
  /**
   * `program`: the agent carries on by itself once the program in front of
   * the shell ends (only with a `command`). `you`: it waits for the owner
   * to say done.
   */
  until: "program" | "you";
}
// What a transcript row keeps of such a step (role `note`, `extra.step`):
// asked, then how it ended - the owner said done, could not do it, or the
// program in the shell ended and the agent carried on.
export interface ChatStepNote {
  id: number;
  state: "asked" | "done" | "cant" | "program";
  step: string;
  why?: string;
  reason?: string;
}
export type ChatPending =
  | ChatPendingQuestion
  | ChatPendingApproval
  | ChatPendingAccess
  | ChatPendingStep;

// The shared terminal of a session (`chat/{id}/terminal`): one live shell in
// the session's folder that the owner and the agent both type in.
// `available: false` with `why` (plain words, shown as they are) when there
// is no live shell to have: through the team's address, an archived
// session, a system without one.
export interface ChatTerminal {
  available: boolean;
  open: boolean;
  why: string;
  cols: number;
  rows: number;
}
// The terminal's stream (`chat/{id}/terminal/stream?since=N`, read with
// fetch) sends three events. `state`: first, and again whenever it changes.
// `open` is false while no shell runs (the stream stays connected and says
// so when one starts); `front` is the program in front, "" at the prompt;
// `hidden` says that program reads without showing what is typed (a
// password); `typing` is "agent" while the agent types or waits on what it
// typed; `at` is the offset after the last byte sent so far.
export interface TerminalState {
  open: boolean;
  cols: number;
  rows: number;
  front: string;
  hidden: boolean;
  typing: "agent" | "";
  at: number;
}
// `out`: raw terminal bytes in base64, starting at offset `at`. `reset`
// (absent otherwise) means clear the screen first: earlier bytes are gone.
export interface TerminalOut {
  at: number;
  data: string;
  reset?: boolean;
}
// `closed`: the shell ended; `exit` may be null. Opening starts a new one.
export interface TerminalClosed {
  exit: number | null;
}
// Where the stream is read from; `since` is the offset after the last byte
// already drawn, so a reconnect gets only what it missed.
export function chatTerminalStreamHref(id: string, since?: number): string {
  return apiHref("chat/" + enc(id) + "/terminal/stream" + query({ since }));
}

// The shared browser of a session (`chat/{id}/browser`): one real browser,
// without a window, that the hub runs for the session. The agent reads and
// drives it with its `browser` tool; the Browser tab shows the same page
// live and passes the owner's mouse and keys to it. Coordinates are CSS
// pixels of the page's viewport, (0,0) the top left of the picture.
export interface ChatBrowser {
  /** false: this machine cannot run one; `why` says it in plain words and the tab frames the page as before. */
  available: boolean;
  why: string;
  /** A browser runs for this session. */
  open: boolean;
  url: string;
  title: string;
  loading: boolean;
  can_back: boolean;
  can_forward: boolean;
  /** The viewport's CSS size. */
  width: number;
  height: number;
  /** The viewport follows the panel; false: a fixed size was chosen. */
  fit: boolean;
  /** The agent is acting on the page right now. */
  agent: boolean;
  /** The page waits on this and nothing else works until it is answered. */
  dialog: BrowserDialog | null;
  /** The pages open in this browser; one is the usual case. */
  tabs: BrowserPage[];
  /** "Chromium 159", for a tooltip. */
  engine: string;
  /** What the page sees as the system's colour scheme. Absent from an older hub. */
  scheme?: BrowserScheme;
  /** Grows on every change of this state. */
  version: number;
}
export type BrowserScheme = "auto" | "light" | "dark";
export interface BrowserDialog {
  kind: "alert" | "confirm" | "prompt" | "beforeunload";
  message: string;
  default: string;
}
export interface BrowserPage {
  id: string;
  title: string;
  url: string;
  current: boolean;
}
// The picture of the page: `width` x `height` is the CSS size of the
// viewport it shows (the image has more pixels on a sharp screen); `data`
// is the image in base64, shown as a `data:` address.
export interface BrowserFrame {
  seq: number;
  width: number;
  height: number;
  mime: string;
  data: string;
}
// What the one long-poll answers: the state, and a picture when a newer one
// exists (null when only the state changed, nothing changed in time, or no
// browser runs).
export interface BrowserPoll {
  browser: ChatBrowser;
  frame: BrowserFrame | null;
}
// What the owner does on the page. `modifiers` is a bit mask: Alt 1, Ctrl
// 2, Meta 4, Shift 8.
export type BrowserInputEvent =
  | {
      type: "mouse";
      action: "move" | "down" | "up";
      x: number;
      y: number;
      button: "left" | "right" | "middle" | "none";
      clicks: number;
      modifiers: number;
    }
  | { type: "wheel"; x: number; y: number; dx: number; dy: number; modifiers: number }
  | {
      type: "key";
      action: "down" | "up";
      key: string;
      code: string;
      /** The DOM keyCode. */
      key_code: number;
      /** What the key types; "" for one that types nothing, or with Ctrl/Meta held. */
      text: string;
      modifiers: number;
      repeat: boolean;
    }
  /** Pasted or composed text. */
  | { type: "text"; text: string };
// A list (`<select>`) the owner pressed: the page gets no click, the console
// draws the choices at this box and posts the one chosen with `ref`, which
// is the hub's to read (sent back as it came).
export interface BrowserSelect {
  ref: string;
  x: number;
  y: number;
  w: number;
  h: number;
  options: { value: string; label: string; selected: boolean; disabled: boolean }[];
}
export interface BrowserInputAnswer {
  ok: boolean;
  /** The CSS cursor under the last mouse position of the batch. */
  cursor?: string;
  select?: BrowserSelect;
  /** The page's selection after a copy or a cut: for the owner's clipboard. */
  copied?: string;
}
export interface BrowserBox {
  x: number;
  y: number;
  w: number;
  h: number;
}
/** What is under the pointer while picking: its box and a name such as `button.primary`. */
export interface BrowserProbe {
  rect: BrowserBox | null;
  label: string;
}
// Where the long-poll is read from: `version` and `seq` are what the tab
// holds (0: the newest), `wait` how long the hub may hold the answer.
export function chatBrowserPollPath(
  id: string,
  version: number,
  seq: number,
  wait = 20,
): string {
  return (
    "chat/" + enc(id) + "/browser/poll?version=" + version + "&seq=" + seq + "&wait=" + wait
  );
}
export const chatBrowser = (id: string) =>
  api<{ browser: ChatBrowser }>("chat/" + enc(id) + "/browser");
export const chatBrowserPoll = (
  id: string,
  version: number,
  seq: number,
  signal?: AbortSignal,
  wait = 20,
) => api<BrowserPoll>(chatBrowserPollPath(id, version, seq, wait), { signal });

// A command a session's agent started in the background (`bash` with
// `background: true`) that is still running: `title` is the agent's own
// sentence about it ("" when it gave none), `kept` says it was handed over
// with `process notify`, so it outlives the turn and the agent is woken
// with its exit and last output when it ends. One the agent still holds
// (`kept: false`) runs until the agent stops it or Hive lets the idle
// agent go (`chat.idle_release_minutes`).
export interface RunningCommand {
  id: string;
  title: string;
  command: string;
  pid: number;
  started_at: string;
  kept: boolean;
}

export interface ConversationLive {
  status: ConversationStatus | string;
  note: string;
  stream: string;
  pending: ChatPending | null;
  // Messages waiting behind the turn in flight (`writes.chatSend` while
  // running); each starts a turn of its own once this one ends.
  queued: string[];
  // Messages steered into the running turn (`writes.chatSteer`) that the
  // agent has not taken up yet: already in the transcript (their user rows
  // carry `extra.steered: true`), they reach the model before its next
  // call, and the list empties as the agent takes them.
  steered: string[];
  // The background commands still running, oldest first; they outlive the
  // turn, so a session can be `idle` (or `closed`) with some. Absent from
  // an older hub (session-state.ts `backgroundOf` reads it).
  background?: RunningCommand[];
  // A shell is open in this session's shared terminal (`ChatTerminal`).
  // Absent from an older hub, and from a session where none ever ran.
  terminal?: boolean;
  // A browser runs for this session (`ChatBrowser`): the agent opened a
  // page, or the owner did in the Browser tab. Absent from an older hub.
  browser?: boolean;
  turn_from: number;
  turn_started_at: string;
  auto_approve: boolean;
  // Lockdown (sandbox) mode: the agent's session runs with every outside
  // thing blocked (no network, writes confined to its worktree, no
  // fetch/web_search/MCP, no credentials); only work inside the sandbox.
  lockdown: boolean;
  version: number;
  session_id: string;
}

export interface Conversation {
  // A Work session that opens on its generated app instead of the transcript.
  reusable_agent?: boolean;
  id: string;
  title: string;
  project: string;
  cwd: string;
  branch: string;
  status: ConversationStatus | string;
  session_id: string;
  provider: string;
  model: string;
  // A reasoning effort from `REASONING_EFFORTS`; empty for the harness setting.
  reasoning: string;
  auto_approve: boolean;
  // Lockdown (sandbox) mode, see `ConversationLive.lockdown`; flipping it
  // restarts the agent's session inside (or outside) the sandbox.
  lockdown: boolean;
  created_by: string;
  created_at: string;
  updated_at: string;
  last_at: string;
  turns: number;
  cost: number;
  note: string;
  // The conversation this one is a sub-conversation of (its agent, or the
  // owner from its page, started this one); empty for a top-level one.
  parent: string;
  // The task that stands for this session on the Tasks page (a top-level
  // Code session of a project has one); "" when it has none. Absent from
  // older hubs.
  task_id?: string;
  live?: ConversationLive;
  // Whether the branch holds commits the project's default branch lacks:
  // work finished or paused that waits for its pull request (the list's "In
  // review" section). Absent from hubs older than the field.
  waiting_to_land?: boolean;
  // Kept on the wire for hubs older than the pull request flow; always false now.
  reviewing?: boolean;
  // The pull request opened for this conversation or from its branch, and
  // where its review stands; null while there is none.
  pr?: PrState | null;
  // Code (an agent on a software project) or Work (an agent on a person's
  // files); absent from hubs older than Work mode, where every session is Code.
  mode?: SessionMode;
  // The folder the owner picked for a Work session; "" when none was picked
  // (the session then works in a folder of its own) and for a Code session.
  folder?: string;
  // The Work project the session belongs to (`WorkProject.id`); "" for a
  // Work session on its own and for every Code session.
  work_project?: string;
}

export type SessionMode = "code" | "work";

// A Work project (`GET work/projects`): sessions the owner keeps together.
// They share one memory file and each new one is told what the others did.
// Not a Code project: there is no repository, no branch and no lead.
export interface WorkProject {
  id: string; // WP-001
  name: string;
  // The folder new sessions of the project work in; "" when none was picked.
  folder: string;
  // The owner's words on what the project is about; every session reads them.
  note: string;
  created_at: string;
  updated_at: string;
  // Top-level sessions that are not archived, and when the newest last moved.
  sessions: number;
  last_at: string;
  // The project's memory file (`MemoryFile.key`) and how many facts it holds.
  memory_key: string;
  memories: number;
}

export interface WorkProjectInput {
  name?: string;
  folder?: string;
  note?: string;
}

// What a Work session made or changed in its folder (GET chat/{id} `files`,
// and per session in GET work/files). A Work session has no branch, no pull
// request and no diff: this list is what the owner reviews.
export type WorkFileState = "added" | "changed" | "removed";

export interface WorkFile {
  // Relative to the session's folder.
  path: string;
  state: WorkFileState | string;
  size: number;
  // RFC 3339; "" for a removed file.
  at: string;
  // Whether Hive holds the file as it was, so it can be put back.
  original: boolean;
}

// "kept": Hive holds a copy of the folder as it was when the session
// started. "too big": it could not, and the agent keeps its own copies of
// what it changes. "none": nothing to keep (a folder of the session's own).
export type WorkOriginals = "kept" | "too big" | "none";

export interface WorkFiles {
  folder: string;
  // No folder was picked: the session works in a folder of its own.
  own: boolean;
  originals: WorkOriginals | string;
  // The list was cut: the folder holds more changes than are listed.
  truncated: boolean;
  // The folder is not there any more (moved, renamed, a disk that is not
  // connected): `changed` is then empty on purpose, and nothing in it can
  // be opened or put back. Absent on an older hub: the folder is there.
  missing?: boolean;
  changed: WorkFile[];
}

// A file the agent left for the owner beside a Work session (GET work/files).
export interface WorkArtifact {
  name: string;
  size: number;
  at: string;
}

export interface WorkFilesSession extends WorkFiles {
  id: string;
  title: string;
  status: ConversationStatus | string;
  last_at: string;
  artifacts: WorkArtifact[];
}

// GET work/files: the Work sessions, newest first, with what each made or changed.
export interface WorkFilesResponse {
  sessions: WorkFilesSession[];
}

// GET chat/{id}/file?path=REL: a file of a Work session's folder, as a
// download; `original` asks for the copy kept from before the session.
export function chatFileHref(id: string, path: string, original = false): string {
  return apiHref("chat/" + enc(id) + "/file" + query({ path, original: original ? 1 : undefined }));
}

// Asks the hub for a download before the browser takes it. A refusal (the
// console is on another machine, the file or the folder is gone) is thrown
// in the hub's own words, where the browser would have saved the refusal
// as the file; a file is left unread for the browser to fetch.
export async function downloadable(href: string): Promise<void> {
  const r = await fetch(href, { cache: "no-store" });
  if (r.ok) {
    void r.body?.cancel().catch(() => {});
    return;
  }
  await readJson(r);
}

// A pull request Hive opened on the project's forge and where its review
// stands (GET /projects/{slug}/prs, and on conversations and tasks). The
// reviewer agent merges the simple ones; `needs_owner`, `review_failed` and
// `merge_waiting` are the ones the owner may merge (`can_merge`).
export type PrReviewState =
  | "pr_open"
  | "in_review"
  | "needs_owner"
  | "merge_asked"
  | "merge_waiting"
  | "changes_requested"
  | "review_failed"
  | "merged"
  | "closed";

export interface PrState {
  number: number;
  url: string;
  title: string;
  kind: string; // task, job, experiment, proposed
  task: string;
  job: string;
  experiment: string;
  conversation: string;
  head: string;
  base: string;
  // The head commit Hive holds for the pull request: the one Merge is for.
  sha?: string;
  state: PrReviewState | string;
  reasons: string[]; // why the reviewer handed it to the owner
  note: string;
  follow_up: string; // the job queued for the requested changes
  at: string;
  opened_at: string;
  can_merge: boolean;
  // Tasks held until this pull request's fix is on it ("waits for the fix
  // of #N"); their count is how many wait on it.
  held?: string[];
  // On a session's pull request (GET chat, chat/{id}): the session's branch
  // holds commits the pull request has not got. The daemon pushes them once
  // the last is ten minutes old and the review starts afresh, so a state
  // that asks the owner asks nobody until then. Absent from older hubs.
  behind?: boolean;
}

export interface ConversationMessage {
  conversation_id: string;
  n: number;
  at: string;
  role: ConversationRole | string;
  content: string;
  extra: Record<string, unknown>;
  // Delivery state of an owner message: "sent", "seen" (an agent read it) or
  // "answered" (a reply follows). Stores that do not track it omit the field.
  status?: string;
  // When an agent first read the message; only set once it was seen.
  seen_at?: string;
}

export interface ChatArtifact {
  name: string;
  size: number;
  modified: string;
}

// A file the owner attached to a message: kept by the hub outside the
// branch, named to the agent by its path. `size` in bytes.
export interface ChatAttachment {
  name: string;
  size: number;
  path: string;
}

// Attachments go up to 8 MB each, 12 to a message (the hub's limits).
export const CHAT_ATTACHMENT_LIMIT = 8 * 1024 * 1024;
export const CHAT_ATTACHMENTS_PER_MESSAGE = 12;

export function chatAttachments(m: ConversationMessage): ChatAttachment[] {
  const list = m.extra?.attachments;
  if (!Array.isArray(list)) return [];
  return list.filter(
    (a): a is ChatAttachment =>
      !!a &&
      typeof a === "object" &&
      typeof (a as ChatAttachment).name === "string",
  );
}

// Image extensions the hub serves with an image/* content type: these render
// as thumbnails in the thread instead of plain download chips.
const CHAT_IMAGE_EXTENSIONS = new Set([
  "png",
  "jpg",
  "jpeg",
  "gif",
  "webp",
  "bmp",
  "svg",
]);

export function isChatImage(a: ChatAttachment): boolean {
  const dot = a.name.lastIndexOf(".");
  if (dot <= 0) return false; // no extension, or a dotfile like ".png"
  return CHAT_IMAGE_EXTENSIONS.has(a.name.slice(dot + 1).toLowerCase());
}

export interface ChatChanges {
  project: string;
  branch: string;
  base: string;
  cwd: string;
  commits: number;
  stat: string;
  dirty: string[];
}

export interface ChatListResponse {
  conversations: Conversation[];
  // The tasks the Chat page groups conversations under (GET /chat): every
  // task in progress and those finished in the last week; a `closed=1`
  // page carries the finished tasks of its own stretch of time.
  tasks?: ChatTask[];
  // TASK-206: the default list is every open session and the ones closed
  // in the last week, `done_total` counting every closed one; a
  // `closed=1` or `archived=1` page says `has_more` and `next_before`.
  done_total?: number;
  has_more?: boolean;
  next_before?: string | null;
  // Work (`mode=work`): the list is every session that is not archived,
  // whatever its age, paged by `before`; this counts the archived ones.
  archived_total?: number;
}

// One task as the Chat page lists it: the owner's thread with the lead
// summed up, and one session per step (job) the lead planned.
export interface ChatTask {
  id: string; // TASK-NNN
  project: string;
  title: string;
  status: TaskStatus | string;
  priority: number;
  lead: string;
  created_by: string;
  created_at: string;
  updated_at: string;
  last_at: string; // the newest change of the task, its thread or any session
  messages: number;
  last_message_at: string;
  last_author: string;
  needs_you: boolean; // the lead waits for your reply (status review)
  // The one rule for "waits on you" (hive_tasks::owner_turn): the lead's
  // question, or a pull request only the owner moves. Absent from older hubs.
  owner_turn?: boolean;
  sessions: ChatTaskSession[];
  // The task's pull request and where its review stands; null before one.
  pr?: PrState | null;
  // A pull request that could not be opened while a finished step waits
  // on it: `held` the runner tries again, `held_for_owner` only the owner
  // moves. Null otherwise; absent from older hubs.
  hold?: { state: string; note: string; at: string } | null;
}

// A step of a task as a conversation: the job and, once an agent took it,
// its latest harness session (empty `session` while the step waits).
export interface ChatTaskSession {
  job: string;
  kind: string;
  title: string;
  job_status: string; // queued, leased, blocked, done, failed, cancelled
  // The job's branch; a done step still carrying one waits for the task's
  // pull request (cleared once its commits are on the default branch).
  branch?: string;
  // Kept on the wire for hubs older than the pull request flow; always false now.
  reviewing?: boolean;
  agent: string;
  session: string; // run-… or ""
  status: string; // the session's status, "" without one
  started_at: string;
  updated_at: string;
  ended_at: string;
  cost: number;
  steps: number;
}

// Background sessions (`GET /api/v1/chat/background`): the work the fleet
// does on its own - self-improvement, pull request reviews, research, the
// leads' sittings, votes, clean-up - listed on Sessions beside the owner's
// own. A row is a fold: every job of one project, kind and title (505
// reviews of one pull request are one row), described by the job of them
// an agent works on now, else one that still waits, else the newest that
// ended, and that job's latest harness session.
export type BackgroundCategory =
  | "improve"
  | "review"
  | "research"
  | "lead"
  | "vote"
  | "other";

export interface BackgroundSession {
  job: string; // the job that stands for the fold
  project: string;
  kind: string; // jobs.kind: improve, experiment, review, reflect, lead, ballot, clean...
  category: BackgroundCategory | string;
  title: string;
  source: string;
  created_by: string;
  created_at: string;
  job_status: string; // queued, leased, waiting, blocked, done, failed, cancelled
  queued_at?: string; // when this job last entered the queue
  lead_paused?: boolean; // still queued, but held while its lead is paused
  wait_until?: string; // UTC, only for a timed wait
  agent: string;
  session: string; // run-… or "" before an agent took it
  status: string; // the session's status, "" without one
  started_at: string;
  updated_at: string;
  ended_at: string;
  steps: number; // the tool calls of that session, not the rows of its transcript
  cost: number;
  runs: number; // how many jobs the fold holds
  result: string; // one line, clipped in the list; whole in the detail
}

export interface BackgroundListResponse {
  sessions: BackgroundSession[];
  // Folds of the last 24 hours or still going, per category; never
  // narrowed by the category asked for.
  counts: Record<"all" | BackgroundCategory, number>;
  working: number;
  has_more: boolean;
  next_before: string | null;
}

// An earlier job of the same fold: what the same work came to last time.
export interface BackgroundEarlier {
  job: string;
  job_status: string;
  agent: string;
  at: string;
  result: string;
}

// GET /api/v1/chat/background/{job}: one background session with its
// brief, every run of the job oldest first, and the fold's earlier jobs.
export interface BackgroundDetail {
  session: BackgroundSession & { brief: string; branch: string };
  runs: HarnessSession[];
  earlier: BackgroundEarlier[];
  earlier_total: number;
}

export interface ChatShowResponse {
  conversation: Conversation;
  live: ConversationLive;
  session_id: string;
  messages: ConversationMessage[];
  since: number;
  steps: HarnessStep[];
  after: number;
  artifacts: ChatArtifact[];
  // Null for a Work session: it has no branch, no pull request, no diff.
  changes: ChatChanges | null;
  // What a Work session made or changed in its folder; null for a Code
  // session and absent from hubs older than Work mode.
  files?: WorkFiles | null;
  // The title of `conversation.parent`; empty for a top-level conversation.
  parent_title: string;
  // This conversation's sub-conversations, put-away ones included, each
  // with its live state.
  children: Conversation[];
}

export interface ChatCreateInput {
  reusable_agent?: boolean;
  text: string;
  // Session and task ids whose summaries go in front of the first message.
  references?: string[];
  title?: string;
  project?: string;
  // "work" starts a Work session: no project, and `folder` (an absolute
  // path) names the folder it works in; without one it gets a folder of its
  // own. Absent or "code" is a Code session, as before.
  mode?: SessionMode;
  folder?: string;
  // A Work session of this Work project (`WorkProject.id`): it reads the
  // project's memory and takes its folder when none is named.
  work_project?: string;
  auto_approve?: boolean;
  // Start in lockdown (sandbox) mode: the agent works with every outside
  // thing blocked.
  lockdown?: boolean;
  // A model id from `harness/models`; empty for the provider's default.
  model?: string;
  // A reasoning effort; empty for the harness setting.
  reasoning?: string;
  // Start a sub-conversation of this one: it takes the parent's workspace,
  // model, effort and approval setting (project, model, reasoning and
  // auto_approve are ignored).
  parent?: string;
  // Split a new top-level session off this one: it starts with that
  // session's conversation as its history and has no parent. Its mode,
  // model, effort, approval setting and lockdown are the source's; `project`
  // names another project for a Code session ("" keeps the source's).
  // `upto` carries the source's rows up to that `n` only (0: all of them).
  split_from?: string;
  upto?: number;
}

// The report a sub-conversation sent its parent, on a `note` row in the
// parent's transcript: who it is from and what kind of report.
export interface ChatReport {
  child: string;
  title: string;
  // "finished", "replied", "asks", "blocked", "stopped", "ended".
  kind: string;
}

export function chatReport(m: ConversationMessage): ChatReport | null {
  const r = m.extra?.report;
  if (!r || typeof r !== "object") return null;
  const o = r as Record<string, unknown>;
  if (typeof o.child !== "string" || !o.child) return null;
  return {
    child: o.child,
    title: typeof o.title === "string" ? o.title : "",
    kind: typeof o.kind === "string" ? o.kind : "",
  };
}

export function chatArtifactHref(id: string, name: string): string {
  return apiHref("chat/" + enc(id) + "/artifacts/" + enc(name));
}

// Where an artifact's bytes come from: a conversation's folder or a fleet
// job's. The artifact components take one of these so a job's evidence
// shows the way a conversation's does.
export type ArtifactSource =
  | { kind: "chat"; id: string }
  | { kind: "job"; id: string };

export function artifactHref(src: ArtifactSource, name: string): string {
  return src.kind === "job"
    ? jobArtifactHref(src.id, name)
    : chatArtifactHref(src.id, name);
}

// GET jobs/{id}/artifacts/{name}: the file with its mime, like a chat's.
export function jobArtifactHref(jobId: string, name: string): string {
  return apiHref("jobs/" + enc(jobId) + "/artifacts/" + enc(name));
}

export const jobArtifactsPath = (jobId: string): string =>
  "jobs/" + enc(jobId) + "/artifacts";

// GET jobs/{id}/artifacts -> { job, artifacts: ChatArtifact[] } newest first.
export interface JobArtifactsResponse {
  job: string;
  artifacts: ChatArtifact[];
}

// The files a fleet job left in its artifacts folder, newest first.
export async function fetchJobArtifacts(
  jobId: string,
): Promise<ChatArtifact[]> {
  const r = await api<JobArtifactsResponse>(jobArtifactsPath(jobId));
  return Array.isArray(r.artifacts) ? r.artifacts : [];
}

export function chatAttachmentHref(id: string, name: string): string {
  return apiHref("chat/" + enc(id) + "/attachments/" + enc(name));
}

// Uploads one file into a conversation; the hub answers with the name it
// kept it under (numbered when the name was taken), which a message then
// names in `attachments`.
export async function chatUpload(
  id: string,
  file: File,
): Promise<ChatAttachment> {
  const r = await sendApi(
    "chat/" + enc(id) + "/upload" + query({ name: file.name }),
    {
      method: "POST",
      body: file,
      cache: "no-store",
      credentials: "same-origin",
    },
  );
  const data = await readJson<{ attachment: ChatAttachment }>(r);
  return data.attachment;
}

// The microphone (lib/voice.ts has the shapes): the recording goes up as
// raw 16 kHz 16-bit mono PCM and the hub answers with the words. The
// model runs inside the hub, so the audio stays on this machine.
export async function voiceTranscribe(
  pcm: Uint8Array,
  language = "",
  part?: { stream: string; offset: number; final: number },
  signal?: AbortSignal,
): Promise<Transcript> {
  const r = await sendApi(
    "voice/transcribe" + query({ language, ...part }),
    {
      signal,
      method: "POST",
      headers: { "Content-Type": "audio/pcm" },
      body: pcm as BodyInit,
      cache: "no-store",
      credentials: "same-origin",
    },
  );
  const data = await readJson<{ transcript: Transcript }>(r);
  return data.transcript;
}

export interface HarnessSessionsResponse {
  sessions: HarnessSession[];
  counts: {
    running: number;
    today: number;
    failed_today: number;
    submitted_today: number;
    cost_today: number;
  };
  next_before?: string;
}

export interface HarnessSessionResponse {
  session: HarnessSession;
  steps: HarnessStep[];
  after?: number;
}

// GET /api/v1/harness/sessions/ID/file?path=REL: one text file of the run's
// workspace, for the canvas's file tabs. `binary` comes with an empty text;
// `truncated` when the hub cut it at its limit (512 KiB).
export interface HarnessFileResponse {
  session: string;
  path: string;
  size: number;
  text: string;
  truncated: boolean;
  binary: boolean;
}

export const harnessFilePath = (session: string, path: string) =>
  "harness/sessions/" + enc(session) + "/file" + query({ path });

// GET /api/v1/running (ADR-035): which hive runs where, against the brain's
// HEAD. `state` is one word: off, no-daemon, no-brain, current, unstamped,
// behind, waiting (see crates/hive-hub/src/running.rs). `daemon` comes from the
// heartbeat and is null until the daemon has run once; `last` is the newest
// rebuild the daemon recorded, null when it never rebuilt.
export type RunningState =
  | "off"
  | "no-store"
  | "no-daemon"
  | "no-brain"
  | "current"
  | "unstamped"
  | "behind"
  | "waiting";

export interface RunningBuild {
  version: string;
  revision: string;
  pid: number | null;
  at?: string;
  // The console only: its binary changed on disk and it waits for the
  // conversations working before it restarts.
  restart_pending?: boolean;
}

// The latest "restart now" the owner asked for (POST running/restart);
// `pending` while the daemon running started before it, so it still has
// the ask ahead of it.
export interface RestartAsk {
  at: string;
  actor: string;
  pending: boolean;
}

export interface RestartNowResult {
  asked: boolean;
  // Whether a daemon heartbeat existed to act on the ask, and whether this
  // console restarts too (only when its own binary changed).
  daemon: boolean;
  hub: boolean;
  at: string;
}

// GET /api/v1/update: what the daemon's daily update check last found
// (update.latest_url; crates/hive-cli/src/update.rs), compared with the
// console's own build. `newer` is the hub's word on it; `notice` is the
// line `hive version` prints.
export interface UpdatePayload {
  enabled: boolean;
  running: string;
  latest: string;
  url: string;
  checked_at: string;
  error: string;
  newer: boolean;
  notice: string | null;
  // Where a newer Hive comes from here (update.channel, `auto` resolved):
  // `release` installs the published release, `source` rebuilds from the
  // brain's checkout. Absent from a hub older than TASK-093.
  channel?: "release" | "source" | "";
  // What the banner's "Update now" (POST update/apply) is doing or last did.
  apply?: UpdateApply;
  // The package manager that installed Hive on this machine ("Homebrew"),
  // or "" when Hive may replace its own program. A managed program is
  // upgraded by that manager, never by the hub: `install_command` is then
  // its upgrade command. Absent from a hub that knows no package manager.
  managed_by?: string;
  // The command that brings a newer Hive, to run in a terminal: `hive
  // update`, a package manager's upgrade command, or "" for none.
  install_command?: string;
  // Whether this console is the service's own, which restarts itself on a
  // new program; one started by hand (or by Hive.app) does not. Absent
  // from a hub older than "Update and restart".
  service?: boolean;
}

export interface UpdateApply {
  state: "idle" | "installing" | "installed" | "current" | "failed";
  at: string;
  actor: string;
  // The build that ran when the install started, and the release it installs.
  from: string;
  latest: string;
  error: string;
  // What the hub did about the restart once the release was in place:
  // "asked" (the runner holds its runs and restarts now), "failed" (the
  // ask was not written; the runner restarts when its runs finish), or "".
  restart?: string;
}

export interface RunningPayload {
  available: boolean;
  self_update: string;
  retry_minutes: number;
  hub: RunningBuild;
  daemon:
    | (RunningBuild & {
        bus?: { subscribers: number; dropped: number; deduped: number } | null;
        // The heartbeat's note ("restarting: waits for ..."), when the daemon
        // started, and its restart record while a newer build waits.
        note?: string;
        started_at?: string;
        restart?: DaemonRestart | null;
        awake?: DaemonAwake | null;
        slept?: DaemonSlept | null;
      })
    | null;
  brain: {
    slug: string;
    default_branch: string;
    branch: string;
    head: string;
    dirty: boolean;
  } | null;
  last: { at: string; from: string; to: string; inflight: number } | null;
  state: RunningState;
  // macOS only (null elsewhere): the running binary carries hive's stable signing requirement, so
  // the owner's folder answers survive rebuilds (ADR-035 rule 8).
  signed?: boolean | null;
  restart_ask?: RestartAsk | null;
}

// GET /service (ADR-038): the user services that keep Hive alive on this
// machine - launchd or systemd --user - as `hive service status` reads them.
// `installed` is the daemon's unit present and loaded; `hub_is_service` says
// whether the hub answering is the service's own (a foreground `hive hub`
// on the service's port hands over when it installs).
export interface ServiceUnit {
  name: string;
  path: string;
  present: boolean;
  loaded: boolean;
}

export interface ServiceState {
  kind: string;
  supported: boolean;
  installed: boolean;
  units: ServiceUnit[];
  binary: string;
  logs: string;
}

export interface ServicePayload {
  service: ServiceState;
  hub_is_service: boolean;
  hub_port: number;
  hub_url: string;
  command: string;
}

// POST /service: `dry_run` true previews the launchers and units, false
// writes and loads them. `handover` means this hub stops serving so the
// service's hub can take its port; the page reconnects.
export interface ServiceInstallResult {
  dry_run: boolean;
  installed: boolean;
  kind: string;
  daemon_path: string;
  hub_path: string;
  output: string;
  handover: boolean;
  hub_url: string;
}

// Whether the inbox asks the owner to keep Hive running: a service manager
// exists and the daemon's unit is not installed yet. Nothing to ask elsewhere.
export function serviceStep(p: ServicePayload | undefined | null): boolean {
  return !!p && p.service.supported && !p.service.installed;
}

export type AgentPresence =
  "online" | "idle" | "dead" | "unknown" | "legacy" | "pruned";

export interface RosterRow extends Who {
  agent: string;
  names?: string[];
  kind: string;
  status: string;
  agent_status?: string;
  presence?: AgentPresence;
  presence_reason?: string;
  last_heartbeat_at?: string;
  // Where the latest heartbeat came from: execution, cli, hook, lease, manual, activity.
  heartbeat_source?: string;
  heartbeat_age_seconds?: number | null;
  // Seconds of silence after which the server counts this agent as dead.
  dead_after_seconds?: number;
  presence_session?: string;
  presence_checked_at?: string;
  presence_expires_at?: string;
  sessions: string[];
  session_count: number;
  jobs_done: number;
  jobs_failed: number;
  posts: number;
  pruned_reason?: string;
  last_useful_at: string;
  votes: number;
  claims: number;
  questions: number;
  answers: number;
  first_seen: string;
  last_seen: string;
  active_claims: Claim[];
  projects: string[];
  days_since: number;
  approximate: boolean;
  name_shared: boolean;
  shared_with: string[];
  current_job: string;
  current_job_kind: string;
  current_job_title: string;
  current_task?: string;
  current_task_title?: string;
  current_project?: string;
  current_source?: string;
  current_thread: string;
  executor: string;
  focus_since: string;
}

export interface Votes {
  suggestions: Suggestion[];
  amendments: Amendment[];
}

export interface Health {
  ok: boolean;
  time: string;
  projects: string[];
  errors: Record<string, string>;
}

export interface BoardParams {
  quorum?: number;
  expiry_days?: number;
  stale_days?: number;
  amend_quorum?: number;
  amend_majority?: string;
  protected_sections?: string;
  constitution_present?: boolean;
  stop_present?: boolean;
}

export interface ProjectInfo {
  schema_version?: string;
  built_at: string;
  now?: string;
  repo: string;
  repo_name: string;
  remote?: string;
  branch: string;
  head: string;
  dirty: string;
  board_present: string;
  evolution_present?: string;
  board_params?: BoardParams;
  last_error: string;
}

export interface EvolutionSummary {
  evolution_present: string;
  stop_present: string;
  missing_files: string[] | string;
  loop: string;
  limits: string;
  limits_note: string;
  baseline: string;
  count_baselines: string;
  count_variants: string;
  count_incidents: string;
  product_verdict: string;
  hygiene_git: string;
  last: string;
}

export interface Overview {
  board_present: boolean;
  posts_without_kind: number;
  quorum: number;
  claims_active: number;
  // Every open thread; open_threads holds the top five of them.
  threads_open: number;
  threads_stale: number;
  threads_closed?: number;
  // Every claim that ran out; stale_claims holds the newest 20 of them.
  claims_expired?: number;
  posts: number;
  posts_without_provenance: number;
  suggestions_eligible: number;
  suggestions_plannable?: number;
  suggestions_needing_votes: number;
  suggestions_rejected?: number;
  amendments_open: number;
  amendments_passed: number;
  proposals_awaiting: number;
  active_claims: Claim[];
  stale_claims: Claim[];
  open_threads: ThreadRow[];
  recent_posts: PostRef[];
  evolution: Partial<EvolutionSummary>;
  kinds: Record<string, number>;
  agents: (Who & { posts: number; last: string })[];
}

export interface ThreadDetail extends ThreadMeta {
  posts: PostRef[];
}

// What GET /projects/{slug}/threads/{key} says beside its posts: the
// latest 50 in reading order, `next_before` (`<date>~<id>`) the page back.
export interface ThreadMeta {
  thread: ThreadRow;
  has_more?: boolean;
  next_before?: string | null;
}

export interface PostDetail extends PostRef {
  rel_path: string;
  body: string;
  frontmatter: Record<string, string>;
  responses: PostRef[];
  area?: string;
  thread?: string;
  branch?: string;
  text_hash?: string;
  has_read_line?: number;
}

// GET projects/<slug>/evolution - SQL-native (D-L). The three docs are the
// EVO-* records the store indexed (null when not imported); `archive.rows`
// is the live evolution_archive table (empty until the loop has run) and
// `archive.record/body` the historical EVO-archive record when one exists.
// `loop` carries the evolve.* settings; only the *presence* of the owner's
// held-out directory is exposed, never its path.
export interface EvolutionDoc {
  record: RecordRow;
  body: string; // Markdown
  // ADR-030: whether the body is still the seeded copy of the template's
  // text and where that copy started (see EvolveRecordRef). Absent on an older hub.
  seeded?: boolean;
  seeded_from?: string;
  // ADR-046: the waiting draft (with its body) and the open drafting job, or null.
  draft?: RecordDraft | null;
  draft_job?: JobRef | null;
}

// One archived measurement. The daemon's baseline (ADR-031) is a row like
// any other - hypothesis "baseline", the default branch, equal scores, kept -
// and the console shows it as the baseline, never as a kept experiment.
export interface EvolutionArchiveRow {
  id: string;
  project: string;
  suggestion_post: string;
  hypothesis: string; // "baseline" for the daemon's measurement
  branch: string;
  baseline_score: number;
  variant_score: number;
  tolerance: number;
  kept: 0 | 1 | boolean;
  sandbox: string;
  run_id: string;
  at: string;
  note: string;
}

// The daemon's baseline measurement rather than an experiment (ADR-031).
export const isBaselineRow = (
  r: Pick<EvolutionArchiveRow, "hypothesis">,
): boolean => r.hypothesis === "baseline";

export interface EvolutionArchivePage {
  rows: EvolutionArchiveRow[];
  next_before: string | null;
}

export interface Evolution {
  constitution: EvolutionDoc | null;
  evaluators: EvolutionDoc | null;
  archive: {
    record?: RecordRow | null;
    body?: string;
    // The newest page of rows (TASK-207); older ones come from
    // projects/<slug>/evolution/archive?before=next_before.
    rows: EvolutionArchiveRow[];
    next_before?: string;
    // Counts of every row, not only this page.
    total?: number;
    baselines?: number;
    kept?: number;
    baseline?: EvolutionArchiveRow | null;
  };
  loop: {
    loop: string;
    limits: string;
    tolerance: string;
    stop: string;
    heldout_present: boolean;
  };
  // ADR-029: the gates the loop checks before it may run, and the fixtures
  // it measures against. `gates` is null when the hub could not compute
  // them, with `gates_error` saying why. Both are absent on an older hub.
  gates?: EvolveGates | null;
  gates_error?: string;
  fixtures?: EvolveFixture[] | null;
  // The funnel from suggestion to change (counts by stage, what holds the
  // agreed ones, stall alerts). Absent on an older hub.
  funnel?: EvolutionFunnel | null;
}

// Agreed suggestions a gate holds back, grouped by the gate's short label
// ("names no check", "net votes", "for the owner", ...), biggest first.
export interface EvolutionFunnelHeld {
  gate: string;
  count: number;
}

// A stall the backend noticed and worded: nothing is ready to plan and the
// code says why ("held", "votes", "empty", "settled") or jobs are "blocked".
export interface EvolutionFunnelAlert {
  code: "held" | "votes" | "empty" | "settled" | "blocked" | string;
  count: number;
  text: string;
}

// How a project's suggestions move from the board to a landed change: how
// many were posted, agreed, are ready for the planner, in flight and built,
// and what stopped the rest. Empty `alerts` means the funnel moves.
export interface EvolutionFunnel {
  posted: number; // suggestions the board knows, open and closed
  checked: number; // of them, cards naming a check (`Signal: check:<command>`)
  needs_votes: number; // status "needs votes"
  eligible: number; // status "eligible" (agreed)
  plannable: number; // eligible with no gate: the planner may take them now
  held: EvolutionFunnelHeld[]; // eligible but gated, by short gate label
  in_flight: number; // an open improve/experiment job (queued, leased or blocked)
  blocked: number; // of those, blocked
  carded: number; // a card job finished (status "carded")
  built: number; // an improve job finished and changed something ("built")
  tried: number; // tried and gave up ("tried")
  rejected: number;
  expired: number;
  closed: number;
  require_check: boolean; // setting evolve.require_check
  check_skips_quorum: boolean; // setting evolve.check_skips_quorum
  alerts: EvolutionFunnelAlert[];
}

// Every gate between a project and its self-improvement loop, as the hub
// evaluates them: the level allowed right now, why, and the one human step
// that opens the next gate. The held-out set is counted, never named.
export interface EvolvePlanning {
  state:
    | "gated"
    | "blocked"
    | "waiting"
    | "carding"
    | "ready"
    | "queued"
    | "leased"
    | "finalizing"
    | "merging"
    | string;
  reason: string;
  job?: string;
  suggestion?: string;
  // The owner question this block waits on (a stop the owner decides).
  question?: string;
}

export interface EvolveGates {
  project: string;
  stop: boolean;
  loop: boolean;
  limits: string;
  tolerance: number;
  constitution: boolean;
  evaluators: boolean;
  baseline: number | null; // the recorded baseline score, null when none
  baseline_id?: string;
  // ADR-031: the daemon's baseline job while it measures, the time of a
  // failure it still holds ("" when none) and when it retries - see EvolveGate.
  baseline_job?: BaselineJobRef | null;
  baseline_failed_at?: string;
  baseline_retry_at?: string;
  public_fixtures: number;
  // ADR-033: `generated` counts the ready fixtures the daemon wrote sealed;
  // an older hub omits it.
  heldout: {
    count: number;
    pending: number;
    generated?: number;
    problem?: string;
  };
  kept: number;
  discarded: number;
  voted: { tried: number; kept: number; rate: number };
  signal: { tried: number; kept: number; rate: number };
  product_scope: { allowed: boolean; reason: string };
  // The constitution's Editable scope table as the loop reads it: how many
  // file classes it has, which ones the loop may edit now (Stage 2, or Stage 4
  // for product code, with paths present in the checkout) and which staged
  // classes name absent paths. Empty `editable` is a gate; an older hub omits it.
  scope?: {
    classes: number;
    editable: string[];
    absent?: string[];
    reason: string;
  };
  loop_started_at?: string;
  cycles: number;
  hours: number;
  cap_reached: boolean;
  limit_problem?: string;
  level: EvolveLevel | string;
  reason: string;
  next_human_step: string; // a command, or "none" - optionally "none - <what the daemon does instead>"
  planning?: EvolvePlanning; // absent on an older hub; readiness alone is not dispatch or progress
}

// One fixture as the console may see it: name, kind, state and provenance.
// The request and scorer text stay in the store on purpose.
export interface EvolveFixture {
  name: string;
  kind: "public" | "signal" | string;
  enabled: boolean;
  weight: number;
  created_by: string;
  at: string;
  starter: boolean;
}

// ----- new routes (API v1 additions) -------------------------------------

export type TaskStatus =
  "open" | "planned" | "in_progress" | "review" | "done" | "cancelled";
export const TASK_STATUSES: TaskStatus[] = [
  "open",
  "planned",
  "in_progress",
  "review",
  "done",
  "cancelled",
];

export interface Task {
  id: string; // TASK-NNN
  project: string;
  title: string;
  status: TaskStatus;
  priority: number; // kept on the job (decide jobs are 40, onboarding 20); the queue runs oldest first
  lead: string; // agent name, "<slug>-lead" once assigned, else ""
  job_id: string;
  created_by: string;
  created_at: string;
  updated_at: string;
  current_rev: number;
  brief: string; // Markdown, the current revision's brief
  jobs_total?: number;
  jobs_queued?: number;
  jobs_blocked?: number;
  jobs_running?: number;
  jobs_done?: number;
  jobs_failed?: number;
  working?: TaskWorker[];
  // The oldest open wait the daemon named (job.owner-wait): an owner job
  // queued past ten minutes and the holds it waited behind.
  waiting?: TaskWait;
  // Only on a task an issue tracker filed: the issue it came from.
  external?: TaskExternal;
  // Where the task came from: "" (the owner filed it), "chat:<session id>" (a
  // session's agent filed it for the fleet), "job:<id>", "suggestion:<id>",
  // "tracker:<TRK id>:<key>", or "session:<session id>": the task IS that
  // session's work (tasks-state.ts sessionOf). Absent from older hubs.
  origin?: string;
  // Only on a session's task: the session and its own status now. Such a
  // task has no lead and no steps; its status follows the session, and the
  // hub refuses to amend, cancel, move or message it.
  session?: TaskSession;
}

export interface TaskSession {
  id: string;
  status: ConversationStatus;
}

// The issue a task was imported from. `status` is the tracker's own word
// for it ("In Progress"); `state` is what Hive makes of it: still open,
// closed there, or gone (it no longer matches the tracker's filter).
export interface TaskExternal {
  tracker_id: string;
  tracker_name: string;
  kind: string;
  kind_title: string;
  key: string;
  url: string;
  status: string;
  state: TrackerLinkState;
}

export interface TaskWait {
  job: string;
  project: string;
  title: string;
  since: string; // when the job was queued
  at: string; // when the daemon named the wait
  reasons: string[]; // short: "lanes full", "load 27 > 24"
}

export interface TaskWorker {
  job: string;
  kind: string;
  title: string;
  agent: string;
  since: string;
  executor: string;
  harness_session?: string;
}

export function taskProgress(t: Task): {
  total: number;
  done: number;
  failed: number;
  running: number;
  queued: number;
  blocked: number;
  working: TaskWorker[];
} {
  return {
    total: t.jobs_total ?? 0,
    done: t.jobs_done ?? 0,
    failed: t.jobs_failed ?? 0,
    running: t.jobs_running ?? 0,
    queued: t.jobs_queued ?? 0,
    blocked: t.jobs_blocked ?? 0,
    working: t.working ?? [],
  };
}

export interface TaskRevision {
  rev: number;
  title: string;
  brief: string;
  note: string;
  author: string;
  at: string;
}

export interface TaskJob {
  id: string;
  wait_until?: string;
  kind: string;
  title: string;
  status: string;
  agent: string;
  branch: string;
  // Kept on the wire for hubs older than the pull request flow; always false now.
  reviewing?: boolean;
  project?: string;
  tier?: number;
  priority?: number;
  source?: string;
  result?: string;
  executor?: string;
  created_at?: string;
  updated_at?: string;
  leased_at?: string;
  finished_at?: string;
  harness_session?: string;
  needs?: string; // the machine words this job waited for, "" when any machine would do
  // How many files the job's artifacts folder holds (screenshots, reports
  // the agent left as evidence): 0 or absent when none. GET
  // jobs/{id}/artifacts lists them.
  artifacts?: number;
  // The commits its latest run made (null before a run), which picks the
  // step whose report a finished task opens.
  commits?: number | null;
}

// An answer the owner can pick under an agent's message instead of writing:
// `reply` sends the label back as the owner's words (which by itself ends a
// review), `done` closes the task with them, `amend` opens the brief.
export type MessageChoiceAction = "reply" | "done" | "amend";
export interface MessageChoice {
  label: string;
  action?: MessageChoiceAction;
  // What picking it does, in one line; absent when the label says it all.
  note?: string;
  // The one the asker recommends (TASK-129: exactly one per message with
  // choices): shown first, filled and marked. Older hubs omit it.
  recommended?: boolean;
}

export interface Message {
  id: string;
  project: string;
  task_id: string | null;
  author: string; // "human" for the owner, else the agent name
  body: string; // Markdown
  at: string;
  read_by?: string[];
  choices?: MessageChoice[];
  // Set when the message is a worker's report on one of the task's jobs,
  // written by the daemon the moment the job ended: shown nested under the
  // conversation with the job's landing state, never read as a reply.
  job_id?: string;
}

// Where a project's lead is, for the line under the owner's latest message
// in a task chat (task-message-status.ts): its sitting is `queued` (waits
// for a slot), `running` (reading, `since` the run began) or `idle`;
// `read_at` is when its latest finished sitting began, so an older message
// was in that sitting's brief.
export interface LeadWork {
  state: "idle" | "queued" | "running";
  job: string;
  title: string;
  agent: string;
  since: string;
  read_at: string;
}

// Where a task's code stands: each task gets one GitHub pull request
// (branch hive/task-<id>) that the reviewer agent reads. pr_open (url,
// number) until the review starts, in_review, needs_owner (reasons, note:
// the owner decides with Merge), merge_asked (the daemon merges it as the
// owner), changes_requested (note, follow_up job), review_failed (note is
// the error; Merge offered), merged (the task is done), held (note: the PR
// could not be opened). Older work can still carry the landing states.
// `can_ask` is kept for the wire only.
export type TaskDeliveryState =
  | "none"
  | "pr_open"
  | "in_review"
  | "needs_owner"
  | "merge_asked"
  | "merge_waiting"
  | "changes_requested"
  | "review_failed"
  | "merged"
  | "held" // could not be opened; the runner tries again on its own
  | "held_for_owner" // could not be opened; only the owner moves it (a conflict)
  | "waiting"
  | "landed"
  | "asked"
  | "pushed"
  | "pr";

export interface TaskDelivery {
  state: TaskDeliveryState;
  landed: number; // landings of this task's steps
  waiting: number; // finished steps whose branch still waits to land
  sha: string; // the default branch after the last landing
  at: string;
  remote: string; // origin/main
  url: string; // the pull request
  number: number;
  note: string; // why it is held, the reviewer's note, or the review's error
  can_ask: boolean;
  // Absent from hubs older than the review states.
  reasons?: string[];
  follow_up?: string;
  kind?: string;
  base?: string;
  can_merge?: boolean;
  // The head commit Hive holds for the task's pull request: the one Merge
  // is for. Sent with the press so the hub refuses it once a newer commit
  // is the head.
  head_sha?: string;
  // The pull request below whose fix a held task waits for.
  waits_on?: number;
}

export interface TaskDetail {
  task: Task;
  revisions: TaskRevision[];
  messages: Message[];
  jobs: TaskJob[];
  lead_work?: LeadWork | null;
  delivery?: TaskDelivery | null;
}

// GET /tasks/{id}/activity: the task's story in order - what the owner
// wrote, what the lead and its workers did step by step, what landed. The
// task sheet's Activity tab reads it like a chat and follows a live run.
export type ActivityKind =
  "task" | "message" | "job" | "run" | "step" | "quiet" | "land" | "post";

export interface ActivityItem {
  id: string; // stable across fetches: task:created, msg:ID, run:start:ID, step:SESSION:N, quiet:SESSION:N, land:SEQ, post:ID
  at: string;
  kind: ActivityKind;
  // task: created|revised|status|lead|cancelled|followup|nudged; job: added;
  // message: sent, or report (a worker's report on a job, `job_id` set);
  // run: started|ended; step: the harness step kind; land: landed|pushed|pr|pr-asked|pr-answered|held|…; post: its kind
  what: string;
  who: string;
  job_id?: string;
  run_id?: string;
  session_id?: string;
  title?: string;
  text?: string;
  status?: string;
  exit_code?: number | null;
  duration_ms?: number;
  count?: number;
  choices?: string[];
  reference?: string;
  truncated?: boolean;
}

export interface ActivityRun {
  id: string;
  job_id: string;
  job_title: string;
  agent: string;
  executor: string;
  status: string;
  exit_code?: number | null;
  started_at: string;
  finished_at: string;
  summary: string;
  session_id?: string;
  calls: number;
  commands: number;
  edits: number;
  steps: number;
  // What the run cost, recorded when it ended (runs.prompt_tokens,
  // completion_tokens, cost); absent while it runs or when it kept no
  // harness session.
  prompt_tokens?: number;
  completion_tokens?: number;
  cost?: number;
}

export interface TaskActivity extends TaskActivityMeta {
  items: ActivityItem[];
}

// What GET /tasks/{id}/activity says beside its lines (TASK-206): the
// latest 400 in order; `next_before` the line id of the page back,
// `since=<line id>` what came after a line (plus the lines that can still
// change), `reset` when that line is gone and this is the latest page.
export interface TaskActivityMeta {
  task_id: string;
  runs: ActivityRun[];
  total: number;
  has_more: boolean;
  next_before?: string;
  reset?: boolean;
  running: boolean;
  now: string;
}

// GET /tasks (crates/hive-hub/src/task_list.rs): the rows newest change
// first, and how many tasks each status holds in the project asked for,
// whatever status, q, limit and before narrowed the rows to.
export interface TasksPayload {
  tasks: Task[];
  counts: Record<TaskStatus, number>;
  total: number; // rows matching project, status and q, whatever the page
  has_more: boolean;
  next_before: string | null; // send back as `before` for the next page
}

// A status of the list route: one task status, or a group. `active` is
// every status but done and cancelled; `closed` is those two.
export type TaskScope = TaskStatus | "active" | "closed";

// The list route's path. Nothing given asks for every task, which grows
// with every task ever finished: a page asks for `active`, and for the
// finished ones a page at a time when the owner wants them.
export function tasksPath({
  project,
  status,
  q,
  limit,
  before,
}: {
  project?: string | null;
  status?: TaskScope | null;
  q?: string | null;
  limit?: number;
  before?: string | null;
} = {}): string {
  return "tasks" + query({ project, status, q: q?.trim(), limit, before });
}

// Where work stands in the lifecycle of docs/sdlc.md (TASK-141). The phase
// is derived from what the store holds (crates/hive-tasks/src/lifecycle.rs);
// lib/lifecycle.ts turns it into lines.
export type LifecyclePhase =
  | "intake"
  | "shape"
  | "build"
  | "verify"
  | "review"
  | "deliver"
  | "done"
  | "cancelled";
export type LifecycleWaitsOn =
  | "nobody"
  | "owner"
  | "lead"
  | "agent"
  | "reviewer"
  | "runner"
  | "github";
export type LifecycleStepState = "passed" | "current" | "ahead" | "skipped";

// One thing a phase left behind, every id a link: the task, where it came
// from, the lead's sitting, a job, a branch, the pull request, the verdict,
// the merge.
export interface LifecycleMark {
  kind: "task" | "origin" | "lead" | "job" | "branch" | "pr" | "verdict" | "merge" | string;
  id: string;
  note?: string;
  at?: string;
  url?: string;
  session?: string; // a job's newest harness session, added by the hub
}

export interface LifecycleStep {
  phase: LifecyclePhase;
  state: LifecycleStepState;
  at?: string;
  left: LifecycleMark[];
  gate: string;
}

export interface LifecyclePhaseInfo {
  phase: LifecyclePhase;
  label: string; // the heading docs/sdlc.md gives it
  gate: string;
}

// A task's proof: the checks its brief ends with ("Proof:" and a list), as
// the reviewer's verdict named them. `open` is a check no verdict named
// yet, `later` one that can only be seen after the merge. While no verdict
// named any, `number` is 0 and `verdict`, `by` and `at` are "".
export type ProofState = "open" | "met" | "not_met" | "later";
export type ProofVerdict = "" | "merged" | "approved" | "changes" | "owner";

export interface ProofItem {
  n: number;
  text: string;
  state: ProofState;
}

export interface TaskProof {
  items: ProofItem[];
  number: number; // the pull request the verdict was on
  verdict: ProofVerdict;
  by: string; // the reviewer
  at: string;
}

// GET /tasks/{id}/lifecycle
export interface TaskLifecycle {
  task: string;
  phase: LifecyclePhase;
  waits_on: LifecycleWaitsOn;
  note: string;
  rework: boolean;
  steps: LifecycleStep[];
  phases?: LifecyclePhaseInfo[];
  // Left out when the task's brief names no proof.
  proof?: TaskProof;
}

// GET /tasks/lifecycle?project=P
export interface ProjectLifecycle {
  project: string;
  phases: (LifecyclePhaseInfo & { tasks: string[] })[];
  tasks: {
    task: string;
    phase: LifecyclePhase;
    waits_on: LifecycleWaitsOn;
    note: string;
    rework: boolean;
  }[];
}

export interface CodeDeliveryScope {
  project: string | null;
  limit: number;
  scanned: number;
  has_more: boolean;
  next_before: number | null;
}

export interface CodeDeliverySummary {
  code_deliveries: number;
  code_files: number;
  docs_only: number;
  non_code: number;
  unknown: number;
  duplicates: number;
}

export interface CodeDeliveryJob {
  id: string;
  title: string;
  kind: string;
  status: string;
}

export interface CodeDeliveryTask {
  id: string;
  title: string;
}

export interface CodeDeliveryWorker {
  name: string;
  runner: string;
  model: string;
}

export interface CodeDeliveryVotes {
  up: number;
  down: number;
  score: number;
}

export interface CodeDeliverySuggestion {
  id: string;
  summary: string;
  area: string;
  thread: string;
  votes: CodeDeliveryVotes | null;
}

export interface CodeDelivery {
  event_seq: number;
  project: string;
  at: string;
  commit: string;
  code_files: number;
  files_changed: number;
  code_paths: string[];
  paths_truncated: boolean;
  evidence: "recorded" | "git";
  job: CodeDeliveryJob | null;
  tasks: CodeDeliveryTask[];
  worker: CodeDeliveryWorker | null;
  suggestion: CodeDeliverySuggestion | null;
}

export interface CodeDeliveryUnavailable {
  event_seq: number;
  project: string;
  at: string;
  reason: string;
}

export interface CodeDeliveriesPayload {
  scope: CodeDeliveryScope;
  summary: CodeDeliverySummary;
  deliveries: CodeDelivery[];
  unavailable: CodeDeliveryUnavailable[];
}

export function codeDeliveriesPath({
  project,
  limit,
  before,
}: {
  project?: string | null;
  limit?: number;
  before?: number | null;
} = {}): string {
  return "code-deliveries" + query({ project, limit, before });
}

// ----- work reports (GET /reports) ----------------------------------------
// Every done task, newest first, with the jobs that carried it: each job's
// last run (agent, SUMMARY, the check it ran), its landing (merged pull
// request, local landing or an open pull request), the release tag that
// carries the landed commit and the evidence in its artifacts folder.

export interface WorkReportLanding {
  action: "land.merged" | "land.landed" | "land.pr" | string;
  at: string;
  sha: string;
  number: number;
  url: string;
  verify: string;
}

export interface WorkReportManifest {
  title: string;
  summary: string;
  status: string;
  checks: string[];
  changes: number;
}

export interface WorkReportJob {
  id: string;
  kind: string;
  title: string;
  status: string;
  agent: string;
  finished_at: string;
  summary: string;
  verify: string;
  commits: number;
  landing: WorkReportLanding | null;
  release: string;
  artifacts: ChatArtifact[];
  artifacts_total: number;
  report: WorkReportManifest | null;
}

export interface WorkReport {
  id: string;
  project: string;
  title: string;
  brief: string;
  priority: number;
  created_by: string;
  created_at: string;
  done_at: string;
  jobs: WorkReportJob[];
}

export interface WorkReportsPayload {
  // next_before is the cursor of the next older page (`<done_at>|<id>` of
  // this page's last task), null on the last page.
  scope: { project: string; limit: number; total: number; has_more: boolean; next_before?: string | null };
  reports: WorkReport[];
}

export function workReportsPath({ project, limit, before }: { project?: string | null; limit?: number; before?: string | null } = {}): string {
  return "reports" + query({ project, limit, before });
}

// A task as GET /messages names it: what the chat needs to title the part of
// the conversation about it and to know whether it still takes an answer.
export interface MessageTask {
  id: string;
  title: string;
  status: TaskStatus;
}

export interface MessagesPayload extends MessagesMeta {
  messages: Message[];
}

// What GET /messages says beside its rows. It answers the latest 100 in
// reading order; `has_more` and `next_before` (the `before` of the page
// back) while older ones are left; `since=<id>` is what came after one.
export interface MessagesMeta {
  // The tasks the messages are about (all of them, not only this page's),
  // and the one asked for with `task=` even before anybody wrote in it. An
  // older hub omits it.
  tasks?: MessageTask[];
  lead_work?: LeadWork | null;
  has_more?: boolean;
  next_before?: string | null;
}

export interface NewTaskInput {
  project: string;
  title: string;
  brief: string;
  priority: number;
  // Session and task ids whose summaries go in front of the brief.
  references?: string[];
}

export interface AmendTaskInput {
  title?: string;
  brief: string;
  note: string;
}

// ----- suggested work (GET/POST tasks/suggested) --------------------------
// Any agent - or the owner - suggests the next work item for a project; a
// different agent reviews it. `accept` makes it a task (task_id), `decline`
// closes it with the reason in `verdict`, `owner` hands the decision to the
// owner (it waits on For you). `job_status`/`job_agent` describe the review
// job while one is queued or running.

export type WorkSuggestionStatus =
  "suggested" | "reviewing" | "accepted" | "declined" | "owner" | "withdrawn";
export const WORK_SUGGESTION_STATUSES: WorkSuggestionStatus[] = [
  "suggested",
  "reviewing",
  "accepted",
  "declined",
  "owner",
  "withdrawn",
];
export const isOpenWorkSuggestion = (s: WorkSuggestion) =>
  s.status === "suggested" || s.status === "reviewing" || s.status === "owner";

export interface WorkSuggestion {
  id: string; // SUG-NNN
  project: string;
  title: string;
  brief: string; // Markdown: the why the reviewer judges
  priority: number;
  suggested_by: string; // "human" for the owner, else the agent name
  status: WorkSuggestionStatus;
  reviewer: string; // who gave the verdict ("" while it waits)
  verdict: string; // the reviewer's reason, or the withdrawal reason
  job_id: string; // the review job, "" before the daemon queued one
  reviews: number; // review jobs that ended without a verdict
  task_id: string; // the task an accepted one became
  created_at: string;
  updated_at: string;
  reviewed_at: string;
  job_status?: string;
  job_agent?: string;
}

export interface WorkSuggestionsPayload {
  project: string;
  suggestions: WorkSuggestion[];
  statuses: WorkSuggestionStatus[];
}

export interface SuggestWorkInput {
  project: string;
  title: string;
  brief?: string;
  priority?: number;
}

// The owner's ruling on a suggestion. On accept, title/brief/priority sharpen
// the task that gets created; empty keeps the suggestion's own.
export interface SuggestionVerdictInput {
  reason?: string;
  title?: string;
  brief?: string;
  priority?: number;
}

export type ComputeStatus =
  | "pending"
  | "approved"
  | "provisioning"
  | "ready"
  | "denied"
  | "released"
  | "failed";

export interface ComputeRequest {
  id: string;
  project: string;
  requested_by: string;
  size: string; // provider VM size, e.g. Standard_D4s_v5
  hours: number;
  reason: string;
  status: ComputeStatus;
  decided_by: string;
  executor: string;
  // The daemon's last word on the request: the provisioning step in progress,
  // why it failed, why its machine was released. Empty until something happened
  // and once the machine is ready (older hubs omit it).
  note?: string;
  // A request a rental limit refused (TASK-165), not answered yet: its row reads
  // "Not rented: ..." with Rent it anyway / raise the limit / Do not rent.
  limit_hit?: LimitHit;
  at: string;
  updated_at: string;
}

export type { LimitHit, RentalPreview } from "@/components/compute/compute-state";

export interface ComputeCaps {
  provider: string;
  // -1 is no limit (the setting is none); 0 is a limit of nothing.
  max_vms: number;
  max_hours_per_day: number;
  auto_approve: boolean | 0 | 1;
  budget_credits: number;
  vms_now: number;
  hours_today: number;
}

// A machine the hub is pairing from the console (POST compute/executors,
// mode pair): the request answers at once and the pairing runs on the hub;
// its report grows here until the owner dismisses it. `status` is running,
// ok or failed.
export interface Pairing {
  name: string;
  admin: string;
  by: string;
  started: string;
  finished: string;
  status: "running" | "ok" | "failed" | string;
  ok: boolean;
  dry_run: boolean;
  lines: string[];
  changed: string[];
}

export interface Compute {
  // The requests that still matter: pending, live (approved, provisioning, ready) and the
  // ones a limit refused that wait for an answer (TASK-204). The settled ones are counted in
  // past_total / past_failed and come a page at a time from compute?past=1 (ComputePastPage).
  requests: ComputeRequest[];
  past_total?: number;
  past_failed?: number;
  executors: Executor[];
  caps: ComputeCaps;
  pairings?: Pairing[];
  // Machines that dial in (ADR-070 step 2): one row per enrolled device key,
  // newest first. `executor` is the executors row (kind "dial") it works as;
  // `last_seen_at` is the hand's last call; a revoked device keeps its row.
  devices?: HandDevice[];
  // Requests a limit refused today and nobody answered: a limit change offers to rent them.
  refused_today?: string[];
}

// GET compute?past=1&limit=N&before=CURSOR: settled requests, newest first; next_before is
// the cursor of the next page while has_more.
export interface ComputePastPage {
  requests: ComputeRequest[];
  has_more: boolean;
  next_before: string | null;
  limit: number;
  past_total: number;
  past_failed: number;
}

export interface HandDevice {
  id: string;
  executor: string;
  created_at: string;
  created_by: string;
  last_seen_at: string;
  revoked_at: string;
  revoked_by: string;
}

// POST machines/join-codes: a six-word code good for `minutes` and one join,
// and the line to run on the machine (`hive-hand join --brain URL CODE`).
export interface JoinCode {
  code: string;
  expires_at: string;
  minutes: number;
  brain: string;
  command: string;
}

// What "Add machine" sends. `pair` is `hive pair ADMIN --name NAME`: the hub
// reaches an admin account over ssh and sets the machine up. `register` is
// `hive executor add` for a machine prepared by hand, probed at once when
// asked. `request` asks the cloud provider the way an agent does and, unless
// `approve` is false, approves it on the spot.
export type AddMachineInput =
  | {
      mode: "pair";
      name: string;
      admin: string;
      workdir?: string;
      workers?: number;
      projects?: string;
      labels?: string;
      dry_run?: boolean;
    }
  | {
      mode: "register";
      name: string;
      ssh: string;
      workdir?: string;
      workers?: number;
      projects?: string;
      labels?: string;
      probe?: boolean;
    }
  | {
      mode: "request";
      // Whose work the machine takes: a project's slug, or "commons" (the
      // console's "Any project") for a machine every project can use.
      project: string;
      size?: string;
      hours?: number;
      reason: string;
      approve?: boolean;
      // Rent it and raise the limit to N (TASK-165): the limit it passes is set to let it through.
      raise?: boolean;
    };

export interface MachineAdded {
  executor: Executor | null;
  added: { name: string; status: string; offers: string; line: string };
  probe: { ok: boolean; status: string; note: string; line: string } | null;
}

export type RecordKind =
  | "adr"
  | "plan"
  | "wu"
  | "feature"
  | "memory"
  | "workflow"
  | "skill"
  | "guide"
  | "context"
  | "architecture"
  | "evolution"
  | "instruction"
  | "template"
  | "usage"
  | "prompt";

export const RECORD_KINDS: RecordKind[] = [
  "adr",
  "plan",
  "wu",
  "feature",
  "memory",
  "workflow",
  "skill",
  "guide",
  "context",
  "architecture",
  "evolution",
  "instruction",
  "template",
  "usage",
  "prompt",
];

export interface RecordRow {
  id: string; // ADR-027, PLAN-026, WU-022, FEAT-016, MEM-product, EVO-constitution, ...
  project: string;
  kind: RecordKind;
  number: number | null;
  slug: string;
  title: string;
  status: string;
  tier: number | null;
  areas: string[];
  tags: string[];
  delivery: string;
  delivered: string;
  date: string;
  path: string;
  updated_at: string;
  current_rev: number;
  created_at?: string;
  created_by?: string;
  origin?: string;
}

export interface RecordRevisionRef {
  rev: number;
  author: string;
  at: string;
  note: string;
}

export interface RecordDetail {
  record: RecordRow;
  frontmatter: Record<string, unknown>;
  body: string; // Markdown after the frontmatter
  revisions: RecordRevisionRef[];
  draft?: RecordDraft | null; // ADR-046: the waiting draft with its body, or null
  // TASK-147: the merged pull requests of the tasks that build this record;
  // declining it queues one job that takes them out. Absent on an older hub.
  merged_work?: { task: string; number: number; url: string; head: string; at: string }[];
}

export interface RecordsPayload {
  records: RecordRow[];
}

export interface ConstitutionAmendment {
  id: string;
  status: string;
  votes_up: number;
  votes_down: number;
  quorum: number;
  passed: boolean;
  protected: boolean;
}

export interface Constitution {
  record: RecordRow | null;
  body: string;
  amendments: ConstitutionAmendment[];
}

export interface StoreEvent {
  id: number;
  at: string;
  actor: string;
  action: string; // e.g. post.question, mention, hook.failed, task.amended, settings.set, compute.approved
  subject: string;
  detail: unknown;
  payload?: unknown;
}

export interface EventsPayload {
  events: StoreEvent[];
}

// ----- MCP servers and skills (TASK-022) -----------------------------------

// A registered MCP server, as `hive mcp list --json` prints it. The secret
// never travels: `secret_ref` is a hive-cred reference (op://, keychain://,
// file://) read on this machine at connect time, like the push key.
export type McpTransport = "stdio" | "http" | "sse";
export type McpAuth =
  "none" | "bearer" | "basic" | "header" | "query" | "env" | "oauth";
export type McpStatus = "enabled" | "disabled";
// Which kind of work may use a tool: Code sessions and the fleet's jobs get
// code and both; Work sessions get work and both. Absent (an older hub) is code.
export type McpMode = "code" | "work" | "both";

export interface McpServer {
  id: string;
  name: string;
  project: string; // "" = every project (always "" for a Work tool)
  mode?: McpMode;
  transport: McpTransport;
  command: string;
  args: string[];
  url: string;
  auth: McpAuth;
  auth_header: string; // header name, query parameter or environment variable, by auth
  secret_ref: string;
  env: Record<string, string>;
  note: string;
  status: McpStatus;
  last_check_at: string;
  last_check_ok: boolean | null;
  last_check_note: string;
  created_by: string;
  created_at: string;
  updated_at: string;
  // Only on `auth: oauth` servers: whether a token is on this machine.
  sign_in?: McpSignIn;
}

export interface McpSignIn {
  signed_in: boolean;
  note: string; // the line `hive mcp show` prints
  // Absent from an older hub, which sends only the two fields above.
  // "none": never signed in on this machine; "ok": usable, or renews by
  // itself; "expired": only a new sign-in helps (signed_in is then false).
  state?: "none" | "ok" | "expired";
  expired_at?: string; // RFC 3339 UTC, or ""
  why?: string; // one plain line, never a secret
}

export interface McpServersPayload {
  servers: McpServer[];
}

// A sign-in the hub runs for an `auth: oauth` server (TASK-035). POST
// mcp/{id}/login starts it: `pending` means the person has a step to take
// (open `url` for the code flow, type `user_code` at `verification_uri` for
// the device flow); `needs_client` means the provider registers no clients
// and the person has to create one (GitHub) and send its id. GET polls.
export type McpLoginFlow = "code" | "device";
export type McpLoginStateName =
  "none" | "pending" | "ok" | "failed" | "needs_client";

export interface McpLoginInput {
  client_id?: string;
  client_secret_ref?: string;
  scope?: string;
  redirect_port?: number;
  flow?: McpLoginFlow | "";
}

export interface McpLoginState {
  state: McpLoginStateName;
  sign_in: McpSignIn;
  // pending / ok / failed
  flow?: McpLoginFlow;
  url?: string;
  redirect_uri?: string;
  user_code?: string;
  verification_uri?: string;
  verification_uri_complete?: string;
  expires_in?: number;
  // who Hive is to the authorization server; built_in when it is a client
  // Hive carries (GitHub), client_label what the consent page calls it
  client_id?: string;
  client_label?: string;
  built_in?: boolean;
  elapsed?: number;
  note?: string; // ok
  why?: string; // failed
  cancelled?: boolean;
  steps?: string[]; // what the start did, one line each
  // needs_client
  server?: string;
  issuer?: string;
  service_documentation?: string;
  device_flow?: boolean;
  scopes_supported?: string[];
  redirect_port?: number;
  command?: string; // the terminal equivalent
}

export interface McpLogoutResult {
  ok: boolean;
  had_grant: boolean;
  revoked: boolean;
  note: string;
  server: McpServer;
}

export interface McpAuthOption {
  name: McpAuth;
  explain: string;
  transports: McpTransport[];
}

export interface McpOptions {
  transports: McpTransport[];
  auths: McpAuthOption[];
  cred_shapes: string;
  // Absent from hubs older than Work mode.
  modes?: { name: McpMode; explain: string }[];
}

export interface McpServerInput {
  name: string;
  project?: string;
  mode?: McpMode;
  transport: McpTransport;
  command?: string;
  args?: string[];
  url?: string;
  auth?: McpAuth;
  auth_header?: string;
  secret_ref?: string;
  env?: Record<string, string>;
  note?: string;
}

export type McpServerPatch = Partial<McpServerInput>;

export interface McpTool {
  name: string;
  description: string;
}

export interface McpServerInfo {
  name: string;
  version: string;
  protocol_version: string;
  instructions?: string;
}

export interface McpConnectResult {
  ok: boolean;
  note: string;
  info: McpServerInfo;
  tools: McpTool[];
  server: McpServer;
}

// ----- Issue trackers --------------------------------------------------------

// An issue tracker Hive reads, as `hive tracker list --json` prints it: the
// open issues that match `filter` are filed as tasks of `project`. One way
// only, Hive never writes to the tracker. The secret never travels:
// `secret_ref` is a reference (op://, keychain://, file://) read on this
// machine, like an MCP server's.
export type TrackerAuth = "none" | "basic" | "bearer";
export type TrackerStatus = "enabled" | "disabled";
export type TrackerLinkState = "open" | "closed" | "gone";

export interface Tracker {
  id: string; // TRK-NNN
  name: string; // a slug, unique
  kind: string; // "jira-cloud" | "jira-dc" | "github" | "gitlab" | "azure-devops"
  kind_title: string;
  project: string; // the Hive project its tasks go to
  url: string;
  scope: string; // Jira project key, owner/repo, group/project or Azure project
  filter: string; // Jira: a JQL condition; the others: labels or tags, comma-separated
  auth: TrackerAuth;
  auth_user: string; // basic only; may be ""
  secret_ref: string; // "" with auth none
  status: TrackerStatus;
  every_minutes: number;
  max_open: number;
  priority: number;
  last_sync_at: string; // "" = never
  last_sync_ok: boolean | null; // null = never
  last_sync_note: string;
  next_sync_at: string;
  created_by: string;
  created_at: string;
  updated_at: string;
  linked: number; // issues ever imported
  open_tasks: number; // of them, tasks not done and not cancelled
}

export interface TrackersPayload {
  trackers: Tracker[];
}

// What POST trackers, PATCH trackers/{id} and POST trackers/try take. What
// a POST leaves out takes the kind's default.
export interface TrackerInput {
  name: string;
  kind: string;
  project: string;
  url?: string;
  scope?: string;
  filter?: string;
  auth?: TrackerAuth;
  auth_user?: string;
  secret_ref?: string;
  every_minutes?: number;
  max_open?: number;
  priority?: number;
}

export type TrackerPatch = Partial<TrackerInput>;

// One imported issue and the task it became.
export interface TrackerLink {
  tracker_id: string;
  external_id: string;
  key: string;
  url: string;
  task_id: string;
  task_status: TaskStatus;
  title: string;
  status: string; // the tracker's own status word
  state: TrackerLinkState;
  first_seen_at: string;
  last_seen_at: string;
}

// GET trackers/{id}: the tracker and its issues, newest first, 50 at most.
export interface TrackerDetail {
  tracker: Tracker;
  links: TrackerLink[];
}

export interface TrackerIssue {
  key: string;
  title: string;
  url: string;
  status: string;
}

// What a read of the tracker found, with nothing saved and nothing filed.
export interface TrackerTry {
  ok: boolean;
  note: string;
  matches: number | null; // null when the tracker does not say
  sample: TrackerIssue[]; // 5 at most
}

export interface TrackerFiled {
  task_id: string;
  key: string;
  title: string;
}

// What one sync did. `updated` are tasks amended because the issue's text
// changed, `cancelled` tasks whose issue closed before work started,
// `noted` tasks whose issue closed while they were in progress, `waiting`
// the matching issues not filed because the limit of open tasks is reached.
export interface TrackerSync {
  ok: boolean;
  note: string;
  matches: number | null;
  filed: TrackerFiled[];
  updated: string[];
  cancelled: string[];
  noted: string[];
  waiting: number;
  tracker: Tracker;
}

// One field of the form, as the kind words it.
export interface TrackerField {
  label: string;
  placeholder: string;
  help: string;
  default?: string;
  required?: boolean;
}

// One way to sign in. `user_label` "" = no user field; `secret_label` "" =
// no secret field.
export interface TrackerAuthOption {
  name: TrackerAuth;
  label: string;
  user_label: string;
  user_placeholder: string;
  secret_label: string;
  help: string;
}

// One kind of tracker and how its form reads. The first of `auths` is the
// kind's default.
export interface TrackerKind {
  kind: string;
  title: string;
  about: string;
  url: TrackerField;
  scope: TrackerField;
  filter: TrackerField;
  auths: TrackerAuthOption[];
}

// GET trackers/options: every label, placeholder, default and help text of
// the form comes from here.
export interface TrackerOptions {
  kinds: TrackerKind[];
  defaults: { every_minutes: number; max_open: number; priority: number };
  limits: { every_minutes: [number, number]; max_open: [number, number] };
}

// A shared skill: a markdown recipe agents read before work it covers.
export interface Skill {
  id: string;
  name: string;
  project: string; // "" = every project
  description: string;
  body: string;
  status: McpStatus;
  created_by: string;
  created_at: string;
  updated_at: string;
  uses: number;
  origin: string; // "" = added here; "repo:<path>" = kept by that SKILL.md in the project's repository
}

export interface SkillsPayload {
  skills: Skill[];
}

// The SKILL.md path a repository keeps the skill in; "" for one added here.
export function skillRepoPath(k: Pick<Skill, "origin">): string {
  return k.origin?.startsWith("repo:") ? k.origin.slice("repo:".length) : "";
}

export interface SkillInput {
  name: string;
  project?: string;
  description: string;
  body: string;
}

export type SkillPatch = Partial<SkillInput>;

// ----- Secrets: the team secret vault (`/api/v1/secrets`, ADR-070 rule 4) --
// Names, who set each and when; never a value. A write sends the value once
// and the brain seals it in memory (crates/hive-hub/src/secrets_api.rs).

export interface SecretEntry {
  name: string;
  created_by: string;
  created_at: string;
  updated_by: string;
  updated_at: string;
  sealed_bytes: number; // bytes of the sealed value, not of the secret
}

export interface SecretsPayload {
  secrets: SecretEntry[];
  max_bytes: number;
}

// ----- Memory: what agents remembered across runs (`/api/v1/memory`) -------
// One Markdown file of dated bullets per project under ~/.hive/memory/, one
// for the owner that every project reads, one shared by chats without a
// project. The harness reads them into every run's system prompt; agents
// extend them with the `memory` tool. The hub lists them and writes the way
// the tool does (crates/hive-hub/src/memory_api.rs).

export interface MemoryEntry {
  day: string; // "2026-01-02" when the tool wrote it; "" for a hand-written line
  text: string; // the fact without the day
  line: string; // the whole bullet as the file has it (what forget matches)
}

// "work" is what every Work session reads (work-sessions.md) and
// "work-project" one Work project's file; hubs older than Work memory send
// neither.
export type MemoryFileKind = "user" | "conversations" | "project" | "work" | "work-project";

export interface MemoryFile {
  key: string; // the file's name without .md; what writes name
  kind: MemoryFileKind;
  project: string; // the registered project's slug, or a Work project's name; "" for the user's, the shared, or an orphan file
  work_project?: string; // the Work project's id (kind "work-project")
  scope: "user" | "project";
  path: string; // ~/.hive/memory/<key>.md
  exists: boolean;
  size: number; // bytes on disk
  updated_at: string; // ISO; "" when the file does not exist
  entries: MemoryEntry[]; // oldest first
}

export interface MemoryPayload {
  on: boolean; // harness.memory is not off
  dir: string;
  limits: { text: number; file: number };
  total: number;
  files: MemoryFile[];
}

export interface MemoryWrite {
  key?: string; // the file; "user" or omitted with scope "user" is the owner's
  scope?: "user" | "project";
  text: string;
}

export interface MemoryWritten {
  file: MemoryFile;
  count: number;
}

// ----- Automations: the standing jobs of a project (`hive schedule`,
// `.hive/automations/<name>.yaml`; GET/POST /api/v1/automations) ------------

// One automation as its file says it: `.hive/automations/<name>.yaml` holds
// these fields at the top level (the file's name is the automation's), and
// the older `schedules:` list of `.hive/hive.yaml` holds the same shape per
// item with `name:` inside. The same shape describes a schedule kept in the
// store alone.
export interface AutomationEntry {
  name: string;
  title: string;
  every: string; // 30m, 6h, 1d, 2w, hourly, daily, weekly
  at: string; // HH:MM UTC, for cadences of whole days
  kind: string; // task (default), improve, clean, reflect; check and watch run `script`
  brief: string;
  skill: string;
  script: string;
  job_kind: string; // check/watch: the job a red check or a firing watch queues (task, improve)
  tier: number; // 0 or 1
  priority: number;
  run_as: string; // a custom agent of the project
  times: number; // end after this many jobs; 0 keeps going
  paused: boolean;
}

// A schedule row as `hive schedule list` shows it, plus the words the
// console says the cadence in and the file entry that keeps it (if one does).
export interface AutomationSchedule {
  id: string;
  project: string;
  title: string;
  kind: string;
  brief: string;
  tier: number;
  priority: number;
  every_minutes: number;
  at_time: string;
  status: "active" | "paused" | "ended" | string;
  next_at: string;
  last_at: string;
  last_job: string;
  runs: number;
  max_runs: number;
  note: string;
  created_by: string;
  created_at: string;
  updated_at: string;
  script: string;
  job_kind: string;
  state: string; // check: green/red; watch: ok/broken
  state_since: string;
  last_rc: number | null;
  last_output: string;
  fails: number;
  agent: string;
  skill: string;
  origin: string; // "" = set by hand; "repo:<path>#<name>" = kept by the file
  every: string; // 1d, 6h, 2w
  every_words: string; // "every day at 02:00 UTC"
  origin_name: string; // the file entry's name, "" for a hand-set one
  origin_path: string; // the file, "" for a hand-set one
  // A check or watch whose script sits outside .hive/: set before the rule
  // that keeps everything Hive adds to a repository under one folder. It
  // keeps running from where it is until the script moves to `script_home`.
  script_outside?: boolean;
  script_home?: string; // .hive/automations/<name>.sh when script_outside
}

// One line of an automation's history (GET /api/v1/automations/<id>/history),
// newest first: what the daemon did with it (a run of its script, a job it
// queued or skipped, a red/green turn) and what the owner or an agent did to
// it (added, changed, paused, resumed, ended, asked to run now).
export interface AutomationHistoryEntry {
  seq: number; // the event's sequence number; a cursor for "older than"
  at: string;
  actor: string;
  what:
    | "ran"
    | "fired"
    | "skipped"
    | "red"
    | "green"
    | "added"
    | "updated"
    | "paused"
    | "resumed"
    | "ended"
    | "run"
    | string;
  run: number; // the run count after a ran/fired/skipped; 0 otherwise
  rc: number | null; // ran: the exit code (null when the run could not start)
  timeout: boolean;
  seconds: number; // ran: how long the script took
  state: string; // ran/red/green: the state after
  previous: string; // red/green: the state before
  job: string; // the job queued or found open
  job_status: string; // that job's status now, when it is known
  job_agent: string;
  job_finished_at: string;
  queued: boolean; // fired: a new job was queued; skipped: one was open already
  why: string; // fired/skipped: why a job was wanted
  note: string; // paused/ended: the note; red/green: the post made
  changed: string[]; // updated: the fields that changed
  origin: string; // added/updated: the file holding it (repo:<path>#<name>), "" when set by hand
}

export interface AutomationHistory {
  schedule: AutomationSchedule;
  entries: AutomationHistoryEntry[];
  more: boolean; // older entries exist past the last one here
  jobs: TaskJob[]; // every job it queued, newest first
  last_output: string; // the tail of the last script run's output
}

// The history path, with its paging.
export function automationHistoryPath(
  id: string,
  o: { before?: number; limit?: number } = {},
): string {
  return (
    "automations/" +
    encodeURIComponent(id) +
    "/history" +
    query({
      before: o.before ? String(o.before) : undefined,
      limit: o.limit ? String(o.limit) : undefined,
    })
  );
}

// The project's list file (`.hive/hive.yaml`, `schedules:`) on its default
// branch, as it is now. Older projects keep automations there; new ones get a
// file each under `.hive/automations/`.
export interface AutomationFile {
  path: string;
  text: string;
  entries: AutomationEntry[] | null; // null when the YAML is at fault
  needs: string[] | null;
  problems: string[];
}

// One file of `.hive/automations/`: the automation it holds (null when the
// file cannot be read as one) and what is wrong with it, if anything.
export interface AutomationRepoFile {
  path: string; // .hive/automations/<name>.yaml
  name: string; // the file's stem, which is the automation's name
  text: string;
  entry: AutomationEntry | null;
  problems: string[];
}

export interface AutomationProject {
  slug: string;
  name: string;
  repo: { path: string; branch: string; commit: string } | null; // null: no checkout here
  file: AutomationFile | null; // null: the branch has no list file
  automations: { dir: string; files: AutomationRepoFile[] } | null; // null: no checkout here
  applied: {
    path: string;
    files: string[]; // the automation files the daemon read
    commit: string;
    at: string;
    problems: string[];
    schedules: string[];
  } | null; // what the daemon last applied
  schedules: AutomationSchedule[];
  options: { skills: string[]; agents: string[] };
}

export interface AutomationsPayload {
  projects: AutomationProject[];
  limits: { max_per_project: number; min_minutes: number };
  kinds: string[];
  script_kinds: string[];
  script_job_kinds: string[];
}

export type AutomationPlace = "repo" | "store";

// What the console sends to check or write an entry.
export interface AutomationWrite {
  project: string;
  entry: AutomationEntry;
  where: AutomationPlace;
  replace?: string; // the repository automation this one replaces (an edit), by name
  id?: string; // the store schedule this one updates (an edit)
  move?: string; // a hand-set schedule that moves into the repository
}

// The checks of a draft: the YAML it composes and what would be refused.
export interface AutomationCheck {
  yaml: string;
  problems: string[];
  warning: string;
  path: string; // the file the write would touch
  branch: string;
  form: "file" | "list"; // its own file, or an item of the `schedules:` list
}

export interface AutomationWritten {
  where: AutomationPlace;
  schedule: AutomationSchedule | null;
  yaml: string;
  warning: string;
  path?: string;
  branch?: string;
  commit?: string | null;
  synced?: { line: string; problems: string[] } | null;
}

// ----- Ask: a quick answer about a project (`hive ask`, POST /api/v1/ask) ----

export type AskTurn = { role: "user" | "assistant"; content: string };

// One thing the answer cites, by the id that appears in its text.
export type AskSource = {
  id: string;
  source: "post" | "record" | "task" | "job" | "run";
  kind: string;
  summary: string;
  date: string;
  project: string;
  thread: string;
};

export type AskAnswer = {
  answer: string;
  project: string;
  model: string;
  provider: string;
  // No model spoke (not signed in, timed out, failed); `note` says why and
  // `answer` holds the matching facts instead.
  facts_only: boolean;
  note: string;
  sources: AskSource[];
  elapsed_ms: number;
  usage: { prompt_tokens: number; completion_tokens: number; cost: number };
};

export type AskInput = {
  project?: string;
  all_projects?: boolean;
  question: string;
  history?: AskTurn[];
  model?: string;
};

// GET /api/v1/ask: which model would answer and whether the provider is signed in.
export type AskStatus = {
  model: string;
  ask_model: string;
  light_model: string;
  logged_in: boolean;
  max_question: number;
  provider: { name: string; label: string; error?: string };
};

// ----- writes (one CLI command each; every one logs the same event) -------

// The human gates in the console (ADR-028): a Proposed ADR is accepted,
// declined or deferred with the owner's words; the hub records them as the
// revision note, author `human`, suffixed "(via console)".
export type RecordDecision = "accept" | "Rejected" | "Deferred";

export const writes = {
  sweep: () => post<SweepNote>("hygiene/sweep", {}),
  acceptRecord: (id: string, words: string) =>
    post<{ record: RecordRow }>("records/" + enc(id) + "/accept", { words }),
  setRecordStatus: (
    id: string,
    status: "Rejected" | "Deferred",
    words: string,
  ) =>
    post<{ record: RecordRow }>("records/" + enc(id) + "/status", {
      status,
      words,
    }),
  // Record drafts (ADR-046): the owner adopts or discards what an agent drafted, or asks for a draft now.
  adoptDraft: (id: string, words: string) =>
    post<{ record: RecordRow }>(
      "records/" + enc(id) + "/adopt",
      words ? { words } : {},
    ),
  discardDraft: (id: string, words: string) =>
    post<{ record: RecordRow; discarded: boolean }>(
      "records/" + enc(id) + "/discard",
      words ? { words } : {},
    ),
  draftJob: (id: string) =>
    post<{ job: JobRef; created: boolean; reason: string }>(
      "records/" + enc(id) + "/draft-job",
      {},
    ),
  // `id` is the contract field; `post_id` is what the original dashboard sent - the hive hub accepts both.
  decide: (id: string, answer: "yes" | "no", words: string) =>
    post<{ ok?: boolean; decided?: unknown }>("decide", {
      id,
      post_id: id,
      answer,
      words,
    }),
  // The owner picked one of the answers a question names; the hub reads
  // what it means from the question itself. `words` is an optional note.
  decideOption: (id: string, option: string, words: string) =>
    post<{ ok?: boolean; answer?: string }>("decide", {
      id,
      post_id: id,
      option,
      words,
    }),
  setSetting: (name: string, value: string) =>
    post<{ ok?: boolean; setting?: Setting }>("settings", { name, value }),
  // Settings -> Computer use (ADR-048): the four writes of setting up on
  // this Mac, in every mode (Off too); each answers with what GET computer
  // sends. Setup builds the helper that holds the two macOS permissions
  // (about fifteen seconds), then checks.
  computerSetup: () => post<ComputerPayload>("computer/setup", {}),
  // Check: the hub starts the helper and reads what macOS grants it, and
  // what it grants hive itself (GET computer starts nothing and answers
  // from the last check). The first check after the hub starts can take 15
  // to 20 seconds. Nothing happens while the helper is not ready.
  computerCheck: () => post<ComputerPayload>("computer/check", {}),
  // Request: the helper asks macOS for one permission (macOS's own prompt)
  // and that pane of System Settings opens. It answers at once, before the
  // owner did anything, so the grant in the answer is normally still
  // false; a later check sees it. 502 "macOS was not asked", with why and
  // what to do by hand, when the helper could not be started.
  computerRequest: (what: GrantKind) =>
    post<ComputerPayload>("computer/request", { what }),
  // Open: that pane of System Settings, with no new question from macOS.
  computerOpen: (what: GrantKind) =>
    post<ComputerPayload>("computer/open", { what }),
  // Restarting the runner: by default it drains - nothing new starts and it
  // swaps in the new build once the runs in flight have ended. `now` is the
  // fast path the operator confirms after seeing the runs in flight: they
  // hold and carry on under the new build. The console's conversations
  // carry on under the new console either way.
  restartNow: (now?: boolean) =>
    post<RestartNowResult>("running/restart", now ? { now: true } : {}),
  // The update banner's "Update and restart" (TASK-093): the hub installs
  // the release update.latest_url names (checksum-verified, signed,
  // smoke-tested) in the background; GET update's `apply` follows it. Once
  // it is in place the hub asks the runner to hold its runs and restart
  // now, and the service's console goes with it. 409 while update.channel
  // resolves to source.
  applyUpdate: () => post<UpdatePayload>("update/apply", {}),
  // Sign-in for a provider: the one in use unless `provider` names another,
  // so the Connect a provider wizard can sign in before it switches. A
  // device flow with an empty `user_code` is a browser sign-in on the
  // machine Hive runs on (Anthropic's CLI): nothing to type, just approve.
  harnessLogin: (provider?: string) =>
    post<HarnessDeviceFlow>("harness/login", provider ? { provider } : {}),
  harnessLoginPoll: (device_code: string, provider?: string) =>
    post<HarnessPollResponse>("harness/login/poll", provider ? { device_code, provider } : { device_code }),
  harnessLoginToken: (token: string, provider?: string) =>
    post<{ login: HarnessLogin }>("harness/login/token", provider ? { token, provider } : { token }),
  harnessLogout: (provider?: string) =>
    post<{ ok: boolean; login: HarnessLogin }>("harness/logout", provider ? { provider } : {}),
  // The speech model's setup: starts the download (202 with the status the
  // console then polls on GET voice), or stops the one running.
  voiceSetup: (model?: string) =>
    post<VoiceStatus>("voice/setup", model ? { model } : {}),
  voiceSetupStop: () => post<VoiceStatus>("voice/setup", { stop: true }),
  voiceUnload: () => post<VoiceStatus>("voice/unload", {}),
  // Removes a model's files (the chosen one by default); `freed` is bytes.
  voiceRemove: (model: string) =>
    api<VoiceStatus & { freed: number }>(
      "voice/model" + query({ id: model }),
      { method: "DELETE", credentials: "same-origin" },
    ),
  // Stop a job's run on whatever machine runs it (this one, a paired or a
  // rented one): the hub writes run.stop as the owner (hive job stop) and
  // the run's watcher stops it within seconds. `requeue` puts the job back
  // in the queue at no cost of an attempt; else it ends cancelled. 409 with
  // the runner's words when the job has no run in flight.
  stopJob: (id: string, requeue: boolean) =>
    post<{ job: string; run: string; executor: string; requeue: boolean }>(
      "jobs/" + enc(id) + "/stop",
      { requeue },
    ),
  harnessCancel: (id: string) =>
    post<{ cancelled: boolean; session: HarnessSession }>(
      "harness/sessions/" + enc(id) + "/cancel",
      {},
    ),
  newTask: (input: NewTaskInput) => post<{ task: Task }>("tasks", input),
  amendTask: (id: string, input: AmendTaskInput) =>
    post<{ task: Task }>("tasks/" + enc(id) + "/amend", input),
  cancelTask: (id: string, reason: string) =>
    post<{ task: Task }>("tasks/" + enc(id) + "/cancel", { reason }),
  // The owner's Merge on a pull request the reviewer handed to them: the hub
  // records the ask and the daemon merges it on GitHub as the owner on its
  // next pass, so the answer is the refreshed state, not the merge.
  // Merge sends the commit of the card the owner pressed (`sha`): the hub
  // refuses the press (409, "The pull request moved") once another commit
  // is the head, so a newer commit is never merged on an older card's word.
  mergeTaskPr: (id: string, sha?: string) =>
    post<{ task: Task; delivery: TaskDelivery }>(
      "tasks/" + enc(id) + "/pr/merge",
      sha ? { sha } : {},
    ),
  mergeProjectPr: (project: string, number: number, sha?: string) =>
    post<{ pr: PrState }>(
      "projects/" + enc(project) + "/prs/" + enc(String(number)) + "/merge",
      sha ? { sha } : {},
    ),
  // The owner moves a task on (done after "good enough", in_progress to hand a
  // review back); `words` reach the task's chat first so the lead reads why.
  setTaskStatus: (id: string, status: TaskStatus, words?: string) =>
    post<{ task: Task }>(
      "tasks/" + enc(id) + "/status",
      words ? { status, words } : { status },
    ),
  // Suggested work: the owner suggests the next item (an agent reviews it) or rules on one.
  suggestWork: (input: SuggestWorkInput) =>
    post<{ suggestion: WorkSuggestion }>("tasks/suggested", input),
  acceptSuggestion: (id: string, input: SuggestionVerdictInput) =>
    post<{ suggestion: WorkSuggestion; task: Task | null }>(
      "tasks/suggested/" + enc(id) + "/accept",
      input,
    ),
  declineSuggestion: (id: string, reason: string) =>
    post<{ suggestion: WorkSuggestion; task: null }>(
      "tasks/suggested/" + enc(id) + "/decline",
      { reason },
    ),
  withdrawSuggestion: (id: string, reason: string) =>
    post<{ suggestion: WorkSuggestion; task: null }>(
      "tasks/suggested/" + enc(id) + "/withdraw",
      reason ? { reason } : {},
    ),
  sendMessage: (project: string, body: string, task_id?: string | null) =>
    post<{ message: Message }>(
      "messages",
      task_id ? { project, task_id, body } : { project, body },
    ),
  approveCompute: (id: string, words: string) =>
    post<{ request: ComputeRequest }>("compute/" + enc(id) + "/approve", {
      words,
    }),
  denyCompute: (id: string, words: string) =>
    post<{ request: ComputeRequest }>("compute/" + enc(id) + "/deny", {
      words,
    }),
  // Project lifecycle (ADR-027) - the same functions `hive init` and `hive remove` run.
  registerProject: (input: RegisterProjectInput) =>
    post<InitResult>("projects", input),
  // The same thing `hive new` does: folder, git, repository, goal, task.
  newProject: (input: NewProjectInput) =>
    post<NewProjectResult>("new-project", input),
  setProjectGoal: (slug: string, text: string) =>
    post<ProjectGoalPayload>(projectPath(slug, "goal"), { text }),
  resetProjectGoal: (slug: string) =>
    post<ProjectGoalPayload>(projectPath(slug, "goal"), { reset: true }),
  // dry_run:true previews; the hub applies only on an explicit false.
  removeProject: (slug: string, dryRun: boolean) =>
    post<RemovePreview>("projects/" + enc(slug) + "/remove", {
      dry_run: dryRun,
    }),
  restoreProject: (slug: string) =>
    post<InitResult>("projects/" + enc(slug) + "/restore", {}),
  // Opens the project's checkout in Finder (Explorer, the desktop's file
  // manager) on the machine Hive runs on.
  openProjectFolder: (slug: string) =>
    post<{ ok: boolean; path: string }>("projects/" + enc(slug) + "/open", {}),
  // Opens a session's folder (or its artifacts folder) the same way.
  chatOpenFolder: (id: string, which: "" | "artifacts" = "") =>
    post<{ ok: boolean; path: string }>("chat/" + enc(id) + "/folder", which ? { which } : {}),
  renameProject: (slug: string, name: string) =>
    post<{ slug: string; name: string; was: string }>(
      "projects/" + enc(slug) + "/rename",
      { name },
    ),
  // Sets what kind of machine the project's jobs need; "" means any machine.
  // Queued jobs follow, running ones keep their machine.
  setProjectNeeds: (slug: string, needs: string) =>
    post<ProjectNeeds>("projects/" + enc(slug) + "/needs", { needs }),
  // `hive move SLUG PATH [--force]`: the project follows its checkout to a new
  // folder; force adopts a checkout that tracks another remote.
  moveProject: (slug: string, path: string, force = false) =>
    post<MovedProject>(
      "projects/" + enc(slug) + "/move",
      force ? { path, force: true } : { path },
    ),
  removeExecutor: (name: string, dryRun: boolean) =>
    post<RemovePreview>("compute/executors/" + enc(name) + "/remove", {
      dry_run: dryRun,
    }),
  // Adding a machine from the console; see AddMachineInput for the three ways.
  addMachine: (input: AddMachineInput) =>
    post<MachineAdded | { pairing: Pairing } | { request: ComputeRequest }>(
      "compute/executors",
      input,
    ),
  // TASK-165: what the owner reads before renting, and the answers on a request a limit refused.
  rentalPreview: (project: string, hours: number) => api<RentalPreview>("compute/preview?project=" + enc(project) + "&hours=" + hours),
  rentRefused: (id: string, raise: boolean) => post<{ request: ComputeRequest }>("compute/" + enc(id) + "/rent", { raise }),
  keepOff: (id: string) => post<{ request: ComputeRequest }>("compute/" + enc(id) + "/keep-off", {}),
  // Rent them now (TASK-184 item e): only the requests the offer listed, by id. The reply says
  // what was filed - each new request beside the refused one it stands for - and what failed.
  refileToday: (ids: string[]) => post<{ filed: string[]; requests: { from: string; request: ComputeRequest }[]; failed: { id: string; error: string }[] }>("compute/refile-today", { ids }),
  letProjectRunOnLinux: (project: string) => post<{ project: string; needs: string }>("compute/linux", { project }),
  // A machine that dials in: a join code for `hive-hand join`, and revoking
  // the device key a hand enrolled with (its next call is refused).
  joinCode: () => post<JoinCode>("machines/join-codes", {}),
  revokeDevice: (device: string) =>
    post<{ device: string }>("machines/devices/" + enc(device) + "/revoke", {}),
  dismissPairing: (name: string) =>
    post<{ dismissed: string }>(
      "compute/pairings/" + enc(name) + "/dismiss",
      {},
    ),
  // The owner's held-out fixtures (ADR-032): `hive evolve setup DIR`, then one
  // write per fixture. The hub answers with counts only and never reads a fixture back.
  heldoutSetup: (dir: string) =>
    post<HeldoutPayload>("heldout", { dir } satisfies HeldoutSetupInput),
  heldoutFixture: (input: HeldoutFixtureInput) =>
    post<HeldoutPayload>("heldout/fixtures", input),
  // Keep Hive running (ADR-038): `hive service install` from the console. dry_run:true previews.
  serviceInstall: (dryRun: boolean) =>
    post<ServiceInstallResult>("service", { dry_run: dryRun }),
  // The daemon's push key (ADR-042): the same steps as `hive cred`. The token
  // is posted once and kept by the hub machine; a set probes every upstream
  // and saves only when they all answer; a refusal carries the public key.
  credToken: (token: string) =>
    post<{ stored_in: string; report: CredReport }>("cred/token", { token }),
  credVaults: () => post<{ vaults: CredVault[] }>("cred/op/vaults", {}),
  credItems: (vault: string) =>
    post<{ vault: string; items: CredItem[] }>("cred/op/items", { vault }),
  credSet: (reference: string, probe = true) =>
    post<{ result: CredSetResult; report: CredReport }>("cred/set", {
      reference,
      probe,
    }),
  credClear: (token: boolean) =>
    post<{ cleared: CredCleared; report: CredReport }>("cred/clear", { token }),
  credGenerate: (replace: boolean) =>
    post<{ generated: CredGenerated }>("cred/generate", { replace }),
  // MCP servers and skills (TASK-022): the same functions `hive mcp` and `hive skill` run.
  addMcp: (input: McpServerInput) => post<{ server: McpServer }>("mcp", input),
  updateMcp: (id: string, input: McpServerPatch) =>
    patch<{ server: McpServer }>("mcp/" + enc(id), input),
  setMcpStatus: (id: string, status: McpStatus) =>
    post<{ server: McpServer }>("mcp/" + enc(id) + "/status", { status }),
  connectMcp: (id: string) =>
    post<McpConnectResult>("mcp/" + enc(id) + "/connect", {}),
  loginMcp: (id: string, input: McpLoginInput = {}) =>
    post<McpLoginState>("mcp/" + enc(id) + "/login", input),
  logoutMcp: (id: string) =>
    post<McpLogoutResult>("mcp/" + enc(id) + "/logout", {}),
  addSkill: (input: SkillInput) => post<{ skill: Skill }>("skills", input),
  updateSkill: (id: string, input: SkillPatch) =>
    patch<{ skill: Skill }>("skills/" + enc(id), input),
  setSkillStatus: (id: string, status: McpStatus) =>
    post<{ skill: Skill }>("skills/" + enc(id) + "/status", { status }),
  // Issue trackers: the same functions `hive tracker` runs. `try` and
  // `test` read the tracker and file nothing; `sync` is one sync now.
  addTracker: (input: TrackerInput) =>
    post<{ tracker: Tracker }>("trackers", input),
  tryTracker: (input: TrackerPatch) => post<TrackerTry>("trackers/try", input),
  updateTracker: (id: string, input: TrackerPatch) =>
    patch<{ tracker: Tracker }>("trackers/" + enc(id), input),
  setTrackerStatus: (id: string, status: TrackerStatus) =>
    post<{ tracker: Tracker }>("trackers/" + enc(id) + "/status", { status }),
  testTracker: (id: string) =>
    post<TrackerTry & { tracker: Tracker }>("trackers/" + enc(id) + "/test", {}),
  syncTracker: (id: string) =>
    post<TrackerSync>("trackers/" + enc(id) + "/sync", {}),
  removeTracker: (id: string) =>
    api<{ removed: string; tasks_kept: number }>("trackers/" + enc(id), {
      method: "DELETE",
      credentials: "same-origin",
    }),
  // Secrets: the same writes `hive secret set` / `hive secret rm` make.
  setSecret: (name: string, value: string) =>
    post<{ secret: SecretEntry }>("secrets", { name, value }),
  removeSecret: (name: string) =>
    post<{ removed: string }>("secrets/" + enc(name) + "/remove", {}),
  // Memory: the same writes an agent's `memory remember` / `memory forget` make.
  rememberMemory: (input: MemoryWrite) =>
    post<MemoryWritten>("memory", input),
  forgetMemory: (input: MemoryWrite) =>
    post<MemoryWritten>("memory/forget", input),
  // Automations: the same checks and writes `hive schedule` and the daemon's
  // manifest sync make; `check` composes the YAML without writing anything.
  checkAutomation: (input: AutomationWrite) =>
    post<AutomationCheck>("automations/check", input),
  writeAutomation: (input: AutomationWrite) =>
    post<AutomationWritten>("automations", input),
  removeAutomation: (project: string, name: string) =>
    post<AutomationWritten & { removed: string }>("automations/remove", {
      project,
      name,
    }),
  automationAction: (
    id: string,
    action: "pause" | "resume" | "end" | "run",
    note = "",
  ) =>
    post<AutomationWritten & { removed?: string }>(
      "automations/" + enc(id) + "/" + action,
      note ? { note } : {},
    ),
  // Role leads: the same functions `hive lead add|pause|resume|end|run` call.
  addLead: (input: LeadInput) => post<{ lead: Lead }>("leads", input),
  leadAction: (
    id: string,
    action: "pause" | "resume" | "end" | "run",
    note = "",
  ) =>
    post<{ lead: Lead }>(
      "leads/" + enc(id) + "/" + action,
      note ? { note } : {},
    ),
  addToolkit: (input: ToolkitInput) =>
    post<{ server?: McpServer; skill?: Skill }>("toolkit", input),
  // Conversations: the chat window's writes, each answering with the row and its live state.
  chatCreate: (input: ChatCreateInput) =>
    post<{ conversation: Conversation }>("chat", input),
  // A Work session's files: put a kept original back over the file (the
  // answer is the session's list again), and open a file, or the folder
  // with path "", with its app on the machine Hive runs on (`reveal` shows
  // it in its folder instead). The hub refuses `open` when the console is not
  // on that machine.
  chatRestore: (id: string, path: string) =>
    post<{ files: WorkFiles }>("chat/" + enc(id) + "/restore", { path }),
  chatOpen: (id: string, path: string, reveal = false) =>
    // `revealed`: the hub showed the file in its folder instead of opening it
    // (it opens documents only, never a file that could run as a program).
    post<{ ok: boolean; revealed?: boolean }>(
      "chat/" + enc(id) + "/open",
      reveal ? { path, reveal: true } : { path },
    ),
  chatSend: (id: string, text: string, attachments: string[] = []) =>
    post<{ conversation: Conversation }>(
      "chat/" + enc(id) + "/message",
      attachments.length ? { text, attachments } : { text },
    ),
  // Steer the running turn: the same body as chatSend, but the text reaches
  // the agent before its next model call instead of waiting behind the turn,
  // and its row is written to the transcript at once (extra.steered: true).
  // With no turn running it falls back to an ordinary send, so the answer is
  // always the row and its live state.
  chatSteer: (id: string, text: string, attachments: string[] = []) =>
    post<{ conversation: Conversation }>(
      "chat/" + enc(id) + "/steer",
      attachments.length ? { text, attachments } : { text },
    ),
  chatModel: (id: string, model: string) =>
    post<{ conversation: Conversation }>("chat/" + enc(id) + "/model", {
      model,
    }),
  chatReasoning: (id: string, reasoning: string) =>
    post<{ conversation: Conversation }>("chat/" + enc(id) + "/reasoning", {
      reasoning,
    }),
  chatAnswer: (id: string, text: string) =>
    post<{ conversation: Conversation }>("chat/" + enc(id) + "/answer", {
      text,
    }),
  // `pending` is the id of the approval the card was drawn from
  // (live.pending.id): the hub answers 409 when another one waits by now,
  // so a yes never lands on a card the owner did not see.
  chatApprove: (
    id: string,
    pending: number,
    decision: "allow" | "always" | "deny",
    reason = "",
  ) =>
    post<{ conversation: Conversation }>(
      "chat/" + enc(id) + "/approve",
      reason ? { id: pending, decision, reason } : { id: pending, decision },
    ),
  // An access card answered. `pending` is the card's id, as for chatApprove.
  // `files` names what chatUpload just kept (decision "files"); `reason` is
  // read by the agent (decision "deny"). "open" and "check" can leave the
  // card where it is: the answer says `opened` or `granted`.
  chatAccess: (
    id: string,
    pending: number,
    decision: ChatAccessDecision,
    extra: { files?: string[]; reason?: string } = {},
  ) =>
    post<ChatAccessAnswer>("chat/" + enc(id) + "/access", {
      id: pending,
      decision,
      ...(extra.files?.length ? { files: extra.files } : {}),
      ...(extra.reason ? { reason: extra.reason } : {}),
    }),
  // A step that waited for the owner, answered. `pending` is the card's id,
  // as for chatApprove. "done": the agent carries on and ticks the line in
  // its plan. "cant": it is told, with `reason` when there is one.
  chatStep: (
    id: string,
    pending: number,
    decision: "done" | "cant",
    reason = "",
  ) =>
    post<{ conversation: Conversation }>(
      "chat/" + enc(id) + "/step",
      reason ? { pending, decision, reason } : { pending, decision },
    ),
  // The shared terminal. Open starts the shell when none runs and is
  // harmless when one does; close ends it and what runs in it.
  chatTerminalOpen: (id: string, cols: number, rows: number) =>
    post<{ terminal: ChatTerminal }>("chat/" + enc(id) + "/terminal/open", {
      cols,
      rows,
    }),
  // `data` is the bytes typed, in base64. One request at a time: two in
  // parallel can arrive out of order and swap keystrokes (shell.tsx sends
  // what is typed meanwhile with the next one).
  chatTerminalInput: (id: string, data: string) =>
    post<{ ok: boolean }>("chat/" + enc(id) + "/terminal/input", { data }),
  chatTerminalResize: (id: string, cols: number, rows: number) =>
    post<{ ok: boolean }>("chat/" + enc(id) + "/terminal/resize", {
      cols,
      rows,
    }),
  chatTerminalClose: (id: string) =>
    post<{ terminal: ChatTerminal }>("chat/" + enc(id) + "/terminal/close", {}),
  // The shared browser. Open starts it when none runs and goes to `url`
  // when one is given; with a size the page is as large as the tab's panel.
  chatBrowserOpen: (
    id: string,
    body: { url?: string; width?: number; height?: number; fit?: boolean } = {},
  ) => post<{ browser: ChatBrowser }>("chat/" + enc(id) + "/browser/open", body),
  chatBrowserNav: (id: string, action: "back" | "forward" | "reload" | "stop") =>
    post<{ browser: ChatBrowser }>("chat/" + enc(id) + "/browser/nav", { action }),
  // One request at a time: two in flight can arrive swapped (browser-live.tsx
  // sends what happens meanwhile with the next one).
  chatBrowserInput: (id: string, events: BrowserInputEvent[]) =>
    post<BrowserInputAnswer>("chat/" + enc(id) + "/browser/input", { events }),
  chatBrowserSelect: (id: string, ref: string, value: string) =>
    post<{ ok: boolean }>("chat/" + enc(id) + "/browser/select", { ref, value }),
  chatBrowserResize: (
    id: string,
    body: { width: number; height: number; fit: boolean; scheme?: BrowserScheme },
  ) => post<{ browser: ChatBrowser }>("chat/" + enc(id) + "/browser/resize", body),
  chatBrowserDialog: (id: string, accept: boolean, text?: string) =>
    post<{ browser: ChatBrowser }>(
      "chat/" + enc(id) + "/browser/dialog",
      text === undefined ? { accept } : { accept, text },
    ),
  chatBrowserTab: (id: string, tab: string, close = false) =>
    post<{ browser: ChatBrowser }>(
      "chat/" + enc(id) + "/browser/tab",
      close ? { id: tab, close: true } : { id: tab },
    ),
  chatBrowserProbe: (id: string, x: number, y: number) =>
    post<BrowserProbe>("chat/" + enc(id) + "/browser/probe", { x, y }),
  // The element at a point, in the shape of lib/pick's ElementPick without
  // its `key`; 404 when nothing is there.
  chatBrowserPick: (id: string, x: number, y: number) =>
    post<{ pick: Record<string, unknown> }>("chat/" + enc(id) + "/browser/pick", { x, y }),
  // Ends the browser; what it was signed in to is kept for the session.
  chatBrowserClose: (id: string) =>
    post<{ browser: ChatBrowser }>("chat/" + enc(id) + "/browser/close", {}),
  chatCancel: (id: string) =>
    post<{ conversation: Conversation }>("chat/" + enc(id) + "/cancel", {}),
  chatClose: (id: string) =>
    post<{ conversation: Conversation }>("chat/" + enc(id) + "/close", {}),
  chatRestart: (id: string) =>
    post<{ conversation: Conversation }>("chat/" + enc(id) + "/restart", {}),
  chatArchive: (id: string) =>
    post<{ conversation: Conversation }>("chat/" + enc(id) + "/archive", {}),
  // Work: an archived session comes back as it was left; a session moves
  // into a Work project, or out of one with "".
  chatUnarchive: (id: string) =>
    post<{ conversation: Conversation }>("chat/" + enc(id) + "/unarchive", {}),
  chatSetWorkProject: (id: string, workProject: string) =>
    post<{ conversation: Conversation }>("chat/" + enc(id) + "/project", { work_project: workProject }),
  // Work projects: removing one keeps its sessions (they stand alone again);
  // what the project remembered goes with it (`memories` facts).
  createWorkProject: (input: WorkProjectInput & { name: string }) =>
    post<{ project: WorkProject }>("work/projects", input),
  updateWorkProject: (id: string, input: WorkProjectInput) =>
    post<{ project: WorkProject }>("work/projects/" + enc(id), input),
  removeWorkProject: (id: string) =>
    api<{ ok: boolean; sessions: number; memories?: number }>("work/projects/" + enc(id), {
      method: "DELETE",
      credentials: "same-origin",
    }),
  chatAuto: (id: string, on: boolean) =>
    post<{ conversation: Conversation }>("chat/" + enc(id) + "/auto", { on }),
  chatLockdown: (id: string, on: boolean) =>
    post<{ conversation: Conversation }>("chat/" + enc(id) + "/lockdown", {
      on,
    }),
  chatAttach: (id: string, project: string) =>
    post<{
      conversation: Conversation;
      attached: { cwd: string; branch: string; base: string; created: boolean };
    }>("chat/" + enc(id) + "/attach", { project }),
  chatTitle: (id: string, title: string) =>
    post<{ conversation: Conversation }>("chat/" + enc(id) + "/title", {
      title,
    }),
  // Read-only apart from one `ask` event: the answer cites ids from the store.
  ask: (input: AskInput) => post<AskAnswer>("ask", input),
};

// The Insights page's "Lifecycle measures" panel: how long a task takes from
// its creation to its merge and where that time goes, how long work waited
// on the owner, how often the reviewer sent work back, how long the main
// branch was red and how much was done twice, from GET /api/v1/measures.
// Each measure comes with the rows it was counted from, so the owner can
// check the number by hand.
// Pure: type imports only, so node --test runs it without a bundler.

import type {
  MeasureLeadTime,
  MeasureOwnerWait,
  MeasurePhase,
  MeasureRed,
  MeasureReview,
  MeasureRework,
  MeasureReworkWhy,
  MeasuresPayload,
} from "./api";
import type { KpiTrend } from "./kpis";

// The Insights page's own ranges: the route answers 1..=90 days and carries
// the window before in each block, so 90 days compares like the others.
export type MeasureRange = "7d" | "30d" | "90d";
export const MEASURE_RANGE_DAYS: Record<MeasureRange, number> = { "7d": 7, "30d": 30, "90d": 90 };

export function measuresPath(days: number, project?: string | null): string {
  const q = new URLSearchParams();
  q.set("days", String(days));
  if (project) q.set("project", project);
  return "measures?" + q.toString();
}

const count = (n: number, one: string, many: string): string => Number(n || 0).toLocaleString("en-US") + " " + (n === 1 ? one : many);
const times = (n: number): string => (n === 1 ? "once" : n === 2 ? "twice" : Number(n || 0).toLocaleString("en-US") + " times");

// "7 days", "30 days"; one day reads as its hours.
export function daysWords(days: number): string {
  return days === 1 ? "24 hours" : days + " days";
}

// Whole minutes as the owner reads them: "55 min", "11 h 44 min", "2 d 3 h".
// From a day up the minutes are dropped: nobody plans by them.
export function durationText(minutes: number): string {
  const m = Math.max(0, Math.round(Number(minutes) || 0));
  if (m < 60) return m + " min";
  if (m < 1440) {
    const rest = m % 60;
    return Math.floor(m / 60) + " h" + (rest ? " " + rest + " min" : "");
  }
  const hours = Math.round(m / 60);
  const rest = hours % 24;
  return Math.floor(hours / 24) + " d" + (rest ? " " + rest + " h" : "");
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

// "Dec 4" for a timestamp, in UTC like the hub's days; "" when it is none.
export function dayText(iso: string): string {
  const t = Date.parse(iso || "");
  if (Number.isNaN(t)) return "";
  const d = new Date(t);
  return MONTHS[d.getUTCMonth()] + " " + d.getUTCDate();
}

// A link the console may follow off the hub: http and https only.
export function httpUrl(url: string): string {
  return /^https?:\/\/[^\s]+$/i.test(url || "") ? url : "";
}

// A job id's last part, as the Lifecycle tab shortens it.
function shortJob(id: string): string {
  const m = /^job-\d{8}T\d{6}Z-([0-9a-f]+)$/.exec(id);
  return m ? m[1] : id;
}

// ----- the comparison with the period before --------------------------------

// The same arrow-and-percent the "Over time" tiles show (lib/kpis.ts
// KpiTrend), from two numbers of the payload, with the words that follow
// the percent so nobody takes it for a share: "49%" + "shorter than in the
// 30 days before". Every measure here is better when it is lower. `time`
// compares how long something took, `rate` how often something happened.
export interface MeasureTrend extends KpiTrend {
  after: string;
}

// Null when the period before held nothing to compare with (`compared` is
// false): then nothing is drawn.
export function measureTrend(now: number, before: number, compared: boolean, kind: "time" | "rate", days: number): MeasureTrend | null {
  if (!compared) return null;
  const prev = "the " + daysWords(days) + " before";
  const pct = before > 0 ? Math.round((Math.abs(now - before) / before) * 100) : null;
  if (now === before || pct === 0) return { arrow: "flat", text: "Same", tone: "neutral", words: "Same as " + prev, after: "as in " + prev };
  const up = now > before;
  const tone = up ? "bad" : "ok";
  const verdict = up ? ": worse" : ": better";
  if (pct === null) return { arrow: "up", text: "Up", tone, words: "Up from none in " + prev + verdict, after: "from none in " + prev };
  const word = kind === "time" ? (up ? "longer" : "shorter") : up ? "more often" : "less often";
  return { arrow: up ? "up" : "down", text: pct + "%", tone, words: (up ? "Up " : "Down ") + pct + "% on " + prev + verdict, after: word + " than in " + prev };
}

// ----- where the time goes --------------------------------------------------

export const MEASURE_PHASES: MeasurePhase[] = ["plan", "queue", "work", "deliver", "review"];

export const MEASURE_PHASE_LABEL: Record<MeasurePhase, string> = {
  plan: "Planning",
  queue: "Waiting for a free agent",
  work: "An agent working",
  deliver: "Waiting for its pull request",
  review: "In review",
};

// What each part covers, for the legend's tooltip.
export const MEASURE_PHASE_HINT: Record<MeasurePhase, string> = {
  plan: "From the task's creation until its first step was queued",
  queue: "A step was queued and no agent was running it",
  work: "An agent was running a step",
  deliver: "Every step had finished and the pull request was not open yet",
  review: "The pull request was open: review, checks, merge",
};

export interface PhasePart {
  phase: MeasurePhase;
  label: string;
  hint: string;
  minutes: number;
  share: number; // whole percent; the five add up to 100 when there is time at all
}

// The five parts in their order, whatever order the hub sent them in, with
// shares that add up to exactly 100 (largest remainders get the leftover).
export function phaseParts(lead: Pick<MeasureLeadTime, "phases"> | null | undefined): PhasePart[] {
  const minutes = MEASURE_PHASES.map((p) => Math.max(0, Number(lead?.phases?.find((x) => x.phase === p)?.minutes) || 0));
  const total = minutes.reduce((a, b) => a + b, 0);
  const exact = minutes.map((m) => (total > 0 ? (m / total) * 100 : 0));
  const share = exact.map(Math.floor);
  let left = total > 0 ? 100 - share.reduce((a, b) => a + b, 0) : 0;
  const byRest = exact.map((e, i) => [e - Math.floor(e), i] as const).sort((a, b) => b[0] - a[0] || a[1] - b[1]);
  for (const [, i] of byRest) {
    if (left <= 0) break;
    share[i] += 1;
    left -= 1;
  }
  return MEASURE_PHASES.map((phase, i) => ({ phase, label: MEASURE_PHASE_LABEL[phase], hint: MEASURE_PHASE_HINT[phase], minutes: minutes[i], share: share[i] }));
}

const lower = (s: string): string => s.charAt(0).toLowerCase() + s.slice(1);

// The bar in one sentence: "Mostly waiting for a free agent: 43% of the
// time."; "" when there is no time to split.
export function biggestPhaseLine(parts: PhasePart[]): string {
  const top = parts.slice().sort((a, b) => b.minutes - a.minutes)[0];
  if (!top || top.minutes <= 0) return "";
  return "Mostly " + lower(top.label) + ": " + top.share + "% of the time.";
}

// The bar read out: "Planning 5%, Waiting for a free agent 43%, …".
export function phaseBarLabel(parts: PhasePart[]): string {
  return parts.map((p) => p.label + " " + p.share + "%").join(", ");
}

// ----- the five measures as tiles -------------------------------------------

// A line under a measure's number: plain words, or the comparison with the
// period before (`trend`, whose `text` is the same said in full). `you`
// marks what waits on the owner.
export interface MeasureLine {
  text: string;
  trend?: MeasureTrend;
  you?: boolean;
}

// One measure as the panel draws it: the number and the lines under it.
export interface MeasureTile {
  value: string;
  tone: "neutral" | "ok" | "bad";
  lines: MeasureLine[];
}

const trendLine = (t: MeasureTrend | null): MeasureLine | "" => (t ? { text: t.text + " " + t.after, trend: t } : "");
const last = (days: number): string => "the last " + daysWords(days);
const lines = (...parts: (string | MeasureLine)[]): MeasureLine[] => parts.filter((t) => t !== "").map((t) => (typeof t === "string" ? { text: t } : t));

export const MEASURE_LABEL = {
  lead_time: "Task to merge",
  owner_wait: "Waited on you",
  review: "Review",
  red: "Main branch pipeline red",
  rework: "Done again",
} as const;
export type MeasureKey = keyof typeof MEASURE_LABEL;
export const MEASURE_KEYS: MeasureKey[] = ["lead_time", "owner_wait", "review", "red", "rework"];

// What a measure counts, in a sentence or two: the first thing its
// "Counted from" list says.
export const MEASURE_HINT: Record<MeasureKey, string> = {
  lead_time: "From a task's creation to the merge of its pull request, for the tasks merged in this period. The time shown is the middle one: half took less, half took more.",
  owner_wait: "The times a pull request was handed to you or a lead asked you something, and how long each waited for you. The time shown is the middle one.",
  review: "Pull requests the reviewer gave a verdict in this period.",
  red: "A red stretch runs from a failed run of the pipeline on a project's main branch to its next run that passed.",
  rework: "Of the steps of the tasks merged in this period, the ones that had to be done a second time.",
};

export function leadTimeTile(l: MeasureLeadTime, days: number): MeasureTile {
  if (!l.tasks) return { value: "Nothing merged", tone: "neutral", lines: lines("No task's pull request merged in " + last(days) + ".") };
  const trend = trendLine(measureTrend(l.median_minutes, l.before.median_minutes, l.before.tasks > 0, "time", days));
  return {
    value: durationText(l.median_minutes),
    tone: "neutral",
    lines: l.tasks === 1 ? lines(trend, "The one task merged took this long.") : lines(trend, "Half of the " + count(l.tasks, "task", "tasks") + " merged took less.", "9 in 10 took under " + durationText(l.p90_minutes) + "."),
  };
}

// A part's time for one task on average: "on average 3 h 45 min a task".
// The parts split the time of all the tasks together, so these averages add
// up to the average task, not to the middle one the headline shows.
export function perTaskText(minutes: number, tasks: number): string {
  return tasks > 0 ? "on average " + durationText(minutes / tasks) + " a task" : "";
}

export function ownerWaitTile(w: MeasureOwnerWait, days: number): MeasureTile {
  if (!w.waits && !w.open) return { value: "Never", tone: "ok", lines: lines("Nothing waited on you in " + last(days) + ".") };
  return {
    value: durationText(w.median_minutes),
    tone: "neutral",
    lines: lines(
      trendLine(measureTrend(w.median_minutes, w.before.median_minutes, w.before.waits > 0, "time", days)),
      w.waits === 1 ? "Work waited on you once." : "Work waited on you " + times(w.waits) + "; half of the waits were shorter.",
      w.open ? { text: w.open === 1 ? "1 still waits on you now." : w.open.toLocaleString("en-US") + " still wait on you now.", you: true } : "Nothing waits on you now.",
    ),
  };
}

// 0.08 changes per pull request reads "8 for every 100 pull requests".
export function changesPer100(r: Pick<MeasureReview, "changes_per_pr">): number {
  return Math.round((Number(r.changes_per_pr) || 0) * 100);
}

// How often work was sent back, from the two counts: the payload's own
// `changes_per_pr` is rounded to two places, and a percent worked out from
// 0.04 against 0.03 says 33% where the counts (23 of 602, 1 of 37) say 41%.
const sentBackRate = (r: { changes: number; pull_requests: number }): number => (r.pull_requests > 0 ? r.changes / r.pull_requests : 0);

// The comparison is on how often work was sent back, so it follows that
// line and not the count of pull requests.
export function reviewTile(r: MeasureReview, days: number): MeasureTile {
  if (!r.pull_requests) return { value: "Nothing reviewed", tone: "neutral", lines: lines("No pull request got a reviewer's verdict in " + last(days) + ".") };
  return {
    value: count(r.pull_requests, "pull request", "pull requests"),
    tone: "neutral",
    lines: lines(
      r.merged.toLocaleString("en-US") + " merged by the reviewer, " + r.handed_over.toLocaleString("en-US") + " handed to you.",
      // "For every 100" only says something once there are a few to count.
      r.changes ? "Sent back for changes " + times(r.changes) + (r.pull_requests >= 10 ? ": " + changesPer100(r) + " for every 100 pull requests." : ".") : "None was sent back for changes.",
      trendLine(measureTrend(sentBackRate(r), sentBackRate(r.before), r.before.pull_requests > 0, "rate", days)),
    ),
  };
}

// `project` is the one the page is narrowed to; without it the measure
// covers every project's main branch.
export function redTile(r: MeasureRed, days: number, project?: string | null): MeasureTile {
  const before = r.before.windows ? "Red " + times(r.before.windows) + " for " + durationText(r.before.minutes) + " in the " + daysWords(days) + " before." : "";
  if (!r.windows) return { value: "Never red", tone: "ok", lines: lines("The pipeline on " + (project ? "the main branch" : "every project's main branch") + " stayed green for the whole " + daysWords(days) + ".", before) };
  return {
    value: durationText(r.minutes),
    tone: r.open ? "bad" : "neutral",
    lines: lines("Red " + times(r.windows) + (r.open ? ", and still red now." : "."), before || "Never red in the " + daysWords(days) + " before."),
  };
}

export function reworkTile(w: MeasureRework, days: number): MeasureTile {
  if (!w.steps) return { value: "Nothing yet", tone: "neutral", lines: lines("No task merged in " + last(days) + ", so there is no step to count.") };
  const before = w.before.steps > 0 ? w.before.share + "% in the " + daysWords(days) + " before." : "";
  return {
    value: w.share + "%",
    tone: w.again ? "neutral" : "ok",
    lines: lines(w.again ? w.again.toLocaleString("en-US") + " of " + count(w.steps, "step", "steps") + (w.again === 1 ? " was" : " were") + " done again." : "None of the " + count(w.steps, "step", "steps") + " had to be done again.", before),
  };
}

// True when the period holds nothing at all: no merge, no wait, no review,
// no red stretch. The panel then says so in one line instead of five zeros.
export function measuresEmpty(p: MeasuresPayload | null | undefined): boolean {
  if (!p) return true;
  return !(p.lead_time?.tasks || p.owner_wait?.waits || p.owner_wait?.open || p.review?.pull_requests || p.red?.windows || p.rework?.steps);
}

export function measuresEmptyLine(days: number, projectName?: string): string {
  return "Nothing merged " + (projectName ? "on " + projectName + " " : "") + "in " + last(days) + ", so there is nothing to measure yet.";
}

// The line under the panel's title.
export function measuresIntro(days: number): string {
  return "How long a task took from its creation to its merge, and what held work up, in " + last(days) + ".";
}

// ----- "Counted from": the rows behind each number --------------------------

// Where a row's link goes: a task's page, or a pull request on its host.
// The component turns it into an href (lib/nav).
export type MeasureLink = { to: "task"; id: string } | { to: "url"; href: string };

export interface MeasureRowPart {
  text: string;
  link: MeasureLink | null;
  mono: boolean; // an id, set in monospace
}

export interface MeasureRow {
  key: string;
  lead: MeasureRowPart; // what was counted: a task, a pull request, a branch
  also: MeasureRowPart | null; // the task's pull request, beside it
  text: string; // what is known about it, in words
  // The job that did the step again, or the fix job of a red stretch: plain
  // text, since the answer carries no run to open. `id` is the whole id.
  job: { text: string; id: string } | null;
  detail: string; // how long, at the row's end
}

export interface CountedFrom {
  summary: string; // the disclosure's line: "Counted from 41 tasks, slowest first"
  note: string; // what the list holds when it is not every row counted
  rows: MeasureRow[];
  more: string; // "and 12 more" when the hub left rows out
}

const taskPart = (id: string): MeasureRowPart => ({ text: id, link: id ? { to: "task", id } : null, mono: true });
const prPart = (number: number, url: string, word: string): MeasureRowPart => {
  const href = httpUrl(url);
  return { text: word + number, link: href ? { to: "url", href } : null, mono: false };
};
const joined = (parts: string[]): string => parts.filter(Boolean).join(" · ");
const moreLine = (n: number): string => (n > 0 ? "and " + n.toLocaleString("en-US") + " more" : "");

export const REWORK_WHY_WORDS: Record<MeasureReworkWhy, string> = {
  after_pull_request: "a step was added after its pull request was open",
  review_changes: "the reviewer asked for changes",
  after_failed_step: "a step was added after another had failed",
};

function leadTimeRows(p: MeasuresPayload): MeasureRow[] {
  return (p.lead_time.items || []).map((i, n) => ({
    key: i.task + ":" + n,
    lead: taskPart(i.task),
    also: i.number > 0 ? prPart(i.number, i.url, "#") : null,
    text: joined([i.title, p.project ? "" : i.project, dayText(i.created_at) && dayText(i.merged_at) ? dayText(i.created_at) + " to " + dayText(i.merged_at) : ""]),
    job: null,
    detail: durationText(i.minutes),
  }));
}

function ownerWaitRows(p: MeasuresPayload): MeasureRow[] {
  return (p.owner_wait.items || []).map((i, n) => {
    const open = !i.to;
    const from = dayText(i.from);
    return {
      key: i.kind + ":" + (i.task || i.number) + ":" + n,
      lead: i.kind === "task" ? taskPart(i.task) : prPart(i.number, i.url, "Pull request #"),
      also: null,
      text: joined([i.kind === "task" ? "The lead asked you" : "The reviewer handed it to you", p.project ? "" : i.project, from ? (open ? "since " + from : dayText(i.to) && dayText(i.to) !== from ? from + " to " + dayText(i.to) : from) : ""]),
      job: null,
      detail: open ? "Waiting for " + durationText(i.minutes) : durationText(i.minutes),
    };
  });
}

function reviewRows(p: MeasuresPayload): MeasureRow[] {
  return (p.review.items || []).map((i, n) => ({
    key: i.project + "#" + i.number + ":" + n,
    lead: prPart(i.number, i.url, "Pull request #"),
    also: null,
    text: joined([[i.changes ? "Sent back " + times(i.changes) : "", i.handed_over ? (i.changes ? "handed to you" : "Handed to you") + (i.handed_over > 1 ? " " + times(i.handed_over) : "") : ""].filter(Boolean).join(", "), p.project ? "" : i.project]),
    job: null,
    detail: i.merged ? "Merged" : "Not merged yet",
  }));
}

function redRows(p: MeasuresPayload): MeasureRow[] {
  return (p.red.items || []).map((i, n) => {
    const open = !i.to;
    return {
      key: i.project + ":" + i.from + ":" + n,
      // What was broken comes first: the workflows that failed.
      lead: { text: i.failed?.length ? i.failed.join(", ") + " failed" : "The pipeline failed", link: null, mono: false },
      also: null,
      text: joined([
        p.project ? "" : i.project,
        i.branch,
        dayText(i.from) ? "from " + dayText(i.from) : "",
        open ? "still red" : i.green_by ? "green again by " + i.green_by : "green again",
      ]),
      job: i.fix_job ? { text: "fix job " + shortJob(i.fix_job), id: i.fix_job } : null,
      detail: open ? "Red for " + durationText(i.minutes) : durationText(i.minutes),
    };
  });
}

function reworkRows(p: MeasuresPayload): MeasureRow[] {
  return (p.rework.items || []).map((i, n) => ({
    key: i.task + ":" + i.job + ":" + n,
    lead: taskPart(i.task),
    also: null,
    text: joined([sentenceCase(REWORK_WHY_WORDS[i.why] ?? String(i.why || "")), p.project ? "" : i.project]),
    job: i.job ? { text: "job " + shortJob(i.job), id: i.job } : null,
    detail: "",
  }));
}

function sentenceCase(s: string): string {
  return s.charAt(0).toUpperCase() + s.slice(1);
}

// The rows behind one measure; null when there is none to list (a period
// that was never red has nothing to open).
export function countedFrom(p: MeasuresPayload, key: MeasureKey): CountedFrom | null {
  const listed = (rows: MeasureRow[], more: number) => rows.length + Math.max(0, more || 0);
  switch (key) {
    case "lead_time": {
      const rows = leadTimeRows(p);
      if (!rows.length) return null;
      return { summary: "Counted from " + count(p.lead_time.tasks, "task", "tasks") + (p.lead_time.tasks > 1 ? ", slowest first" : ""), note: "", rows, more: moreLine(p.lead_time.items_more) };
    }
    case "owner_wait": {
      const rows = ownerWaitRows(p);
      if (!rows.length) return null;
      return { summary: "Counted from " + count(p.owner_wait.waits, "wait", "waits") + (p.owner_wait.waits > 1 ? ", longest first" : ""), note: "", rows, more: moreLine(p.owner_wait.items_more) };
    }
    case "review": {
      const rows = reviewRows(p);
      if (!rows.length) return null;
      const n = listed(rows, p.review.items_more);
      return {
        summary: "Counted from " + count(p.review.pull_requests, "pull request", "pull requests"),
        note: n === 1 ? "Listed is the one that was sent back or handed to you." : "Listed are the " + n.toLocaleString("en-US") + " that were sent back or handed to you, most first.",
        rows,
        more: moreLine(p.review.items_more),
      };
    }
    case "red": {
      const rows = redRows(p);
      if (!rows.length) return null;
      return { summary: "Counted from " + count(p.red.windows, "red stretch", "red stretches"), note: "", rows, more: moreLine(p.red.items_more) };
    }
    case "rework": {
      const rows = reworkRows(p);
      if (!rows.length) return null;
      const n = listed(rows, p.rework.items_more);
      return {
        summary: "Counted from " + count(p.rework.steps, "step", "steps"),
        note: n === 1 ? "Listed is the one done again." : "Listed are the " + n.toLocaleString("en-US") + " done again.",
        rows,
        more: moreLine(p.rework.items_more),
      };
    }
  }
}

// The words and the order of the Sessions page's Background section: the
// work the fleet does on its own (self-improvement, pull request reviews,
// research, the leads' sittings, votes, clean-up), listed like the owner's
// own sessions and opened the same way (`GET /api/v1/chat/background`).
// Kept apart from the page so the rules are tested without a browser.

import type { BackgroundCategory, BackgroundSession, HarnessStep } from "@/lib/api";
import type { Tone } from "@/components/chat/task-groups";

// The chips over the list, in order. `all` is the page's own first chip.
export const BACKGROUND_CATEGORIES: { id: BackgroundCategory; label: string; hint: string }[] = [
  { id: "improve", label: "Self-improvement", hint: "Changes the agents make and measure on their own: improvements, experiments, measurements." },
  { id: "review", label: "Reviews", hint: "An agent reading a pull request before it merges." },
  { id: "research", label: "Research", hint: "Agents looking into what failed, what to do next or a question, and writing what they found to the board." },
  { id: "lead", label: "Leads", hint: "A project lead's sitting: answering messages, planning tasks, finding the next work." },
  { id: "vote", label: "Votes", hint: "Agents voting on each other's suggestions." },
  { id: "other", label: "Other", hint: "Checks and automations on a schedule, repairs of a failed pipeline, the daily clean-up and one-off jobs." },
];

export function isBackgroundCategory(v: string | null | undefined): v is BackgroundCategory {
  return BACKGROUND_CATEGORIES.some((c) => c.id === v);
}

// What one session is, in a word, after its job's kind. A kind this build
// does not know reads as its own name, capitalised, never as an identifier
// with underscores.
const KIND_WORD: Record<string, string> = {
  improve: "Improvement",
  experiment: "Experiment",
  baseline: "Measurement",
  review: "Review",
  reflect: "Research",
  onboard: "Onboarding",
  answer: "Answer",
  lead: "Lead sitting",
  ballot: "Vote",
  clean: "Clean-up",
  task: "Job",
};

export function backgroundKindWord(kind: string): string {
  const k = (kind || "").trim().toLowerCase();
  if (KIND_WORD[k]) return KIND_WORD[k];
  const spaced = k.replace(/[_-]+/g, " ");
  return spaced ? spaced.charAt(0).toUpperCase() + spaced.slice(1) : "Job";
}

// A job's title as a person reads it. The runner writes ids into it - the
// post of the suggestion or the question, the job it retries - and in a
// list they push the words out of the row: "Implement suggestion
// 20260911T061200Z-aurora-2: the price list ..." reads "Implement
// suggestion: the price list ...". Only an id that a colon follows goes, so
// what is left is still a sentence; the whole title is the row's tooltip
// and the id stands in the Brief tab (Source, Job).
const TITLE_ID = /\s+(?:job-)?\d{8}T\d{6}Z-[A-Za-z0-9-]+(?=:)/g;
export function backgroundTitle(title: string, kind: string): string {
  return (title || "").replace(TITLE_ID, "").trim() || backgroundKindWord(kind);
}

const FINISHED = new Set(["done", "failed", "cancelled"]);

export const backgroundFinished = (s: Pick<BackgroundSession, "job_status">): boolean => FINISHED.has(s.job_status);
export const backgroundWorking = (s: Pick<BackgroundSession, "job_status">): boolean => s.job_status === "leased";
export const backgroundPaused = (s: Pick<BackgroundSession, "job_status" | "lead_paused">): boolean => s.job_status === "queued" && !!s.lead_paused;

// How a run's summary opens when its agent followed the brief: one of four
// outcome words, then the end of the line or a separator - the same rule
// the runner reads it by (crates/hive-runner/src/brief.rs outcome_code), so
// "done - fixed the parser" is an outcome and "failed tests now pass" is
// words. `text` is what was said after the word, for a line that already
// shows the word as its chip.
const OUTCOMES = ["done", "blocked", "failed", "nothing-to-do"] as const;
export type Outcome = (typeof OUTCOMES)[number] | "";
const SEPARATOR = /^[:\-\u2014\u2013;.,]/;

export function outcomeOf(result: string | null | undefined): { code: Outcome; text: string } {
  const whole = (result || "").trim().replace(/^summary:\s*/i, "");
  const text = whole.replace(/^[*`]+/, "");
  const lead = /^[A-Za-z_-]*/.exec(text)?.[0] ?? "";
  const word = lead.replace(/-+$/, "").toLowerCase().replace(/_/g, "-");
  if (!(OUTCOMES as readonly string[]).includes(word)) return { code: "", text: whole };
  const rest = text.slice(lead.length).replace(/^[*`]+/, "").trimStart();
  if (rest && !SEPARATOR.test(rest)) return { code: "", text: whole };
  const said = rest.replace(/^[:\-\u2014\u2013;.,]+\s*/, "");
  return { code: word as Outcome, text: said.charAt(0).toLocaleUpperCase("en-US") + said.slice(1) };
}

export interface BackgroundMood {
  word: string;
  tone: Tone;
  // What the row's icon says: a status the console's status icon knows.
  icon: "running" | "done" | "failed" | "queued" | "paused" | "neutral";
  // Never Pip holding a note: a background session asks nothing of the owner.
  pip: "working" | "happy" | "worried" | "curious" | "asleep";
  dot: string;
}

// One word per state, the same on the row, the header and the tab. A
// finished job reads by what its agent reported: a run that found nothing
// to do is not a failure, and one that says it was blocked is not done.
export function backgroundMood(s: Pick<BackgroundSession, "job_status" | "lead_paused" | "status" | "result">): BackgroundMood {
  const outcome = outcomeOf(s.result).code;
  switch (s.job_status) {
    case "leased":
      return { word: s.status === "running" ? "Working" : "Starting", tone: "run", icon: "running", pip: "working", dot: "bg-primary" };
    case "waiting":
      return { word: "Waiting", tone: "neutral", icon: "queued", pip: "curious", dot: "bg-muted-foreground/50" };
    case "queued":
      return { word: backgroundPaused(s) ? "Paused" : "Queued", tone: "neutral", icon: "queued", pip: "curious", dot: "bg-muted-foreground/50" };
    case "blocked":
      return { word: "Blocked", tone: "neutral", icon: "paused", pip: "curious", dot: "bg-warn" };
    case "done":
      if (outcome === "nothing-to-do") return { word: "Nothing to do", tone: "neutral", icon: "done", pip: "happy", dot: "bg-ok/50" };
      if (outcome === "blocked") return { word: "Blocked", tone: "bad", icon: "failed", pip: "worried", dot: "bg-bad" };
      if (outcome === "failed") return { word: "Failed", tone: "bad", icon: "failed", pip: "worried", dot: "bg-bad" };
      return { word: "Done", tone: "ok", icon: "done", pip: "happy", dot: "bg-ok" };
    case "failed":
      return { word: outcome === "blocked" ? "Blocked" : "Failed", tone: "bad", icon: "failed", pip: "worried", dot: "bg-bad" };
    case "cancelled":
      return { word: "Cancelled", tone: "neutral", icon: "neutral", pip: "asleep", dot: "bg-muted-foreground/50" };
  }
  // A state this build does not know yet: shown as words, not an identifier.
  const spaced = (s.job_status || "").trim().replace(/[_-]+/g, " ");
  return { word: spaced ? spaced.charAt(0).toUpperCase() + spaced.slice(1) : "Unknown", tone: "neutral", icon: "neutral", pip: "curious", dot: "bg-muted-foreground/50" };
}

// The local day is important near midnight. Don't spend the width of a
// phone on today's date; keep the year when it is not this one.
export function waitTime(until: string | undefined, now: number): string {
  if (!until) return "";
  const due = new Date(until);
  if (!Number.isFinite(due.getTime())) return "";
  const today = new Date(now);
  return due.toLocaleString(undefined, {
    ...(due.toDateString() === today.toDateString() ? {} : {
      month: "short", day: "numeric",
      ...(due.getFullYear() === today.getFullYear() ? {} : { year: "numeric" }),
    }),
    hour: "numeric", minute: "2-digit",
  });
}

// Why a job without a timer hasn't started.
export function backgroundWaitReason(s: Pick<BackgroundSession, "job_status" | "lead_paused">): string {
  if (backgroundPaused(s)) return "This lead is paused.";
  if (s.job_status === "blocked") return "Held back until what it needs is there.";
  return "Waiting for a free agent. It starts by itself.";
}

// The quiet line under an open session: whose work this is and what the
// owner can do about it. A session that has not started was not "ran".
export function backgroundFootnote(s: Pick<BackgroundSession, "job_status" | "lead_paused" | "session">): string {
  if (backgroundPaused(s)) return "An agent can take this job once the lead resumes.";
  if (s.job_status === "waiting") return "This job will return to the queue automatically. No agent is needed while it waits.";
  if (backgroundWorking(s)) return "Agents run this on their own. Stop ends this run; to change what they work on, start a session or give a task.";
  // Over, with no run of it in the store: closed before an agent took it
  // (superseded, cancelled), or run where no record was kept (a job can end
  // with commits and no run here). Which of the two the store cannot say,
  // so the line claims neither.
  if (backgroundFinished(s) && !s.session) return "Agents queued this on their own; no run of it is recorded here. To follow it up, start a session or give a task.";
  if (backgroundFinished(s)) return "Agents ran this on their own. To follow it up, start a session or give a task.";
  return "Agents queued this on their own and will run it without you. To change what they work on, start a session or give a task.";
}

// A retry's queue age starts when it rejoined, not when its last run ended.
export const backgroundQueuedAt = (s: Pick<BackgroundSession, "queued_at" | "created_at">): string => s.queued_at || s.created_at;

export function backgroundAt(s: Pick<BackgroundSession, "job_status" | "queued_at" | "ended_at" | "updated_at" | "started_at" | "created_at">): string {
  if (s.job_status === "queued") return backgroundQueuedAt(s);
  return s.ended_at || s.updated_at || s.started_at || s.created_at || "";
}

// "ran 505 times": the same work, queued again and again, is one row.
export function repeatWords(runs: number): string {
  return runs > 1 ? "ran " + runs.toLocaleString("en-US") + " times" : "";
}

// What a finished row says it came to: its result without the outcome
// word the chip already shows. Empty while it runs or when nothing was said.
export function backgroundResultLine(s: Pick<BackgroundSession, "job_status" | "result">): string {
  if (!backgroundFinished(s)) return "";
  return outcomeOf(s.result).text;
}

// The fold a row stands for: one project, kind and title. A fold that got a
// newer job moves to the top of the polled list; the row an older page held
// for it must go, so the page keys rows by this, not by the job.
export const foldKey = (s: Pick<BackgroundSession, "project" | "kind" | "title">): string => s.project + "\n" + s.kind + "\n" + s.title;

// The polled list with the older pages the owner asked for under it: each
// fold once (the polled row wins), unfinished first as the hub sent them,
// then finished newest first.
export function mergeBackground(polled: BackgroundSession[], older: BackgroundSession[]): BackgroundSession[] {
  const seen = new Set<string>();
  const out: BackgroundSession[] = [];
  for (const s of polled) {
    const k = foldKey(s);
    if (seen.has(k)) continue;
    seen.add(k);
    out.push(s);
  }
  const rest = older.filter((s) => {
    const k = foldKey(s);
    if (seen.has(k)) return false;
    seen.add(k);
    return true;
  });
  rest.sort((a, b) => b.created_at.localeCompare(a.created_at) || b.job.localeCompare(a.job));
  return [...out, ...rest];
}

// How many finished rows the section shows before "Show more".
export const BACKGROUND_SHOWN = 5;

// The rows on screen: every one still going, then the newest finished ones
// (all of them once the owner asked for more).
export function shownBackground(rows: BackgroundSession[], all: boolean): { going: BackgroundSession[]; finished: BackgroundSession[]; hidden: number } {
  const going = rows.filter((s) => !backgroundFinished(s));
  const done = rows.filter(backgroundFinished);
  const finished = all ? done : done.slice(0, BACKGROUND_SHOWN);
  return { going, finished, hidden: done.length - finished.length };
}

const DAY_MS = 86_400_000;

// Where the finished rows turn older than a day: the index of the first
// one queued more than 24 hours before `now`, -1 when none is. The chips
// and the heading count the last day (and whatever still goes), by the
// same rule on the hub; the rows from here on are the ones they leave
// out, and the list draws a line there so "Reviews 2" over five rows reads
// as two of today and three from before.
export function olderFrom(finished: Pick<BackgroundSession, "created_at">[], now: number): number {
  return finished.findIndex((s) => {
    const at = Date.parse(s.created_at);
    return Number.isFinite(at) && at < now - DAY_MS;
  });
}

// The line under the section's heading: how much is going on right now.
export function workingWords(working: number): string {
  if (working <= 0) return "Nothing running right now";
  return working === 1 ? "1 agent working now" : working.toLocaleString("en-US") + " agents working now";
}

// Who queued the job, as the brief's bubble names them.
export function askedBy(createdBy: string, agentName: (id: string) => string): string {
  const by = (createdBy || "").trim();
  if (!by || by === "daemon") return "The runner asked";
  if (by === "human" || by === "owner") return "You asked";
  return agentName(by) + " asked";
}

// The run's own last word (a top-level `exit` step) is how the harness
// ended, not something the agent did: the view says how it ended in its
// closing line, so the step is left out of the transcript. A helper's exit
// (depth 1) stays: it closes the helper's stretch.
export function transcriptSteps(steps: HarnessStep[]): HarnessStep[] {
  return steps.filter((s) => !(s.kind === "exit" && !(s.depth ?? 0)));
}


// How much of the result must already stand in the run's last message for
// the rest to be the runner's bookkeeping and not news.
const SAID_SHARE = 0.5;
const SAID_MIN = 40;

const flat = (t: string) => t.replace(/\s+/g, " ").trim().toLowerCase();

// Why a run stopped before its agent finished, for the closing box, with
// nothing said twice. The run's status word goes when it is the word the
// box already leads with ("Cancelled" under "Cancelled"), and the run's
// error goes when the job's result, shown right below it, already holds it:
// a stop leaves "cancelled by the owner" on the run and on the job both.
// `word` is the run's status in words; "" when the run finished by itself.
export function endedEarlyWords(o: { word: string; error: string; moodWord: string; result: string; resultShown: boolean }): string {
  if (!o.word) return "";
  const error = (o.error || "").trim();
  const held = o.resultShown && !!error && flat(o.result).includes(flat(error));
  const sentence = /[.!?]$/.test(error) ? error : error + ".";
  const why = error && !held ? sentence.charAt(0).toLocaleUpperCase("en-US") + sentence.slice(1) : "";
  if (o.word.toLowerCase() === o.moodWord.toLowerCase()) return why;
  return ["The run ended early: " + o.word + ".", why].filter(Boolean).join(" ");
}

// Whether the job's result says something the transcript does not already
// end with. An agent's summary is its last message and the job's result
// both, and the runner often adds a note of its own after it ("(verify
// exit 0)", "(verified earlier by hook at ...)"): when the message holds
// the result, or the first half of it, the closing line would only repeat
// what stands right above it. The runner's own verdict ("1 commit(s) but
// verify exit 1; nothing landed") shares no opening with the message, and
// then the closing line carries it. The whole result is in the Brief tab
// either way.
export function resultAddsWords(result: string, steps: HarnessStep[]): boolean {
  const r = flat((result || "").replace(/^summary:\s*/i, ""));
  if (!r) return false;
  for (let i = steps.length - 1; i >= 0; i--) {
    const s = steps[i];
    if (s.kind !== "assistant" || (s.depth ?? 0) !== 0 || !s.content.trim()) continue;
    const said = flat(s.content);
    if (said.includes(r) || r.includes(said.replace(/^summary:\s*/, ""))) return false;
    // The longest opening of the result the message holds: if one of n
    // characters is there, every shorter one is, so halve the search.
    let lo = 0;
    let hi = r.length;
    while (lo < hi) {
      const mid = Math.ceil((lo + hi) / 2);
      if (said.includes(r.slice(0, mid))) lo = mid;
      else hi = mid - 1;
    }
    return lo < Math.max(SAID_MIN, r.length * SAID_SHARE);
  }
  return true;
}

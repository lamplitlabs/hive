"use client";

import { useState } from "react";
import { ArrowUpRightIcon, ChevronDownIcon, CircleCheckIcon, CircleIcon } from "lucide-react";
import { Confirm } from "@/components/hive/confirm";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import { post } from "@/lib/api";
import { rel } from "@/lib/format";
import { invalidate } from "@/lib/use-api";
import { cn } from "@/lib/utils";
import { finishable, finishedWords, outcomeList, results, type Outcome, type OutcomeState } from "./outcomes";
import { TONE_TEXT } from "./task-groups";

const seenKey = "hive.outcomes.seen";
const link = "inline-flex min-h-8 items-center gap-1 text-[13px] font-medium text-primary hover:underline focus-visible:outline-2 focus-visible:outline-ring";

function lastSeen() {
  try {
    return Number(localStorage.getItem(seenKey)) || 0;
  } catch {
    return 0;
  }
}

// Ends results as they stand: the revision the owner was shown goes along,
// and the hub leaves one that changed since alone.
async function finish(items: Outcome[]) {
  const r = await post<{ finished: number }>("outcomes", {
    action: "finish",
    items: items.map(({ id, revision }) => ({ id, revision })),
  });
  // A finished result takes its task or session out of the queue as well.
  invalidate((p) => p.startsWith("chat") || p.startsWith("tasks"));
  return r;
}

interface Navigation {
  onOpen: (id: string) => void;
  onOpenTask: (id: string) => void;
  onOpenJob: (id: string) => void;
  reload: () => Promise<void>;
}

function OutcomeDetails({ item, now, onOpen, onOpenTask, onOpenJob, reload }: Navigation & { item: Outcome; now: number }) {
  // Keep the revision the owner started editing, even when a poll brings
  // back new checks. The server refuses to overwrite a newer revision.
  const [draft, setDraft] = useState<{ revision: number; text: string } | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const checks = draft?.text.split("\n").map((line) => line.trim()).filter(Boolean);
  const stale = draft && draft.revision !== item.revision;
  const pr = item.number ? `PR #${item.number}` : "";
  async function submit(action: "resume" | "edit" | "finish") {
    setBusy(true);
    setError("");
    try {
      if (action === "finish") await finish([item]);
      else await post("outcomes", { id: item.id, revision: draft?.revision ?? item.revision, action, checks });
      setDraft(null);
    } catch (e) {
      setError(e instanceof Error ? e.message : "Could not update this task. Try again.");
    } finally {
      await reload();
      setBusy(false);
    }
  }
  return (
    <div className="mb-3 grid min-w-0 gap-2 rounded-lg bg-muted/60 px-3 py-2 text-sm [overflow-wrap:anywhere] sm:px-4">
      <div className="flex flex-wrap items-center justify-between gap-x-2">
        <h3 className="font-medium">Success checks</h3>
        {!draft && item.state !== "cancelled" ? (
          <button type="button" className={link} disabled={busy} onClick={() => {
            setError("");
            setDraft({ revision: item.revision, text: item.checks.join("\n") });
          }}>{item.checks.length ? "Edit checks" : "Add checks"}</button>
        ) : null}
      </div>
      {draft ? (
        <form className="grid gap-2" onSubmit={(e) => { e.preventDefault(); void submit("edit"); }}>
          <label className="grid gap-1 text-[13px] text-muted-foreground">
            One check per line. New checks need fresh evidence.
            <Textarea className="min-h-28 bg-card text-foreground" value={draft.text} disabled={busy}
              onChange={(e) => setDraft({ ...draft, text: e.target.value })} />
          </label>
          {stale ? <p role="alert">The checks changed while you were editing. Cancel to see the new version.</p> : null}
          <div className="flex gap-2">
            <Button size="sm" type="submit" disabled={busy || !!stale || !checks?.length}>Save checks</Button>
            <Button size="sm" type="button" variant="ghost" disabled={busy} onClick={() => { setDraft(null); setError(""); }}>Cancel</Button>
          </div>
        </form>
      ) : item.checks.length ? (
        <ul className="grid gap-2">
          {item.checks.map((check, i) => (
            <li className="flex items-start gap-2" key={i}>
              {item.evidence[i] ? <CircleCheckIcon className="mt-0.5 size-4 shrink-0 text-ok" aria-label="Evidence recorded" />
                : <CircleIcon className="mt-0.5 size-4 shrink-0 text-muted-foreground" aria-label="Not verified" />}
              <div className="min-w-0">{check}
                {item.evidence[i] ? <p className="whitespace-pre-wrap text-[13px] text-muted-foreground">{item.evidence[i]}</p> : null}
              </div>
            </li>
          ))}
        </ul>
      ) : <p className="text-muted-foreground">No checks recorded.</p>}
      {error ? <p role="alert" className="text-bad">{error}</p> : null}
      {item.request && item.request !== item.title ? (
        <details>
          <summary className="cursor-pointer text-[13px] font-medium text-muted-foreground">Original request</summary>
          <p className="mt-1 whitespace-pre-wrap">{item.request}</p>
        </details>
      ) : null}
      <div className="flex flex-wrap items-center gap-x-3 border-t pt-1 text-xs text-muted-foreground">
        <time dateTime={item.at} title={item.at}>{rel(item.at, now)}</time>
        {item.reviewer ? <span>Reviewer: {item.reviewer}</span> : null}
        {item.sha ? <code title={item.sha}>{item.sha.slice(0, 8)}</code> : null}
        {/^https?:\/\//i.test(item.url) ? (
          <a href={item.url} className={link} target="_blank" rel="noreferrer">{pr || "Pull request"} <ArrowUpRightIcon aria-hidden className="size-3.5" /></a>
        ) : pr}
        {item.job ? <button className={link} onClick={() => onOpenJob(item.job)}>Verification run</button> : null}
        <button className={cn(link, "sm:ml-auto")} onClick={() => item.session ? onOpen(item.session) : onOpenTask(item.id)}>
          {item.session ? "Open session" : "Open task"} <ArrowUpRightIcon aria-hidden className="size-3.5" />
        </button>
        {item.can_finish && !draft ? <Button size="sm" variant="outline" disabled={busy} title="End it as it stands, without a check"
          onClick={() => void submit("finish")}>Finish</Button> : null}
        {item.can_resume && !draft ? <Button size="sm" disabled={busy} onClick={() => void submit("resume")}>
          {item.state === "finished" ? "Verify anyway" : "Resume verification"}
        </Button> : null}
      </div>
    </div>
  );
}

interface HistoryProps extends Navigation {
  items: Outcome[];
  search: string;
  now: number;
  error: string;
  onClear: () => void;
}

export function OutcomeHistory({ items, search, now, error, onClear, ...navigation }: HistoryProps) {
  const [seen, setSeen] = useState(lastSeen);
  const [history, setHistory] = useState(false);
  const [filter, setFilter] = useState<OutcomeState | "all">("all");
  const [expanded, setExpanded] = useState("");
  const [limit, setLimit] = useState(3);
  const [asking, setAsking] = useState(false);
  const searching = !!search.trim();
  const all = history || searching;
  const updates = outcomeList(items, search, all ? "all" : seen);
  const counts = new Map<OutcomeState, number>();
  for (const item of updates) counts.set(item.state, 1 + (counts.get(item.state) || 0));
  const filtered = filter === "all" ? updates : updates.filter((item) => item.state === filter);
  const endable = error ? [] : finishable(filtered, filter);
  const shown = filtered.slice(0, all ? Math.max(limit, 12) : limit);
  function select(state: typeof filter) {
    setFilter(state);
    setExpanded("");
    setLimit(3);
    setAsking(false);
  }
  function markSeen() {
    // Use the newest observed server timestamp, not the browser clock: a
    // change between polling and clicking must still be new on the next visit.
    const latest = Date.parse(items[0].at);
    if (!latest) return;
    setSeen(latest);
    select("all");
    try { localStorage.setItem(seenKey, String(latest)); } catch { /* Private browsing. */ }
  }
  return (
    <section aria-label="Task outcomes" className="min-w-0 rounded-xl border bg-card px-3 pt-3 sm:px-5">
      <div className="flex flex-wrap items-center justify-between gap-x-3">
        <h2 className="text-lg font-semibold tracking-tight">{all ? "All history" : "Since you were away"}</h2>
        <div className="flex items-center gap-2 text-xs text-muted-foreground">
          {!all && seen ? <span>Last seen {rel(new Date(seen).toISOString(), now)}</span> : null}
          {!all && items.length && updates.length && !error ? <button className={link} onClick={markSeen}>Mark as seen</button> : null}
          {searching ? <button className={link} onClick={() => { select("all"); onClear(); }}>Clear search</button> : null}
        </div>
      </div>
      <div className="flex flex-wrap items-center justify-between gap-x-4 border-b text-[13px] font-medium">
        {(["all", ...Object.keys(results)] as (typeof filter)[]).map((state) => {
          const count = state === "all" ? updates.length : counts.get(state);
          if (!count && state !== filter && state !== "all") return null;
          const label = state === "all" ? `All ${count}` : state === "needs_you" ? `${count || 0} ${count === 1 ? "needs" : "need"} you`
            : `${count || 0} ${results[state].word.toLowerCase()}`;
          return (
            <button key={state} type="button" aria-pressed={filter === state} onClick={() => select(state)}
              className="-mb-px min-h-10 border-b-2 border-transparent text-muted-foreground hover:text-foreground focus-visible:outline-2 focus-visible:outline-ring aria-pressed:border-primary aria-pressed:text-primary">
              {label}
            </button>
          );
        })}
        {!searching ? <button className={link} onClick={() => { select("all"); setHistory(!history); }}>
          {history ? "Recent updates" : "All history"} <span aria-hidden>→</span>
        </button> : null}
      </div>
      {error ? <p role="alert" className="py-2 text-sm text-bad">Couldn’t refresh outcomes. <button className={link} onClick={navigation.reload}>Try again</button></p> : null}
      {!error && !filtered.length ? <p role="status" className="py-3 text-sm text-muted-foreground">
        {searching || filter !== "all" ? "No matching outcomes." : history ? "No outcomes yet." : "No new updates."}
      </p> : null}
      {endable.length > 1 ? (
        <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 border-b py-2 text-[13px] text-muted-foreground">
          <span>{endable.length} can be finished without a check.</span>
          <Button size="sm" variant="outline" aria-expanded={asking} onClick={() => setAsking(!asking)}>Finish all {endable.length}</Button>
        </div>
      ) : null}
      <Confirm
        open={asking && endable.length > 1}
        onOpenChange={setAsking}
        title={`Finish ${endable.length} results?`}
        description={"They move to Done and say Finished, not Verified; All history keeps them. Nothing is checked, and no branch, pull request or file is touched. Work that still runs or waits for your review stays as it is"
          + (filter === "needs_you" ? "." : ", and so does anything that needs you.")}
        action={`Finish all ${endable.length}`}
        dismiss="Keep them"
        onConfirm={async () => {
          const asked = endable.length;
          const { finished } = await finish(endable);
          await navigation.reload();
          select("all");
          return finishedWords(asked, finished);
        }}
        success={(words) => String(words)}
      />
      <ul className="divide-y">
        {shown.map((item) => {
          const { word, tone } = results[item.state];
          const open = expanded === item.id;
          const number = item.number && !item.note.includes(`#${item.number}`) ? `PR #${item.number}` : "";
          return (
            <li key={item.id} className="min-w-0">
              <button type="button" aria-expanded={open} onClick={() => setExpanded(open ? "" : item.id)}
                className="grid w-full min-w-0 grid-cols-[minmax(0,1fr)_auto] items-center gap-x-2 gap-y-0.5 py-3 text-left hover:bg-muted/40 focus-visible:outline-2 focus-visible:outline-ring">
                <span className={cn("text-[15px] font-medium leading-5", open ? "[overflow-wrap:anywhere]" : "truncate")}>{item.title || item.id}</span>
                <span className={cn("flex items-center gap-1.5 text-[13px] font-medium sm:row-span-2", tone === "wait" ? "text-you-ink" : TONE_TEXT[tone])}>
                  {word} <ChevronDownIcon aria-hidden className={cn("size-4 text-muted-foreground", open && "rotate-180")} />
                </span>
                <span className={cn("col-span-2 text-[13px] leading-5 text-muted-foreground sm:col-span-1", open ? "[overflow-wrap:anywhere]" : "truncate")}>
                  {[item.project, number, item.note].filter(Boolean).join(" · ")}
                </span>
              </button>
              {open ? <OutcomeDetails item={item} now={now} {...navigation} /> : null}
            </li>
          );
        })}
      </ul>
      {filtered.length > shown.length ? <button className={cn(link, "mb-1 border-t w-full")} onClick={() => setLimit(shown.length + 12)}>
        Show more ({filtered.length - shown.length} left)
      </button> : null}
    </section>
  );
}

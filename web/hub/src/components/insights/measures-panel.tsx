"use client";

// The Insights page's "Lifecycle measures" panel: how long a task took from
// its creation to its merge and where that time went (one bar, five parts),
// then how long work waited on the owner, how the reviews went, how long
// the main branch was red and how much was done twice. Each number opens
// the rows it was counted from. The hub counts (GET /api/v1/measures);
// lib/measures.ts words it.

import Link from "next/link";
import { ExternalLinkIcon, RouteIcon } from "lucide-react";
import { Disclosure, ErrorNotice, Kpi, KpiGrid, Panel, SkeletonRows } from "@/components/hive/panel";
import { Trend } from "@/components/insights/kpis-panel";
import type { MeasurePhase, MeasuresPayload } from "@/lib/api";
import {
  type MeasureKey,
  type MeasureLine,
  type MeasureRowPart,
  type MeasureTile,
  MEASURE_HINT,
  MEASURE_LABEL,
  biggestPhaseLine,
  countedFrom,
  daysWords,
  leadTimeTile,
  measuresEmpty,
  measuresEmptyLine,
  measuresIntro,
  measuresPath,
  ownerWaitTile,
  perTaskText,
  phaseBarLabel,
  phaseParts,
  redTile,
  reviewTile,
  reworkTile,
} from "@/lib/measures";
import { hrefs } from "@/lib/nav";
import { useApi } from "@/lib/use-api";
import { cn } from "@/lib/utils";

const TITLE = "Lifecycle measures";

// The bar's five parts, in the chart colours the page already uses. The
// legend under the bar names each part and its share, so the colour is
// never the only thing that tells two parts apart.
const PHASE_COLOR: Record<MeasurePhase, string> = {
  plan: "var(--series-3)",
  queue: "var(--series-4)",
  work: "var(--series-1)",
  deliver: "var(--series-5)",
  review: "var(--series-7)",
};

const LINK = "rounded-sm text-link hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/50";

// What a row is about: a task opens its page, a pull request opens on its
// host (lib/measures.ts lets only http and https through), anything else is
// plain text.
function RowPart({ part }: { part: MeasureRowPart }) {
  const cls = cn("font-medium", part.mono && "font-mono text-[12px]");
  const l = part.link;
  if (!l) return <span className={cn(cls, "text-foreground")}>{part.text}</span>;
  if (l.to === "task") {
    return (
      <Link href={hrefs.task(l.id)} className={cn(cls, LINK)}>
        {part.text}
      </Link>
    );
  }
  return (
    <a href={l.href} target="_blank" rel="noreferrer" className={cn(cls, LINK, "inline-flex items-center gap-0.5")}>
      {part.text}
      <ExternalLinkIcon className="size-3 shrink-0 opacity-70" aria-hidden />
    </a>
  );
}

// "Counted from": the rows behind one number, closed until asked for. A
// row is two lines - what was counted with how long at its end, then what
// is known about it with its job at the end - so the words start at the
// same place in every row, in a tile half the panel wide as on a phone.
// A list longer than its box scrolls, with a shade at the edge that has
// more.
function Counted({ p, k, className }: { p: MeasuresPayload; k: MeasureKey; className?: string }) {
  const c = countedFrom(p, k);
  if (!c) return null;
  return (
    <Disclosure summary={c.summary} className={className} contentClassName="grid gap-1.5">
      <p className="text-xs leading-relaxed text-muted-foreground">
        {MEASURE_HINT[k]}
        {c.note ? " " + c.note : ""}
      </p>
      <ul className="scroll-thin scroll-shade-y max-h-72 min-w-0 divide-y divide-border/70 overflow-y-auto rounded-md border text-xs [--shade-bg:var(--card)]">
        {c.rows.map((r) => (
          <li key={r.key} className="grid min-w-0 grid-cols-[minmax(0,1fr)_auto] items-baseline gap-x-3 gap-y-0.5 px-2.5 py-1.5">
            <span className="flex min-w-0 flex-wrap items-baseline gap-x-1.5 anywhere">
              <RowPart part={r.lead} />
              {r.also ? <RowPart part={r.also} /> : null}
            </span>
            {r.detail ? <span className="text-right font-medium whitespace-nowrap text-foreground tnum">{r.detail}</span> : null}
            {r.text ? <span className={cn("col-start-1 min-w-0 leading-relaxed text-pretty text-muted-foreground anywhere", !r.job && "col-span-2")}>{r.text}</span> : null}
            {r.job ? (
              <span className="col-start-2 text-right font-mono text-[11.5px] whitespace-nowrap text-muted-foreground" title={r.job.id}>
                {r.job.text}
              </span>
            ) : null}
          </li>
        ))}
      </ul>
      {c.more ? <p className="text-xs text-muted-foreground">{c.more}</p> : null}
    </Disclosure>
  );
}

// A line under a number: plain words, or the comparison with the period
// before as the page's arrow and percent, followed by what it compares.
// The arrow's own words are for screen readers, so the visible ones are
// hidden from them.
function Line({ l, className }: { l: MeasureLine; className?: string }) {
  if (l.trend) {
    return (
      <span className={cn("block text-pretty", className)}>
        <Trend t={l.trend} /> <span aria-hidden>{l.trend.after}</span>
      </span>
    );
  }
  return <span className={cn("block text-pretty", l.you && "font-medium text-you-ink", className)}>{l.text}</span>;
}

// The sub of one tile: its lines, then the rows it was counted from.
function TileBody({ t, p, k }: { t: MeasureTile; p: MeasuresPayload; k: MeasureKey }) {
  return (
    <>
      {t.lines.map((l) => (
        <Line key={l.text} l={l} />
      ))}
      <Counted p={p} k={k} className="mt-2" />
    </>
  );
}

// Task to merge: the number, then the one bar that says where the time went.
function LeadTime({ p, days }: { p: MeasuresPayload; days: number }) {
  const t = leadTimeTile(p.lead_time, days);
  const parts = phaseParts(p.lead_time);
  const split = parts.some((x) => x.minutes > 0);
  return (
    <section aria-labelledby="hive-measures-lead" className="min-w-0 rounded-xl border bg-card px-4 py-3.5">
      <h3 id="hive-measures-lead" className="text-[13px] leading-snug text-muted-foreground">
        {MEASURE_LABEL.lead_time}
      </h3>
      <div className="mt-1 flex min-w-0 flex-wrap items-baseline gap-x-3 gap-y-1">
        <span className="text-3xl font-semibold leading-tight tracking-tight text-foreground tnum">{t.value}</span>
        {t.lines
          .filter((l) => l.trend)
          .map((l) => (
            <Line key={l.text} l={l} className="text-[13px] text-muted-foreground" />
          ))}
      </div>
      <p className="mt-1 text-[13px] leading-relaxed text-muted-foreground anywhere">
        {t.lines
          .filter((l) => !l.trend)
          .map((l) => l.text)
          .join(" ")}
      </p>
      {split ? (
        <div className="mt-4 min-w-0">
          <div className="mb-2 flex min-w-0 flex-wrap items-baseline justify-between gap-x-3 gap-y-0.5">
            <h4 className="text-xs font-semibold tracking-wide text-muted-foreground uppercase">Where the time went</h4>
            <p className="min-w-0 text-xs text-muted-foreground anywhere">{biggestPhaseLine(parts)}</p>
          </div>
          <div role="img" aria-label={"Where the time went: " + phaseBarLabel(parts)} className="flex h-4 w-full min-w-0 gap-0.5 overflow-hidden rounded-full">
            {parts
              .filter((x) => x.minutes > 0)
              .map((x) => (
                <span key={x.phase} title={x.label + ": " + x.share + "%"} className="min-w-1 basis-0" style={{ flexGrow: x.minutes, background: PHASE_COLOR[x.phase] }} />
              ))}
          </div>
          <ul className="mt-3 grid min-w-0 grid-cols-1 gap-x-4 gap-y-2 sm:grid-cols-2 lg:grid-cols-5" aria-label="The five parts of the time">
            {parts.map((x) => (
              <li key={x.phase} className="flex min-w-0 items-start gap-2" title={x.hint}>
                <span className="mt-1 size-2.5 shrink-0 rounded-[3px]" style={{ background: PHASE_COLOR[x.phase] }} aria-hidden />
                <span className="min-w-0">
                  <span className="block text-[13px] font-medium leading-snug text-foreground anywhere">{x.label}</span>
                  <span className="block text-xs leading-relaxed text-balance text-muted-foreground tnum">
                    {x.share}%{x.minutes > 0 ? " · " + perTaskText(x.minutes, p.lead_time.tasks) : ""}
                  </span>
                </span>
              </li>
            ))}
          </ul>
        </div>
      ) : null}
      <Counted p={p} k="lead_time" className="mt-3" />
    </section>
  );
}

const REST: Exclude<MeasureKey, "lead_time">[] = ["owner_wait", "review", "red", "rework"];

// `days` is the page's range; `project` narrows to one project and
// `projectName` is how the page calls it.
export function MeasuresPanel({ project, projectName, days }: { project?: string | null; projectName?: string; days: number }) {
  const q = useApi<MeasuresPayload>(measuresPath(days, project), { refresh: 60000 });
  const p = q.data;
  if (!p) {
    return (
      <Panel title={TITLE} icon={RouteIcon}>
        {q.error ? <ErrorNotice error={q.error} onRetry={() => void q.reload()} /> : <SkeletonRows n={3} />}
      </Panel>
    );
  }
  if (measuresEmpty(p)) {
    return (
      <Panel title={TITLE} icon={RouteIcon}>
        <p className="text-sm leading-relaxed text-muted-foreground">{measuresEmptyLine(days, projectName)}</p>
      </Panel>
    );
  }
  const tiles: Record<(typeof REST)[number], MeasureTile> = {
    owner_wait: ownerWaitTile(p.owner_wait, days),
    review: reviewTile(p.review, days),
    red: redTile(p.red, days, project),
    rework: reworkTile(p.rework, days),
  };
  return (
    <Panel title={TITLE} icon={RouteIcon} contentClassName="pt-0">
      <p className="mt-3 mb-3 text-xs leading-relaxed text-muted-foreground">
        {measuresIntro(days)} An arrow compares a number with the {daysWords(days)} before: <span className="font-medium text-ok">green is better</span>, <span className="font-medium text-bad">red is worse</span>.
      </p>
      <LeadTime p={p} days={days} />
      <KpiGrid className="mt-3 mb-0 grid-cols-1 rounded-xl sm:grid-cols-2 md:grid-cols-2">
        {REST.map((k) => (
          <Kpi key={k} n={tiles[k].value} label={MEASURE_LABEL[k]} tone={tiles[k].tone} sub={<TileBody t={tiles[k]} p={p} k={k} />} />
        ))}
      </KpiGrid>
    </Panel>
  );
}

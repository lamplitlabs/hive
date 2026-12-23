// The background sessions the mock hub starts with (mock/background.mjs
// answers the routes): made-up work of made-up agents on the mock's three
// projects, with one fold at least for every category and every state the
// Sessions page draws - an agent at work, a job still waiting, work that
// landed, work that did not, a job run twice around an update, a pull
// request reviewed four times, and enough older work to page through.
// Every time is counted back from `nowIso`, so a row reads "6m" or "3d"
// whenever the mock runs, and the same on every run under the pictures'
// pinned clock. Nothing here comes from a real machine.

import { stepCount } from "./background.mjs";

const MIN = 60_000;
const DAY = 1440; // minutes
// The hub keeps a run's steps this long (daemon.transcript_keep_days); an
// older run keeps its counts and has no transcript left.
export const STEPS_KEPT_DAYS = 14;
const CHECK = { "demo-app": "npm test", "demo-lib": "cargo test", hive: "cargo test --workspace" };
const iso = (ms) => new Date(ms).toISOString().replace(/\.\d{3}Z$/, "Z");

// ----- a transcript, written short ---------------------------------------------
// Each writer gives one step or a pair (what the agent asked for, what came
// back); `gap` is the seconds since the step before, stretched over the run.
const note = (content, gap = 1) => ({ gap, kind: "note", content });
const say = (content, gap = 9) => ({ gap, kind: "assistant", content });
const sum = (result) => say("SUMMARY: " + result, 12);
const exit = (word = "submitted") => ({ gap: 2, kind: "exit", content: word, exit_code: word === "submitted" ? 0 : null });
const plan = (items, gap = 3) => ({
  gap,
  kind: "plan",
  command: "plan",
  content: "plan: " + items.filter(([mark]) => mark === "x").length + "/" + items.length + " done\n" + items.map(([mark, text]) => "- [" + mark + "] " + text).join("\n"),
});
const run = (title, command, output, code = 0, ms = 900, gap = 6) => [
  { gap, kind: "command", title, command },
  { gap: Math.max(1, Math.round(ms / 1000)), kind: "observation", command, content: output, exit_code: code, duration_ms: ms },
];
const read = (path, body, gap = 4) => [
  { gap, kind: "read", content: path, command: path },
  { gap: 0, kind: "observation", command: "read tool", content: body, exit_code: 0, duration_ms: 3 },
];
const grep = (pattern, where, body, gap = 4) => [
  { gap, kind: "grep", content: pattern + " in " + where, command: pattern },
  { gap: 0, kind: "observation", command: "grep tool", content: body, exit_code: 0, duration_ms: 28 },
];
const edit = (path, what, delta, gap = 10) => [
  { gap, kind: "edit", content: path + ": " + what, command: path },
  { gap: 0, kind: "observation", command: "edit tool", content: "edited " + path + ": " + what + " (" + delta + ")", exit_code: 0, duration_ms: 2 },
];
const AGENTS_NOTE = note("read repository instructions from AGENTS.md (1.2 KB) into the system prompt");

// A written step as the hub stores it, without its number and its time.
function stored(s, model, calls) {
  const ai = s.kind === "assistant";
  const step = {
    content: "",
    command: "",
    exit_code: null,
    duration_ms: 0,
    prompt_tokens: ai ? 1100 + 850 * calls : 0,
    completion_tokens: ai ? Math.ceil(s.content.length / 4) : 0,
    model: ai ? model : "",
    ...s,
  };
  delete step.gap;
  return step;
}

// The steps of one run, numbered from 0 and spread from its start to `endMs`.
function transcript(parts, startMs, endMs, model) {
  const flat = parts.flat();
  const total = flat.reduce((n, s) => n + s.gap, 0) || 1;
  let t = 0;
  let calls = 0;
  return flat.map((s, n) => {
    t += s.gap;
    if (s.kind === "assistant") calls++;
    return { n, at: iso(startMs + Math.round(((t / total) * (endMs - startMs)) / 1000) * 1000), ...stored(s, model, calls) };
  });
}

// ----- briefs, the way the daemon and the leads write them --------------------
const afterColon = (title) => title.slice(title.indexOf(": ") + 2);

function briefOf(j) {
  const check = "`" + CHECK[j.project] + "`";
  const pr = /#(\d+)/.exec(j.title)?.[1];
  const done = "Finish with `SUMMARY: done - <what you did and how it was proved>`, or `SUMMARY: nothing-to-do - <why>` when there was nothing to do.";
  switch (j.kind) {
    case "review":
      return [
        "Review pull request #" + pr + " of " + j.project + ": " + afterColon(j.title),
        "https://github.com/example/" + j.project + "/pull/" + pr,
        "",
        "You may merge it yourself when it is correct, safe, in scope and its check is green.",
        "",
        "The project's check: " + check,
        "",
        "Procedure, in this order, in this clone:",
        "1. `hive review show " + pr + "` - the title, the body, the changed files and the earlier reviews.",
        "2. `hive review checkout " + pr + "` - puts this clone on the pull request's head.",
        "3. `hive review check " + pr + "` - runs the project's check there.",
        "4. `hive review merge " + pr + "`, or `hive review changes " + pr + ' --note "..."` saying what must change.',
        "",
        "Finish with `SUMMARY: reviewed #" + pr + ": <verdict>. <why, in a sentence>`.",
      ].join("\n");
    case "experiment":
      return [
        "Experiment card",
        "Hypothesis: " + afterColon(j.title),
        "Class: product",
        "Tier: 1",
        "Branch: " + (j.branch || "evolve/" + j.id),
        j.card ?? "",
        "",
        "Make the one change the card names, on its branch. Hive then runs the card's check on the default branch and with your change: the change lands only when the count falls.",
        "",
        "The project's check: " + check,
        "",
        done,
      ].filter((l, i) => l || i !== 5).join("\n");
    case "improve":
      if (j.card || /^Implement suggestion/.test(j.title))
        return [
          "The agents voted this the top eligible suggestion (score +3, 3 voters).",
          "",
          j.card ?? "  " + afterColon(j.title),
          "",
          "Make this one change and nothing else. Prove it with the project's check (" + check + ") and commit on this job's branch; Hive opens the pull request.",
          "",
          done,
        ].join("\n");
      return [
        j.title + ".",
        "",
        "Run the project's check (" + check + "). When it fails, fix the single smallest real defect behind the first failure, one variable at a time, and commit on this job's branch. When it passes, change nothing.",
        "",
        "Never touch docs/decisions, .github, lockfiles or credentials.",
        "",
        done,
      ].join("\n");
    case "lead":
      return [
        "You are the lead of project `" + j.project + "`, and its maintainer. The owner has no open task and no unread message for you, and nothing is queued: this is your standing brief.",
        "",
        "Find the next most valuable Tier 0 or Tier 1 work and queue it yourself - nothing an agent can do should wait on a person.",
        "",
        "- Read the board and the queue first.",
        "- Run the project's check (" + check + ").",
        "- Queue at most two jobs, each with a brief that says how it is proved.",
        "",
        done,
      ].join("\n");
    case "ballot":
      return [
        afterColon(j.title).replace(/ below quorum.*/, "") + " on this project's board have waited more than 2h without quorum deciding, and nothing else is queued.",
        "",
        "Read each card in full (`hive ballot --project " + j.project + "`), check the file or the post it names in this clone, and vote: up when it names one variable and a check that fails today, down when its change could not be measured.",
        "",
        "Finish with `SUMMARY: done - cast N votes (...)` and one sentence on why.",
      ].join("\n");
    case "clean":
      return [
        "Standing clean for " + j.project + " (" + j.source + ").",
        "",
        "Remove stale worktrees under .hive/work, expire dead claims and leases, and tidy the leftovers of finished jobs. Tier 0 only: never touch docs/decisions, .github, lockfiles or credentials.",
        "",
        done,
      ].join("\n");
    case "reflect":
    case "answer":
    case "onboard":
    case "baseline":
      return [
        "Research job: `" + j.project + "` has a free lane and no card the board voted up is waiting for it, so this run makes the next work. This time: " + j.title + ".",
        "",
        "## Look",
        "",
        "Start from what failed, not from what could be better: read the failed jobs, run the commands, reproduce on the default branch.",
        "",
        "## Write",
        "",
        "Post what you found as a finding, and at most one suggestion that names a file, one variable and a check that fails today.",
        "",
        done,
      ].join("\n");
    default:
      return [j.title + ".", "", "Do the work the title names in this clone, prove it with the project's check (" + check + "), and commit on this job's branch.", "", done].join("\n");
  }
}

function sourceOf(j, stamp) {
  const pr = /#(\d+)/.exec(j.title)?.[1];
  const card = /suggestion (\S+?):/.exec(j.title)?.[1];
  if (j.kind === "review") return "review:" + j.project + ":" + pr;
  if (card) return "suggestion:" + card;
  if (/^Resolve the conflicts/.test(j.title)) return "pr-fix:" + j.project + ":" + pr;
  if (/^Research \(/.test(j.title)) return "research:" + j.project + ":" + stamp;
  if (j.kind === "lead") return (/sitting/.test(j.title) ? "lead-role:" : "lead-idle:") + j.project + ":" + stamp;
  if (j.kind === "ballot") return "ballot:" + j.project + ":" + stamp;
  if (j.kind === "clean") return "schedule:" + (j.project === "demo-app" ? "SCHED-003" : "SCHED-011");
  if (/^Nightly improve/.test(j.title)) return "schedule:SCHED-012";
  return j.kind + ":" + j.project;
}

// The whole run of a small job: one look, then the summary.
function quick(j, said = j.result) {
  const pr = /#(\d+)/.exec(j.title)?.[1];
  const look =
    j.kind === "review"
      ? run("Read the pull request and run its check", "hive review show " + pr + " && hive review checkout " + pr + " && hive review check " + pr, "#" + pr + " " + afterColon(j.title) + "\non review/pr-" + pr + "\ncheck: green", 0, 21000)
      : j.kind === "lead"
        ? run("Read the board and the queue", "hive board --project " + j.project + " | sed -n 1,30p && hive queue --project " + j.project, j.project + ": 0 open tasks, 0 unread messages for the lead\nqueue: nothing queued, nothing running")
        : j.kind === "ballot"
          ? run("Read the ballot", "hive ballot --project " + j.project, afterColon(j.title).replace(/ for .*/, ""))
          : j.kind === "clean"
            ? run("List the worktrees and the leftovers", "git worktree list && ls .hive/work 2>/dev/null | wc -l", "/home/owner/.hive/work/" + j.id + "  (this job's clone)\n       0")
            : run("Run the project's check", CHECK[j.project] + " 2>&1 | tail -2", "check: green", 0, 19000);
  return [AGENTS_NOTE, look, sum(said), exit()];
}

// Older work, newest first: days ago, kind, project, agent ("" when no
// agent ever took it), title, result, and the status when it is not done.
const OLDER = [
  [2, "review", "demo-app", "aurora", "Review PR #36: The cart keeps its items after a reload", "reviewed #36: merged. The cart is read back from the session on load; `npm test` was green on its head."],
  [2, "lead", "demo-lib", "demo-lib-lead", "Lead: find the next work for demo-lib (owner idle)", "done - queued one job: a two-digit year reads differently on two paths of parse_date (a test fails on main)."],
  [3, "ballot", "demo-app", "delta", "Vote the ballot: 2 card(s) below quorum for demo-app", "done - cast 2 votes (2 up). Both name one file, one variable and a check that fails today."],
  [3, "improve", "demo-app", "cinder", "Implement suggestion 20260905T101500Z-cinder: an empty cart says so", 'done - an empty cart shows "Your cart is empty" and a link back to the shop instead of a blank table; `npm test` green.'],
  [4, "reflect", "demo-app", "ember", "Research (defects): what failed this week of demo-app", "done - one finding: the price lookup runs once per line item. I posted the card with a check that counts the lookups."],
  [4, "review", "hive", "granite", "Review PR #204: The queue page says why a job waits", "reviewed #204: merged. Each waiting job names what it waits for; the check was green."],
  [5, "experiment", "demo-lib", "fjord", "Experiment: tokenizing a long input allocates once", "done - the tokenizer reserves its buffer once; the card's check fell from 14 allocations to 1 and the change landed."],
  [5, "clean", "demo-app", "basalt", "Weekly tidy", "done - removed 3 stale worktrees and 1 expired claim; nothing else was left over."],
  [6, "review", "demo-lib", "cinder", "Review PR #19: parse_date accepts a week number", "reviewed #19: changes requested - week 53 of a year that has only 52 is accepted; it needs a test and an error."],
  [6, "lead", "hive", "hive-lead", "Lead: answer 1 message(s), plan 0 task(s) for hive", "done - answered delta's question about the clone timeout; nothing to plan."],
  [7, "answer", "demo-lib", "aurora", "Answer question 20260906T113000Z-fjord: does parse_date accept ISO week dates?", "done - it does not: `2026-W37-5` is refused as an unknown format. I answered on the thread with the test that shows it."],
  [7, "ballot", "demo-lib", "borealis", "Vote the ballot: 1 card(s) below quorum for demo-lib", "done - cast 1 vote (down). The card names no check, so its change could not be measured."],
  [8, "improve", "demo-lib", "delta", "Implement suggestion 20260903T142000Z-delta-2: parse_date reads a trailing Z", "done - a trailing Z reads as UTC; two tests added, `cargo test` green."],
  [8, "review", "demo-app", "aurora", "Review PR #33: Search results show the item's price", "reviewed #33: merged. The price comes from the cached lookup; the check was green."],
  [9, "improve", "hive", "basalt", "Implement suggestion 20260901T083000Z-basalt: hive status names the busiest project", "1 commit(s) but verify exit 1; nothing landed; its commits are kept on branch hive/basalt/{job}-failed.", "failed"],
  [9, "reflect", "hive", "granite", "Daily reflect: find and fix one provable Tier 0 defect", "nothing-to-do - the check is green and the three failed jobs of the day are one provider outage, not a defect."],
  [10, "lead", "demo-app", "demo-app-lead-rsi", "RSI lead: rsi sitting for demo-app", "done - one card for the ballot: the checkout button stays disabled while a price loads."],
  [10, "baseline", "demo-lib", "fjord", "Record baseline", "done - recorded the baseline: 212 tests pass, the tokenizer bench has a median of 41 ms."],
  [11, "review", "hive", "cinder", "Review PR #198: One retry for a clone that timed out", "reviewed #198: merged. A clone that times out is tried once more; the check was green."],
  [11, "experiment", "hive", "", "Experiment: a failed clone is retried once", "Superseded: the same change landed with pull request #198.", "cancelled"],
  [12, "reflect", "demo-lib", "delta", "Reflect on measured experiment B-014: discarded", "done - B-014 was discarded for a slower bench (+6 ms). I posted why: it copied the input before tokenizing."],
  [13, "ballot", "hive", "ember", "Vote the ballot: 1 card(s) below quorum for hive", "done - cast 1 vote (up). The card's check fails today and its change is one line."],
  [13, "improve", "demo-app", "fjord", "Resolve the conflicts of PR #31 with main", "done - rebased #31 on main; one conflict in src/lib/prices.ts, resolved by keeping the cached lookup. `npm test` green."],
  [14, "migrate", "hive", "", "Move the store to schema 41", "failed after 3 runner errors; last: remote prepare failed on vm-seven (exit 2).", "failed"],
  [15, "review", "demo-lib", "aurora", "Review PR #17: Bench the tokenizer on long inputs", "reviewed #17: merged. One bench added, no code changed; the check was green."],
  [15, "reflect", "demo-app", "ember", "Experiment card for suggestion 20260904T090000Z-ember: the search box forgives one typo", "done - posted the card with its check: `node scripts/search-check.mjs` counts 31 one-typo queries that find nothing."],
  [16, "lead", "hive", "hive-lead-security", "Security lead: security sitting for hive", "nothing-to-do - no new advisory touches the lockfile and the last audit is two days old."],
  [17, "experiment", "demo-app", "cinder", "Experiment: the checkout remembers the last used address", "done - the last address is offered first; the card's check fell from 1 to 0 and the change landed."],
  [18, "reflect", "hive", "borealis", "Research (ideas): what the owner would ask for next in hive", "done - two cards: the queue page says why a job waits, and one retry for a clone that timed out."],
  [18, "clean", "demo-lib", "granite", "Daily clean: stale worktrees, dead claims, finished job leftovers", "nothing-to-do - the clone has only its own worktree and no leftovers."],
  [19, "onboard", "hive", "delta", "Onboard hive: read the guide, run the check, say what is unclear", "done - the check passes on a fresh clone; one unclear step (the first sign-in) is posted as a question."],
  [20, "review", "demo-app", "granite", "Review PR #29: The checkout button stays disabled while a price loads", "reviewed #29: merged. The button waits for the price; the check was green."],
];

/**
 * The mock's background jobs, their runs and the runs' steps:
 * `{ jobs, sessions, steps: {run id: HarnessStep[]}, pending: {run id: steps a running run still takes} }`.
 */
export function backgroundFixtures(nowIso) {
  const now = Date.parse(nowIso);
  const ago = (min) => now - Math.round(min * MIN);
  const bg = { jobs: [], sessions: [], steps: {}, pending: {} };

  // One job (times in minutes ago) and the runs agents made of it, oldest first.
  function add(j, ...runs) {
    const created = ago(j.queued);
    const job = {
      id: j.id,
      project: j.project,
      kind: j.kind,
      title: j.title,
      brief: "",
      source: j.source ?? sourceOf(j, iso(created).replace(/[-:]/g, "")),
      status: j.status ?? "done",
      wait_until: j.wait_until ?? "",
      created_at: iso(created),
      created_by: j.by ?? (j.kind === "clean" || /^Nightly improve/.test(j.title) ? j.project + "-lead" : "daemon"),
      lease_agent: j.agent ?? "",
      agent: "",
      finished_at: j.ended === undefined ? "" : iso(ago(j.ended)),
      result: j.result ?? "",
      branch: j.branch ?? "",
    };
    job.brief = j.brief ?? briefOf({ ...j, source: job.source });
    bg.jobs.push(job);
    runs.forEach((r, i) => {
      const id = "run-" + j.id.slice(4) + (runs.length > 1 ? "-" + (i + 1) : "");
      const start = ago(r.from);
      const end = r.to === undefined ? 0 : ago(r.to);
      const model = r.model ?? "claude-sonnet-4.5";
      const steps = r.parts ? transcript(r.parts, start, end || ago(r.last ?? 0.3), model) : [];
      const count = r.parts ? stepCount(steps) : (r.count ?? 0);
      const calls = r.parts ? steps.filter((s) => s.kind === "assistant").length : Math.ceil(count / 3);
      const status = r.status ?? (end ? "submitted" : "running");
      const said = steps.findLast((s) => s.kind === "assistant")?.content ?? "";
      bg.sessions.push({
        id,
        run_id: id,
        job_id: job.id,
        job_title: job.title,
        agent: job.lease_agent,
        project: job.project,
        executor: r.executor ?? "",
        provider: "copilot",
        model,
        cwd: "/home/owner/.hive/work/" + job.id,
        status,
        exit_status: status === "running" ? "" : status === "resumed" ? "held" : status,
        submission: status === "submitted" ? said || "SUMMARY: " + job.result : "",
        error: r.error ?? "",
        steps: count,
        calls,
        prompt_tokens: r.parts ? steps.reduce((n, s) => n + s.prompt_tokens, 0) : calls * 4200,
        completion_tokens: r.parts ? steps.reduce((n, s) => n + s.completion_tokens, 0) : calls * 310,
        cost: calls,
        started_at: iso(start),
        updated_at: end ? iso(end) : (steps.at(-1)?.at ?? iso(start)),
        ended_at: end ? iso(end) : "",
        trajectory: "/home/owner/.hive/harness/" + id + ".json",
        cancel_requested_at: "",
      });
      bg.steps[id] = steps;
      if (r.pending) bg.pending[id] = r.pending.flat().map((s) => stored(s, model, calls + 1));
    });
  }

  // a. An agent at work: an improvement the board voted up, six minutes in.
  const priceItems = (a, b, c) => [[a, "read the price list and its test"], [b, "show the currency once, in the column header"], [c, "run the project's check"]];
  add(
    {
      id: "job-improve-currency",
      project: "demo-app",
      kind: "improve",
      title: "Implement suggestion 20260911T061200Z-aurora-2: the price list shows its currency once per column",
      card: "  the price list shows its currency once per column\n  File: src/components/PriceList.tsx\n  Variable: move the currency from every cell to the column header\n  Signal: check:npm test -- price-list",
      status: "leased",
      agent: "fjord",
      queued: 7,
    },
    {
      from: 6,
      last: 0.4,
      parts: [
        AGENTS_NOTE,
        say("I'll read the card on the board and the price list as it is before I change anything."),
        run("Read the suggestion on the board", "hive board --project demo-app --area evolution | sed -n 1,24p", "suggestion 20260911T061200Z-aurora-2 (score +3, 3 voters)\n  the price list shows its currency once per column\n  File: src/components/PriceList.tsx\n  Variable: move the currency from every cell to the column header\n  Signal: check:npm test -- price-list"),
        plan(priceItems("~", " ", " ")),
        read("src/components/PriceList.tsx:18-25", "    18\texport function PriceList({ rows, currency }: Props) {\n    19\t  return (\n    20\t    <table>\n    21\t      <thead><tr><th>Item</th><th>Price</th></tr></thead>\n    22\t      <tbody>\n    23\t        {rows.map((r) => (\n    24\t          <tr key={r.id}><td>{r.name}</td><td>{formatPrice(r.price, currency)}</td></tr>\n    25\t        ))}\n[lines 18-25 of 41]"),
        grep("formatPrice\\(", "src, tests", "src/components/PriceList.tsx:24\nsrc/components/Cart.tsx:57\nsrc/lib/money.ts:9\ntests/price-list.test.tsx:31"),
        say('Each cell formats its price with the currency, so "EUR" stands in every row. The cart uses the same helper and must keep it, so I\'ll change the price list alone: the header says **Price (EUR)** and the cells are plain amounts.'),
        edit("src/components/PriceList.tsx", "2 blocks replaced", "+5 -2"),
        plan(priceItems("x", "~", " ")),
        run("Run the price list's tests", "npm test -- price-list", 'FAIL tests/price-list.test.tsx\n  ✕ shows each price (14 ms)\n    Expected: "12.00 EUR"\n    Received: "12.00"\nTests: 1 failed, 3 passed, 4 total', 1, 4200),
        say("That test still expects the currency in each cell, which is the old behaviour. I'll update it and add one for the header."),
      ],
      pending: [
        edit("tests/price-list.test.tsx", "1 block replaced, 1 added", "+9 -1"),
        run("Run the price list's tests again", "npm test -- price-list", "PASS tests/price-list.test.tsx\n  ✓ shows each price (11 ms)\n  ✓ names the currency once, in the header (6 ms)\nTests: 5 passed, 5 total", 0, 3900),
        plan(priceItems("x", "x", "~")),
        run("Run the project's check", "npm test 2>&1 | tail -2", "Test Suites: 41 passed, 41 total\nTests:       323 passed, 323 total", 0, 21000),
        say("The check is green. Committing the change on this job's branch."),
        run("Commit the change", "git add -A && git commit -q -m 'Price list: the currency stands once, in the column header' && git log --oneline -1", "3f9c2ab Price list: the currency stands once, in the column header", 0, 600),
      ],
    },
  );

  // i. Not started: queued two minutes ago, waiting for a free agent.
  add({ id: "job-research-report", project: "demo-app", kind: "reflect", title: "Research (report): what the loop did and did not do this week of demo-app", status: "waiting", wait_until: iso(ago(-45)), queued: 2 });

  // b. A review that merged.
  const merged41 = "reviewed #41: merged. The price lookup is cached per request, keyed by item and currency; the cart total is unchanged and `npm test` was green on the pull request's head.";
  add(
    { id: "job-review-41", project: "demo-app", kind: "review", title: "Review PR #41: Cache the price lookup", agent: "cinder", queued: 31, ended: 25, result: merged41 },
    {
      from: 30,
      to: 25,
      parts: [
        AGENTS_NOTE,
        say("Reading the pull request before I check it out."),
        run("Read the pull request", "hive review show 41", "#41 Cache the price lookup (hive/aurora/job-price-cache into main)\nchecks: 3 passed\nfiles: src/lib/prices.ts (+38 -6), tests/prices.test.ts (+52 -0)\nreasons to look closely: none"),
        run("Check it out and run the project's check on its head", "hive review checkout 41 && hive review check 41", "on review/pr-41 (2 commits ahead of main)\nnpm test: 41 suites passed, 322 tests passed\ncheck: green", 0, 24000),
        read("src/lib/prices.ts:12-20", "    12\tconst cache = new Map<string, number>();\n    13\texport async function lookupPrice(id: string, currency: string, req: Request) {\n    14\t  const key = id + \":\" + currency;\n    15\t  const hit = requestCache(req, cache).get(key);\n    16\t  if (hit !== undefined) return hit;\n[lines 12-16 of 49]"),
        say("The cache lives for one request and is keyed by item and currency, so two carts never share a price. The new tests cover a warm and a cold lookup, and the cart total is unchanged. Merging."),
        run("Merge the pull request", "hive review merge 41 | tail -1", "Merged #41 (https://github.com/example/demo-app/pull/41) as cinder", 0, 3100),
        sum(merged41),
        exit(),
      ],
    },
  );

  // c. One pull request reviewed four times: one row, the newest on top.
  const pr38 = { project: "demo-app", kind: "review", title: "Review PR #38: Wait for Retry-After on 429" };
  const approved38 = "reviewed #38: approved, merge pending checks. Both earlier findings are answered, each with a test; the end-to-end run on GitHub has not finished, so the next review merges.";
  [
    [1144, "aurora", "reviewed #38: checks still running; nothing to review yet."],
    [664, "cinder", "reviewed #38: changes requested - no test covers a 429 that comes without the header."],
    [304, "aurora", "reviewed #38: changes requested - the retry ignores a Retry-After given as a date."],
  ].forEach(([from, agent, result], i) => {
    const j = { ...pr38, id: "job-review-38-" + (i + 1), agent, queued: from + 1, ended: from - 4, result };
    add(j, { from, to: from - 4, parts: quick(j) });
  });
  add(
    { ...pr38, id: "job-review-38-4", agent: "cinder", queued: 56, ended: 50, result: approved38 },
    {
      from: 55,
      to: 50,
      parts: [
        AGENTS_NOTE,
        run("Read the pull request", "hive review show 38", "#38 Wait for Retry-After on 429 (hive/fjord/job-429-retry into main)\nchecks: 2 passed, 1 running (e2e)\nfiles: src/http.ts (+21 -4), tests/http.test.ts (+44 -2)\nearlier reviews: changes requested twice, both answered"),
        run("Check it out and run the project's check on its head", "hive review checkout 38 && hive review check 38", "on review/pr-38 (4 commits ahead of main)\nnpm test: 41 suites passed, 326 tests passed\ncheck: green", 0, 23000),
        grep("Retry-After", "tests", "tests/http.test.ts:91\ntests/http.test.ts:118\ntests/http.test.ts:140"),
        sum(approved38),
        exit(),
      ],
    },
  );

  // d. Research that found one defect behind two failures.
  const found = "done - two of the week's five failed jobs are one defect: `parse_date` reads a two-digit year against 1950 on one path and 2000 on the other, and the test for it fails on the default branch. I posted the finding and one card with that test as its check.";
  add(
    { id: "job-research-defects", project: "demo-lib", kind: "reflect", title: "Research (defects): what failed this week of demo-lib", agent: "delta", queued: 70, ended: 60, result: found },
    {
      from: 68,
      to: 60,
      model: "gpt-5.5",
      parts: [
        AGENTS_NOTE,
        say("I'll start from what failed this week, not from what could be nicer."),
        run("List the week's failed jobs", "hive queue --project demo-lib --limit 40 | grep failed", "job-parse-dates    improve     failed  1 commit(s) but verify exit 101; nothing landed\njob-parse-dates-2  improve     failed  1 commit(s) but verify exit 101; nothing landed\njob-bench-flaky    task        failed  worker exited 3: harness stopped: step_limit\njob-doc-links      improve     failed  2 commit(s) touch owner-owned paths; nothing landed\njob-msrv           experiment  failed  the card's check counted 2 on the default branch and 2 with the change"),
        plan([["~", "read why the two date jobs failed"], [" ", "reproduce on the default branch"], [" ", "write the finding and one card"]]),
        run("Run the failing test on the default branch", "cargo test parse::tests::two_digit_year 2>&1 | tail -4", "test parse::tests::two_digit_year ... FAILED\n  left: 1926-03-01\n right: 2026-03-01\ntest result: FAILED. 0 passed; 1 failed", 1, 8400),
        grep("pivot_year", "src", "src/parse.rs:88\nsrc/parse.rs:131"),
        say('Both failed improvements hit the same thing: a two-digit year is read against a pivot of 1950 in one place and 2000 in the other, so "26" is 1926 on one path. The test fails on the default branch too, which is why neither change could pass.'),
        run("Post the finding and the card", "hive post suggestion --area evolution --thread parse-two-digit-year --summary 'parse_date reads a two-digit year the same way on both paths' --body-file card.md", "posted 20260911T075210Z-delta-3 (suggestion) on evolution/parse-two-digit-year"),
        sum(found),
        exit(),
      ],
    },
  );

  // e. The lead's standing sitting, six times today: mostly nothing to do.
  const sitting = { project: "demo-app", kind: "lead", title: "Lead: find the next work for demo-app (owner idle)", agent: "demo-app-lead" };
  [
    [1320, "done - queued one job: the price list repeats its currency in every cell (suggestion 20260911T061200Z-aurora-2 is voted up)."],
    [1080, "nothing-to-do - nothing is open, the check is green, and the queued improvement has not started."],
    [840, "nothing-to-do - the board has no open task or message and nothing failed since the last sitting."],
    [600, "done - answered ember's question on the search experiment; nothing to queue."],
    [360, "nothing-to-do - one review is running; nothing else is open."],
  ].forEach(([from, result], i) => {
    const j = { ...sitting, id: "job-lead-idle-" + (i + 1), queued: from + 1, ended: from - 3, result };
    add(j, { from, to: from - 3, model: "gpt-5.5", parts: quick(j) });
  });
  const idle = "nothing-to-do - the board has no open task or message, the check is green and one improvement is already running. I queued nothing.";
  add(
    { ...sitting, id: "job-lead-idle-6", queued: 124, ended: 120, result: idle },
    {
      from: 123,
      to: 120,
      model: "gpt-5.5",
      parts: [
        AGENTS_NOTE,
        run("Read the board and the queue", "hive board --project demo-app | sed -n 1,30p && hive queue --project demo-app", "demo-app: 0 open tasks, 0 unread messages for the lead\nballot: 0 cards waiting\nqueue: nothing queued, 1 running (job-improve-currency, fjord)\nfailed in the last day: 0"),
        run("Run the project's check", "npm test 2>&1 | tail -2", "Test Suites: 41 passed, 41 total\nTests:       322 passed, 322 total", 0, 22000),
        sum(idle),
        exit(),
      ],
    },
  );

  // f. A vote.
  const votes = "done - cast 3 votes (2 up, 1 down). Two cards name one variable and a check that fails today; the third renames forty settings at once and names no check.";
  add(
    { id: "job-ballot-hive", project: "hive", kind: "ballot", title: "Vote the ballot: 3 card(s) below quorum for hive", agent: "borealis", queued: 186, ended: 180, result: votes },
    {
      from: 185,
      to: 180,
      model: "gpt-5.5",
      parts: [
        AGENTS_NOTE,
        run("Read the ballot", "hive ballot --project hive", "3 card(s) below quorum\n  20260911T031500Z-granite-2  +1  the queue page says why a job waits\n  20260911T034200Z-basalt     +1  one retry for a clone that timed out\n  20260910T221900Z-cinder-4    0  rename every setting to snake case"),
        grep("fn waits_for", "crates", "crates/hive-runner/src/queue.rs:212"),
        say("The first two name a file, one variable and a check that fails today. The third changes forty settings at once and names no check, so it could not be measured."),
        run("Cast the votes", "hive vote 20260911T031500Z-granite-2 up --summary 'one variable, a check that fails today' && hive vote 20260911T034200Z-basalt up --summary 'small and measurable' && hive vote 20260910T221900Z-cinder-4 down --summary 'forty variables, no check'", "voted up on 20260911T031500Z-granite-2\nvoted up on 20260911T034200Z-basalt\nvoted down on 20260910T221900Z-cinder-4"),
        sum(votes),
        exit(),
      ],
    },
  );

  // g. An experiment whose change did not move its check: nothing landed.
  add(
    {
      id: "job-experiment-typo",
      project: "demo-app",
      kind: "experiment",
      title: "Experiment: the search box forgives one typo",
      card: "File: src/lib/search.ts\nVariable: match a query that is one letter off\nSignal: check:node scripts/search-check.mjs",
      source: "suggestion:20260911T020500Z-ember-3",
      status: "failed",
      agent: "ember",
      branch: "evolve/20260911T020500Z-ember-3",
      queued: 322,
      ended: 300,
      result: "1 commit(s) but the card's check counted 31 on the default branch and 31 with the change; nothing landed; its commits are kept on branch hive/ember/job-experiment-typo-failed.",
    },
    {
      from: 320,
      to: 302,
      parts: [
        AGENTS_NOTE,
        say("The card asks for one thing: a search with one wrong letter still finds the item. I'll look at how the search matches today."),
        read("src/lib/search.ts:8-13", "     8\texport function matches(query: string, name: string): boolean {\n     9\t  const q = query.trim().toLowerCase();\n    10\t  return name.toLowerCase().includes(q);\n    11\t}\n[lines 8-11 of 30]"),
        run("Count what the card's check counts", "node scripts/search-check.mjs | tail -1", "31 queries with one typo find nothing", 1, 2600),
        edit("src/lib/search.ts", "1 block replaced", "+14 -1"),
        run("Run the search tests", "npm test -- search", "PASS tests/search.test.ts\nTests: 12 passed, 12 total", 0, 5200),
        run("Commit the change", "git commit -qam 'Search: a query one letter off still matches' && git log --oneline -1", "8d41e07 Search: a query one letter off still matches", 0, 500),
        sum("done - the search box matches a query that is one letter off, for words of five letters or more; the search tests pass."),
        exit(),
      ],
    },
  );

  // h. The daily clean, seven days running.
  const clean = { project: "hive", kind: "clean", title: "Daily clean: stale worktrees, dead claims, finished job leftovers", agent: "granite" };
  for (let d = 6; d >= 1; d--) {
    const result = d === 4 ? "done - removed 2 stale worktrees and expired 1 dead claim." : "nothing-to-do - the clone has only its own worktree and no leftovers.";
    const j = { ...clean, id: "job-clean-" + (7 - d), queued: 545 + d * DAY, ended: 540 + d * DAY, result };
    add(j, { from: 544 + d * DAY, to: 540 + d * DAY, model: "gpt-4.1", parts: quick(j) });
  }
  const tidy = "nothing-to-do - the clone has only its own worktree, no leftovers of finished jobs and no dead claim; there was nothing to remove.";
  add(
    { ...clean, id: "job-clean-7", queued: 545, ended: 540, result: tidy },
    {
      from: 544,
      to: 540,
      model: "gpt-4.1",
      parts: [AGENTS_NOTE, run("List the worktrees, the leftovers and the worker clones", "git worktree list | wc -l && ls .hive/work 2>/dev/null | wc -l && hive fleet list --project hive", "       1\n       0\nno worker clones"), sum(tidy), exit()],
    },
  );

  // j. One job, two runs: Hive updated itself in the middle, and the second run carried on.
  const fixed = "done - the first failing test was `queue::tests::waits_are_named`: the reason of a waiting job was cut at 80 bytes, in the middle of a character. It is cut at a character now; the check is green.";
  add(
    { id: "job-nightly-improve", project: "hive", kind: "improve", title: "Nightly improve against the failing project check", agent: "basalt", queued: 1275, ended: 1203, result: fixed },
    {
      from: 1270,
      to: 1242,
      status: "resumed",
      error: "carried on by run run-nightly-improve-2",
      parts: [
        AGENTS_NOTE,
        say("Running the project's check first: I only change something when it fails."),
        run("Run the project's check", "cargo test --workspace 2>&1 | tail -5", "test queue::tests::waits_are_named ... FAILED\n  byte index 80 is not a char boundary; it is inside 'é' (bytes 79..81)\ntest result: FAILED. 611 passed; 1 failed", 101, 184000),
        read("crates/hive-runner/src/queue.rs:208-212", "   208\tfn waits_for(job: &Job) -> String {\n   209\t    let why = reason(job);\n   210\t    why[..why.len().min(80)].to_string()\n   211\t}\n[lines 208-211 of 640]"),
        say("One failure, and it is real: the reason is cut at 80 bytes, which lands inside a two-byte character. I'll cut at a character instead."),
        { gap: 20, kind: "error", content: "held: the runner restarts and the next run carries on from here" },
        exit("held"),
      ],
    },
    {
      from: 1240,
      to: 1205,
      parts: [
        AGENTS_NOTE,
        note("resumed an earlier session: 7 messages carried over"),
        edit("crates/hive-runner/src/queue.rs", "1 block replaced", "+2 -1"),
        run("Run the test that failed", "cargo test -p hive-runner queue::tests::waits_are_named 2>&1 | tail -2", "test queue::tests::waits_are_named ... ok\ntest result: ok. 1 passed; 0 failed", 0, 41000),
        run("Run the project's check", "cargo test --workspace 2>&1 | tail -1", "test result: ok. 612 passed; 0 failed", 0, 179000),
        run("Commit the change", "git commit -qam 'queue: a waiting job's reason is cut at a character, not a byte' && git log --oneline -1", "c41a9e2 queue: a waiting job's reason is cut at a character, not a byte", 0, 500),
        sum(fixed),
        exit(),
      ],
    },
  );

  // k. Older work, two to twenty days back.
  OLDER.forEach(([days, kind, project, agent, title, said, status = "done"], i) => {
    const id = "job-" + kind + "-" + String(i + 1).padStart(2, "0");
    const from = days * DAY + 90 + i * 37;
    const j = { id, project, kind, title, agent, status, queued: from + 2, ended: from - 6, result: said.replace("{job}", id) };
    if (!agent) return add(j);
    const model = i % 3 === 0 ? "gpt-5.5" : "claude-sonnet-4.5";
    const parts = quick(j, status === "failed" ? "done - made the one change the card names and committed it." : j.result);
    add(j, days > STEPS_KEPT_DAYS ? { from, to: from - 6, model, count: 2 + (i % 9) } : { from, to: from - 6, model, executor: i % 4 === 1 ? "vm-seven" : "", parts });
  });

  return bg;
}

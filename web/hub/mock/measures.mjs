// GET /api/v1/measures offline (crates/hive-tasks/src/measures.rs is the
// real one). The fixture is the answer for the 90 days ending on the mock's
// today, every project, with every row listed; the mock narrows it to the
// window and the project the query asks for by counting again from the
// fixture's own `items`, the way the hub counts from its rows. What an item
// does not carry (how a task's time splits into the five parts, how many
// steps it had) is a stable guess from its id, so the same task reads the
// same on every reload.

const DAY = 86400000;
const invalid = (why) => ({ status: 400, body: { error: "Invalid days", why, fix: "Use days=1..90." } });

// The five parts a task's time is cut into, in the answer's order.
export const MEASURE_PHASES = ["plan", "queue", "work", "deliver", "review"];
// The answer's blocks, and the numbers each counts (also its `before`).
export const MEASURE_COUNTS = {
  lead_time: ["tasks", "median_minutes", "p90_minutes"],
  owner_wait: ["waits", "open", "median_minutes", "minutes"],
  review: ["pull_requests", "merged", "changes", "handed_over", "changes_per_pr"],
  red: ["windows", "open", "minutes"],
  rework: ["steps", "again", "share"],
};
export const MEASURE_BLOCKS = Object.keys(MEASURE_COUNTS);
// How many rows a block lists at most (the hub's cap); `items_more` holds the rest.
export const MEASURE_ITEMS = 100;

const WEIGHT = { plan: 5, queue: 38, work: 20, deliver: 11, review: 26 };

function hash(s) {
  let h = 0;
  for (const c of String(s)) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  return h;
}

// One task's minutes cut into the five parts: whole minutes that add up to
// the task's own.
export function phaseMinutes(item) {
  const whole = Math.max(0, Number(item.minutes || 0));
  const weights = MEASURE_PHASES.map((p) => WEIGHT[p] * (0.4 + (hash(item.task + ":" + p) % 121) / 100));
  const sum = weights.reduce((a, b) => a + b, 0);
  const parts = weights.map((w) => Math.floor((whole * w) / sum));
  // The minutes the rounding left over waited for a free agent.
  parts[1] += whole - parts.reduce((a, b) => a + b, 0);
  return parts;
}

// How many steps a task had before any was done again: one to three.
export const stepsOf = (task) => 1 + (hash(task) % 3);

const total = (rows, key) => rows.reduce((a, r) => a + Number(r[key] || 0), 0);

// The middle of the minutes (the mean of the two middle ones for an even
// count), and the one nine in ten are at or under.
export function median(minutes) {
  const s = minutes.slice().sort((a, b) => a - b);
  if (!s.length) return 0;
  const m = Math.floor(s.length / 2);
  return s.length % 2 ? s[m] : Math.round((s[m - 1] + s[m]) / 2);
}

export function p90(minutes) {
  const s = minutes.slice().sort((a, b) => a - b);
  return s.length ? s[Math.ceil(s.length * 0.9) - 1] : 0;
}

const prKey = (i) => i.project + "#" + i.number;
const round2 = (n) => Math.round(n * 100) / 100;
const percent = (part, whole) => (whole ? Math.round((part / whole) * 100) : 0);
const zeros = (block) => Object.fromEntries(MEASURE_COUNTS[block].map((k) => [k, 0]));

// The fixture with nothing in it: the answer of a store no task merged in.
export function emptyMeasures(fixture) {
  const out = { ...fixture };
  for (const b of MEASURE_BLOCKS) out[b] = { ...zeros(b), before: zeros(b), ...(b === "lead_time" ? { phases: [] } : {}), items: [], items_more: 0 };
  return out;
}

export function createMeasuresMock(fixture, projects = [], { cap = MEASURE_ITEMS } = {}) {
  const known = new Set(projects);
  const until = Date.parse(fixture.until);
  const span = Number(fixture.days || 90);
  const everyTask = (fixture.lead_time?.items || []).length;

  // Every block counted over (from, to] from `rows`. What is still open (a
  // wait with no answer, a branch still red, a pull request not merged yet)
  // belongs to the window that ends now (`current`).
  function count(rows, from, to, current) {
    const inside = (iso) => {
      const t = Date.parse(iso);
      return t > from && t <= to;
    };
    const merged = rows.lead_time.filter((i) => inside(i.merged_at)).sort((a, b) => b.minutes - a.minutes || (a.task < b.task ? -1 : 1));
    const minutes = merged.map((i) => i.minutes);
    const phases = MEASURE_PHASES.map((phase, n) => ({ phase, minutes: merged.reduce((a, i) => a + phaseMinutes(i)[n], 0) }));

    const waited = rows.owner_wait.filter((i) => (i.to ? inside(i.to) : current)).sort((a, b) => b.minutes - a.minutes);

    // A merged pull request is reviewed in the window its task merged in.
    const mergedPrs = new Set(merged.map(prKey));
    const reviewed = rows.review
      .filter((i) => (i.merged ? mergedPrs.has(prKey(i)) : current))
      .sort((a, b) => b.changes + b.handed_over - (a.changes + a.handed_over) || b.number - a.number);
    const prs = merged.length + reviewed.filter((i) => !i.merged).length;
    const changes = total(reviewed, "changes");

    const red = rows.red.filter((i) => (i.to ? inside(i.to) : current)).sort((a, b) => (a.from < b.from ? 1 : -1));

    const tasks = new Set(merged.map((i) => i.task));
    const again = rows.rework.filter((i) => tasks.has(i.task));
    const steps = merged.reduce((a, i) => a + stepsOf(i.task), 0) + again.length;

    return {
      lead_time: { tasks: merged.length, median_minutes: median(minutes), p90_minutes: p90(minutes), phases, rows: merged },
      owner_wait: { waits: waited.length, open: waited.filter((i) => !i.to).length, median_minutes: median(waited.map((i) => i.minutes)), minutes: total(waited, "minutes"), rows: waited },
      review: {
        pull_requests: prs,
        // What the owner merged after a hand-over is not the reviewer's merge.
        merged: merged.length - reviewed.filter((i) => i.merged && i.handed_over > 0).length,
        changes,
        handed_over: total(reviewed, "handed_over"),
        changes_per_pr: prs ? round2(changes / prs) : 0,
        rows: reviewed,
      },
      red: { windows: red.length, open: red.filter((i) => !i.to).length, minutes: total(red, "minutes"), rows: red },
      rework: { steps, again: again.length, share: percent(again.length, steps), rows: again },
    };
  }

  // The fixture's own `before` (the 90 days before its 90), for a window
  // that reaches past the fixture's rows; a project gets its share of the
  // counts and keeps the fleet's middle times.
  function fixtureBefore(block, share) {
    const b = { ...zeros(block), ...(fixture[block]?.before || {}) };
    if (share === 1) return b;
    const part = (k) => Math.round(Number(b[k] || 0) * share);
    switch (block) {
      case "lead_time": {
        const tasks = part("tasks");
        return { tasks, median_minutes: tasks ? b.median_minutes : 0, p90_minutes: tasks ? b.p90_minutes : 0 };
      }
      case "owner_wait": {
        const waits = part("waits");
        return { waits, open: 0, median_minutes: waits ? b.median_minutes : 0, minutes: part("minutes") };
      }
      case "review": {
        const prs = part("pull_requests");
        const changes = part("changes");
        return { pull_requests: prs, merged: Math.min(part("merged"), prs), changes, handed_over: part("handed_over"), changes_per_pr: prs ? round2(changes / prs) : 0 };
      }
      case "red": {
        const windows = part("windows");
        return { windows, open: 0, minutes: windows ? part("minutes") : 0 };
      }
      default: {
        const steps = part("steps");
        const again = Math.min(part("again"), steps);
        return { steps, again, share: percent(again, steps) };
      }
    }
  }

  return {
    read(q) {
      const project = q.get("project") || "";
      if (project && known.size && !known.has(project)) return { status: 404, body: { error: "no such project", why: project + " is not registered in the mock store", fix: "Choose a registered project." } };
      const raw = q.get("days");
      let days = 14;
      if (raw !== null && raw !== "") {
        if (!/^\d+$/.test(raw)) return invalid("days must be a positive whole number");
        days = Number(raw);
        if (days <= 0 || days > 90) return invalid("days must be between 1 and 90");
      }
      const rows = Object.fromEntries(MEASURE_BLOCKS.map((b) => [b, (fixture[b]?.items || []).filter((i) => !project || i.project === project)]));
      const now = count(rows, until - days * DAY, until, true);
      // The window before is counted from the rows while it lies inside the
      // fixture's days.
      const earlier = days * 2 <= span ? count(rows, until - 2 * days * DAY, until - days * DAY, false) : null;
      const share = project && everyTask ? rows.lead_time.length / everyTask : 1;
      const block = (name) => {
        const keys = MEASURE_COUNTS[name];
        const listed = now[name].rows;
        return {
          ...Object.fromEntries(keys.map((k) => [k, now[name][k]])),
          before: earlier ? Object.fromEntries(keys.map((k) => [k, earlier[name][k]])) : fixtureBefore(name, share),
          ...(name === "lead_time" ? { phases: now.lead_time.phases } : {}),
          items: listed.slice(0, cap),
          items_more: Math.max(0, listed.length - cap),
        };
      };
      return {
        status: 200,
        body: {
          project,
          days,
          since: new Date(until - days * DAY).toISOString().replace(/\.\d{3}Z$/, "Z"),
          until: fixture.until,
          ...Object.fromEntries(MEASURE_BLOCKS.map((b) => [b, block(b)])),
        },
      };
    },
  };
}

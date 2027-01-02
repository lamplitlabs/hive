import { sessionOf } from "./session-tasks.mjs";

// Keep links to the same tasks, conversations and PRs as the rest of the
// console. The merged checkout task has one outstanding browser check, and
// the cart badge is one of the old results an older hub is full of.
export function sampleOutcomes(tasks, conversations, now) {
  const scenarios = [
    ["TASK-016", "needs_you", "Approve publishing version 0.4.2 in the session.", ["The package installs from the registry."]],
    ["TASK-005", "blocked", "The browser was unavailable. Resume verification on the merged change.",
      ["Checkout shows the estimated delivery day.", "An order without an address has no estimate."],
      ["Checkout test: the delivery day appeared below the order total.", ""]],
    ["TASK-006", "review", "Clear the timer when an upload fails, then request another review.",
      ["The caller can set a timeout.", "A failed upload rejects only once."]],
    ["TASK-015", "working", "Comparing results against the previous search.", ["The same products appear in the same order."]],
    ["TASK-002", "working", "Repeating the checkout test.", ["Checkout totals pass 20 consecutive runs."]],
    ["TASK-003", "review", "Waiting for review of the migration guide.", ["The README includes upgrade instructions."]],
    ["TASK-007", "unknown", "Closed without recorded delivery. Open the original request for details.", []],
  ];
  const login = conversations.find((c) => c.id === "chat-20261017T143000-f7a8b9");
  if (login) {
    tasks = [...tasks, { ...login, id: "TASK-017", origin: `session:${login.id}` }];
    scenarios.push(["TASK-017", "verified", "The login test passed on the merged change.",
      ["Login passes repeatedly without retries."], ["Signed in successfully in 30 consecutive browser runs, with retries disabled."]]);
  }
  return scenarios.flatMap(([id, state, note, checks, evidence], i) => {
    const t = tasks.find((t) => t.id === id);
    if (!t) return [];
    const pr = t._detail?.delivery;
    return [{
      id, state, note, checks, evidence: evidence ?? checks.map(() => ""),
      title: t.title, request: t.brief || t.title, project: t.project, session: sessionOf(t) || "",
      at: new Date(now - (i + 1) * 23 * 60000).toISOString(), url: pr?.url || "", sha: pr?.sha || "",
      reviewer: pr?.number ? "demo-reviewer" : "", job: "", number: pr?.number || 0, revision: 1,
      can_resume: state === "blocked", can_finish: ["blocked", "unknown"].includes(state),
    }];
  });
}

// The owner ends results as they stand. One that changed since it was shown,
// or that somebody still works on, is left alone; the answer is how many ended.
function finish(items, asked, at) {
  const ended = items.filter((i) => i.can_finish && asked.some((a) => a.id === i.id && a.revision === i.revision));
  for (const item of ended)
    Object.assign(item, {
      state: "finished", note: "You finished this without a check.", at,
      can_finish: false, can_resume: !!item.sha, revision: item.revision + 1,
    });
  return ended.length;
}

export function updateOutcome(items, body, at) {
  if (body?.action === "finish") {
    const finished = finish(items, Array.isArray(body.items) ? body.items : [], at);
    items.sort((a, b) => Date.parse(b.at) - Date.parse(a.at));
    return finished && { finished };
  }
  const item = items.find((i) => i.id === body?.id);
  if (!item || item.revision !== body.revision) return false;
  if (body.action === "edit" && Array.isArray(body.checks) && body.checks.length) {
    item.checks = body.checks;
    item.evidence = item.checks.map(() => "");
    if (item.state === "verified") {
      item.state = "blocked";
      item.can_resume = true;
      item.can_finish = true;
      item.note = "The checks changed. Resume verification to collect fresh evidence.";
    }
  } else if (body.action === "resume" && item.can_resume) {
    item.state = "verifying";
    item.can_resume = false;
    item.can_finish = false;
    item.note = "Checking the merged change again.";
  } else return false;
  item.at = at;
  item.revision++;
  items.sort((a, b) => Date.parse(b.at) - Date.parse(a.at));
  return true;
}

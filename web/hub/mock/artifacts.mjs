// The owner's live artifacts are separate from the read-only chat and job reports.
const calculator = `<style>
  body { margin:0; background:#f5f8f3; color:#173f36; font:16px system-ui; }
  main { max-width:26rem; margin:auto; padding:clamp(20px,6vw,48px); }
  output { display:block; font:clamp(42px,10vw,70px) Georgia; margin:.12em 0; }
  label { display:block; margin-top:2em; font-weight:500; }
  b { float:right; font-variant-numeric:tabular-nums; }
  input { width:100%; margin:1em 0 0; accent-color:#13745b; }
</style>
<main>
  Projected savings
  <output id="total" for="monthly years"></output>
  <small>Starting at $0, without interest</small>
  <label>Monthly deposit <b id="amount"></b><input type="range" id="monthly" min="25" max="1500" step="25" value="350"></label>
  <label>Years <b id="duration"></b><input type="range" id="years" min="1" max="20" value="5"></label>
</main>
<script>
  const get = id => document.getElementById(id);
  function update() {
    const monthly = Number(get('monthly').value), years = Number(get('years').value);
    get('amount').textContent = '$' + monthly.toLocaleString('en-US');
    get('duration').textContent = years;
    get('total').value = '$' + (monthly * years * 12).toLocaleString('en-US');
  }
  document.addEventListener('input', update);
  update();
</script>`;

function examples() {
  const ago = minutes => new Date(Date.now() - minutes * 60000).toISOString();
  const jobs = [
    ["Product Designer", "Papertrail · Remote", "new"],
    ["Design Engineer", "Linden Labs · Berlin", "new"],
    ["Senior UX Designer", "Northstar · London", "interview"],
    ["Product Designer", "Fieldwork · Amsterdam", "applied"],
    ["UI Designer", "Daybreak · Remote", "offer"],
  ].map(([title, detail, status]) => ({ title, detail, status, done: false, url: "" }));
  const steps = ["Proofread the landing page", "Test checkout on mobile", "Send the launch email"]
    .map((title, index) => ({ title, detail: "", status: "new", done: index < 2, url: "" }));
  return [
    { id: "job-search", revision: 1, updated_at: ago(5), title: "Job search", kind: "tracker", items: jobs, html: "" },
    { id: "launch", revision: 1, updated_at: ago(90), title: "Launch checklist", kind: "checklist", items: steps, html: "" },
    { id: "savings", revision: 1, updated_at: ago(1440), title: "Savings calculator", kind: "app", items: [], html: calculator },
  ];
}

const runs = [
  { id: "job-azure-1200", updated_at: "2026-12-16T12:00:00Z" },
  { id: "job-azure-0600", updated_at: "2026-12-16T06:00:00Z" },
].map(run => ({ ...run, kind: "report", source: "jobs", project: "demo-app", schedule: "schedule:SCHED-123", title: "Azure cost analysis" }));

export function exampleJobReport(id) {
  const run = runs.find(r => r.id === id);
  if (!run) return null;
  const [total, compute, storage] = run === runs[0] ? ["42.80", "35.20", "7.60"] : ["39.10", "31.80", "7.30"];
  const bytes = `<!doctype html><meta charset="utf-8"><title>${run.title}</title>
    <style>body{font:16px system-ui;color:#173f36;background:#fff;margin:6%}h1{font-size:22px}strong{display:block;font-size:36px;margin:1em 0 .25em}p{border-top:1px solid #d2e1d9;padding-top:1em}b{float:right}</style>
    <h1>${run.title}</h1>Example data · ${run.updated_at.slice(0, 16).replace("T", " ")} UTC
    <strong>$${total}</strong>Spend over the last 6 hours
    <p>Compute <b>$${compute}</b></p><p>Storage <b>$${storage}</b></p>`;
  return { type: "text/html; charset=utf-8", bytes };
}

const reports = [
  { source: "chat", id: "chat-20261018T091500-a1b2c3", title: "Settings has a theme toggle", updated_at: "2026-10-18T09:15:00Z" },
  { source: "jobs", id: "job-20260901T190200Z-87e2d1", title: "Checkout shows its total after the price lookup", updated_at: "2026-09-01T19:02:00Z" },
].map(report => ({ ...report, kind: "report", project: "demo-app" }));

const ok = body => ({ status: 200, body });
const fail = (status, error) => ({ status, body: { error } });

function validApp(html, files) {
  let bytes = Buffer.byteLength(html);
  if (files == null) return bytes <= 400_000 && Buffer.byteLength(JSON.stringify(html)) <= 500 * 1024;
  if (Array.isArray(files) || typeof files !== "object" || Object.keys(files).length > 499) return false;
  for (const [path, content] of Object.entries(files)) {
    if (typeof content !== "string" || Buffer.byteLength(path) > 1024 || /^index\.html$/i.test(path)
        || /[\\:%?#\p{Cc}]/u.test(path) || path.split("/").some(p => !p || p === "." || p === "..")) return false;
    if (content.startsWith("data:image/")) {
      const image = /^data:image\/[a-zA-Z0-9.+-]{1,64};base64,([a-zA-Z0-9+/]*={0,2})$/.exec(content);
      if (!image || image[1].length % 4) return false;
      bytes += Buffer.byteLength(image[1], "base64");
    } else bytes += Buffer.byteLength(content);
  }
  return bytes <= 100_000_000;
}

function summary({ id, revision, updated_at, title, kind, items }) {
  const count = items.filter(item => kind === "tracker" ? item.status === "new" : item.done).length;
  return { id, revision, updated_at, title, kind, count, total: items.length };
}

export function createArtifactsMock(fresh) {
  const live = fresh ? [] : examples();
  let next = 1;
  return function route(method, path, q, body) {
    const [resource, id] = path;
    if (resource === "artifact-reports" && path.length === 1 && method === "GET") {
      const query = (q.get("q") || "").trim().toLowerCase();
      const offset = Number(q.get("offset") ?? 0), limit = Number(q.get("limit") ?? 40);
      if (!Number.isInteger(offset) || offset < 0 || !Number.isInteger(limit) || limit < 1 || limit > 100)
        return fail(400, "Invalid report page");
      const schedule = q.get("schedule"), project = q.get("project");
      const source = schedule ? runs.filter(r => r.schedule === schedule && r.project === project) : [runs[0], ...reports];
      const rows = fresh ? [] : source.filter(r => [r.title, r.project, r.id].some(s => s.toLowerCase().includes(query)));
      return ok({ reports: rows.slice(offset, offset + limit), more: offset + limit < rows.length });
    }
    if (resource !== "artifact-library" || path.length > 2) return fail(404, "Unknown route");
    const index = live.findIndex(item => item.id === id);
    const current = live[index];
    if (method === "GET") {
      if (!id) return ok({ artifacts: live.map(summary) });
      return current ? ok(current) : fail(404, "Artifact not found");
    }
    if (id ? !["PATCH", "DELETE"].includes(method) : method !== "POST") return fail(405, "Method not allowed");
    if (id && (!current || current.revision !== body?.revision)) return fail(409, "This artifact has changed");
    if (method === "DELETE") {
      live.splice(index, 1);
      return ok({ deleted: true });
    }
    const draft = (id ? body.draft : body) ?? {};
    const { title, kind, items = [], html = "" } = draft;
    const files = draft.files ?? current?.files;
    if (typeof title !== "string" || !title.trim() || !["tracker", "checklist", "app"].includes(kind) || (current && current.kind !== kind)
        || !Array.isArray(items) || typeof html !== "string" || (kind === "app" ? !html.trim() || items.length : html || items.length > 500)
        || (kind === "app" ? !validApp(html, files) : files != null)
        || items.some(item => typeof item?.title !== "string" || !item.title.trim())) return fail(400, "Invalid artifact");
    const artifact = {
      id: id ?? `artifact-${next++}`, revision: (current?.revision ?? 0) + 1, updated_at: new Date().toISOString(),
      title: title.trim(), kind, html, ...(files == null ? {} : { files }), items: items.map(item => ({ detail: "", url: "", status: "new", done: false, ...item })),
    };
    if (current) live.splice(index, 1);
    live.unshift(artifact);
    return ok(artifact);
  };
}

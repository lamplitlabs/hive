import test from "node:test";
import assert from "node:assert/strict";
import { register } from "node:module";

// work-steps.ts imports computer-words extensionless, the way Next resolves
// it; the hub's test loader resolves it here.
register("../project/tsx-test-loader.mjs", import.meta.url);

const {
  DETAILS_OFF,
  DETAILS_ON,
  WORK_DETAILS_KEY,
  fileNameOf,
  plainCount,
  plainKeysHint,
  plainLine,
  plainLive,
  plainPlaceholder,
  plainRows,
  plainSend,
  plainStep,
  sideButton,
  siteOf,
  toolParts,
} = await import("./work-steps.ts");

const step = (kind, over = {}) => ({ n: 1, kind, content: "", command: "", exit_code: null, ...over });
const mcp = (content) => step("mcp", { content, command: content.split(" ")[0] });

// What a person who does not write software must never meet in a Work
// session: a tool's id, the arguments it was called with, a shell line.
const MACHINERY = /mcp__|[{}"]|\$TMPDIR|&&|\bcurl\b|\bpython3?\b|\bls -|\bms\b/;

test("a connected tool's call reads as what was done, to which file", () => {
  assert.equal(plainLine(mcp('mcp__excel__read_data_from_excel {"filepath":"Q3-sales.xlsx","sheet_name":"Sales"}')), "Read data from Excel · Q3-sales.xlsx");
  assert.equal(plainLine(mcp('mcp__excel__create_pivot_table {"filepath":"Q3-sales.xlsx","rows":["Region"]}')), "Created pivot table · Q3-sales.xlsx");
  assert.equal(plainLine(mcp('mcp__excel__write_data_to_excel {"filepath":"/home/owner/Documents/Finance/Q3-by-region.xlsx"}')), "Wrote data to Excel · Q3-by-region.xlsx");
  assert.equal(plainLine(mcp('mcp__excel__create_chart {"filepath":"Q3-sales.xlsx","chart_type":"bar"}')), "Created chart · Q3-sales.xlsx");
  assert.equal(
    plainLine(mcp('mcp__markitdown__convert_to_markdown {"uri":"file:///home/owner/.hive/work/chat/chat-1/attachments/board%20pack.pdf"}')),
    "Converted to markdown · board pack.pdf",
    "a file address is the file's name, with its spaces",
  );
  assert.equal(plainLine(mcp('mcp__duckdb__query {"query":"SELECT region, sum(revenue) FROM sales GROUP BY 1"}')), "Queried", "a line of SQL is not something to show");
  assert.equal(plainLine(mcp('mcp__playwright__browser_navigate {"url":"https://www.example.com/jobs?page=2"}')), "Opened a web page · example.com");
  assert.equal(plainLine(mcp('mcp__playwright__browser_click {"ref":"e12"}')), "Used the browser");
});

test("a tool call cut short, or with no arguments, still reads as words", () => {
  assert.equal(plainLine(mcp('mcp__excel__read_data_from_excel {"filepath":"Q3-sal')), "Read data from Excel");
  assert.equal(plainLine(mcp("mcp__excel__list_sheets")), "Listed sheets");
  assert.equal(plainLine(step("mcp", { content: "", command: "" })), "Used a tool");
  assert.deepEqual(toolParts(mcp('mcp__my-server__do_thing {"a":1}')), { server: "my-server", tool: "do_thing" });
  assert.deepEqual(toolParts(step("mcp", { command: "plain_tool" })), { server: "", tool: "plain_tool" });
});

test("a command reads as what the agent said it does, never as its line", () => {
  const cmd = step("command", {
    title: "List the candidate job titles by company.",
    command: 'cd "$TMPDIR/jobs" && python3 - <<\'EOF\'\nimport json\nEOF',
    content: 'cd "$TMPDIR/jobs" && python3 - <<\'EOF\'\nimport json\nEOF',
  });
  assert.equal(plainLine(cmd), "List the candidate job titles by company");
  const bare = step("command", { command: "ls -la ~/Downloads | wc -l", content: "ls -la ~/Downloads | wc -l" });
  assert.equal(plainLine(bare), "Worked on this computer", "a command with no words of its own shows none of its line");
  assert.equal(plainLive(bare), "Working…");
  assert.equal(plainLive(cmd), "List the candidate job titles by company…");
});

test("files, searches and pages are named the way a person names them", () => {
  assert.equal(plainLine(step("read", { content: "/Users/work/Desktop/job/CV 2026.pdf:1-40" })), "Read · CV 2026.pdf");
  assert.equal(plainLine(step("read", { content: "a.txt\nb.txt\nc.txt" })), "Read 3 files");
  assert.equal(plainLine(step("write", { content: "notes/Job-list.md (2140 bytes)" })), "Wrote · Job-list.md");
  assert.equal(plainLine(step("edit", { content: "C:\\Users\\me\\Report.docx: 2 replacements" })), "Changed · Report.docx");
  assert.equal(plainLine(step("fetch", { content: "https://www.stepstone.de/jobs/ai-engineer" })), "Read a web page · stepstone.de");
  assert.equal(plainLine(step("search", { content: "AI engineer jobs Germany English" })), "Searched the web · AI engineer jobs Germany English");
  assert.equal(plainLine(step("grep", { content: "invoice|Rechnung" })), "Searched your files", "a pattern is the machinery's");
  assert.equal(plainLine(step("subagent", { command: "survey", content: "Read every PDF" })), "Asked a helper");
  assert.equal(fileNameOf("/a/b/c.xlsx"), "c.xlsx");
  assert.equal(fileNameOf("folder/"), "folder");
  assert.equal(siteOf("not a url"), "");
});

test("what only the machinery cares about has no line", () => {
  for (const kind of ["observation", "note", "assistant", "plan", "exit"]) assert.equal(plainStep(step(kind, { content: "anything" })), null, kind);
  assert.equal(plainLine(step("note", { content: "read memory from ~/.hive/memory/user.md (16392 bytes) into the system prompt" })), "");
});

test("no line of a Work session shows a tool id, arguments or a shell line", () => {
  const steps = [
    mcp('mcp__excel__create_chart {"filepath":"Q3-sales.xlsx","sheet_name":"Summary","chart_type":"bar"}'),
    mcp('mcp__duckdb__query {"query":"select * from \'x.csv\' where a > 1"}'),
    step("command", { command: 'curl -sS -m 30 "https://api.github.com/users/x" | python3 -c "import json"', content: "curl …" }),
    step("command", { title: "Ask the job boards of about 330 more companies for their open positions", command: "cd /tmp && python3 run.py" }),
    step("process", { command: "output bg-3", content: "output bg-3" }),
    step("read", { content: "/Users/work/.hive/work/chat/chat-1/tmp/cv_src_p1.png" }),
    step("skill", { content: "docx" }),
    step("memory", { content: "remember x" }),
    step("hook", { content: "pre-tool" }),
    step("task", { content: "create" }),
  ];
  for (const s of steps) {
    const line = plainLine(s);
    assert.ok(line, s.kind + " has a line");
    assert.ok(!MACHINERY.test(line), s.kind + " shows machinery: " + line);
    assert.ok(!MACHINERY.test(plainLive(s)), s.kind + " shows machinery while running: " + plainLive(s));
  }
});

test("the rows of a run: the agent's own steps in order, failures marked", () => {
  const items = [
    { step: step("assistant", { n: 1 }), result: null, thought: 12 },
    { step: step("command", { n: 2, title: "List the files in the Finance folder" }), result: { exit_code: 0 } },
    { step: step("note", { n: 3, content: "web_search tool on through duckduckgo" }), result: null },
    { step: mcp('mcp__excel__create_chart {"filepath":"Q3-sales.xlsx"}'), result: { exit_code: 1 } },
    { step: step("subagent", { n: 5 }), result: null },
    { step: step("read", { n: 6, depth: 1, content: "inner.txt" }), result: { exit_code: 0 } },
    { step: step("error", { n: 7, content: "provider_error: request or response body error" }), result: null },
  ];
  items[3].step.n = 4;
  const rows = plainRows(items);
  assert.deepEqual(
    rows.map((r) => [r.n, r.words, r.subject, r.failed]),
    [
      [2, "List the files in the Finance folder", "", false],
      [4, "Created chart", "Q3-sales.xlsx", true],
      [5, "Asked a helper", "", false],
      [7, "Something went wrong", "provider_error: request or response body error", true],
    ],
    "no thought, no note of Hive's, no step of a helper's",
  );
  assert.equal(plainCount(rows.length), "4 steps");
  assert.equal(plainCount(1), "1 step");
  assert.equal(plainCount(1200), "1,200 steps");
});

test("the running line says what is going on, in the same words", () => {
  assert.equal(plainLive(null), "Getting started…");
  assert.equal(plainLive(step("assistant")), "Thinking…");
  assert.equal(plainLive(step("plan", { content: "plan: 0/3 done" })), "Planning the work…");
  assert.equal(plainLive(step("observation", { content: "total 312\n-rw-r--r-- 1 owner staff" })), "Working…", "what came back is never read out");
  assert.equal(plainLive(step("note", { content: "sending older command outputs trimmed" })), "Working…");
  assert.equal(plainLive(mcp('mcp__excel__create_chart {"filepath":"Q3-sales.xlsx"}')), "Created chart · Q3-sales.xlsx…");
  assert.equal(plainLive(step("error", { content: "boom" })), "Trying another way…");
});

test("the words around a Work session name files and sending, not work panels and steering", () => {
  assert.equal(sideButton(false).label, "Show files");
  assert.equal(sideButton(true).label, "Hide files");
  for (const text of [plainPlaceholder(true), plainPlaceholder(false), plainKeysHint(true), plainKeysHint(false), plainSend("now").label, plainSend("now").title, plainSend("later").label, plainSend("later").title, sideButton(true).title, sideButton(false).title])
    assert.ok(!/steer|queue|turn|terminal/i.test(text), text);
  assert.match(plainKeysHint(true), /Enter sends it to the agent now/);
  assert.equal(WORK_DETAILS_KEY, "hive.work.details");
  assert.notEqual(DETAILS_ON, DETAILS_OFF);
});

test("the shared terminal reads in plain words, without what was typed", () => {
  assert.deepEqual(plainStep(step("terminal", { command: "type npm publish", content: "type npm publish" })), { words: "Typed in the shared terminal", subject: "", icon: "step" });
  assert.equal(plainLine(step("terminal", { command: "key ctrl+c", content: "key ctrl+c" })), "Pressed a key in the shared terminal");
  assert.equal(plainLine(step("terminal", { command: "read", content: "read" })), "Read the shared terminal");
});

import assert from "node:assert/strict";
import { test } from "node:test";
import { addTabs, afterClose, autoOpen, browserAddress, browserLabel, browserPage, changedNewLines, devServerUrl, editBlocks, extractLinks, fileName, isConsoleUrl, isLocalUrl, latestPlanStep, linkLabel, localPages, makeTab, pageLabel, pageText, readPaths, stepBrowser, stepPage, stepPath, tabId, terminalEntries, touchedFiles, visitedPages } from "./canvas.ts";

let n = 0;
const step = (kind, content, over = {}) => ({ n: ++n, at: "2026-10-27T10:0" + (n % 10) + ":00Z", kind, content, command: "", exit_code: null, duration_ms: 0, prompt_tokens: 0, completion_tokens: 0, model: "", ...over });
const reset = () => {
  n = 0;
};

test("stepPath reads the path off an edit or a write, nothing off other steps", () => {
  assert.equal(stepPath(step("edit", "src/http.ts\n<<<<<<< SEARCH\na\n=======\nb\n>>>>>>> REPLACE")), "src/http.ts");
  assert.equal(stepPath(step("edit", "src/http.ts: 1 block replaced")), "src/http.ts");
  assert.equal(stepPath(step("write", "docs/notes.md (1234 bytes)")), "docs/notes.md");
  assert.equal(stepPath(step("read", "src/http.ts:40-50")), "");
  assert.equal(stepPath(step("command", "ls")), "");
});

test("readPaths and stepPage strip ranges and keep the first line", () => {
  assert.deepEqual(readPaths(step("read", "src/http.ts:40-50\nREADME.md\n")), ["src/http.ts", "README.md"]);
  assert.equal(stepPage(step("fetch", "https://docs.rs/reqwest/latest/")), "https://docs.rs/reqwest/latest/");
  assert.equal(stepPage(step("search", "retry after header")), "retry after header");
  assert.equal(stepPage(step("command", "curl x")), "");
});

const navigate = (url, over = {}) => step("mcp", 'mcp__playwright__browser_navigate {"url":' + JSON.stringify(url) + "}", { command: "mcp__playwright__browser_navigate", ...over });

test("a browser tool's navigation is a page; its other calls are not", () => {
  reset();
  assert.equal(stepPage(navigate("http://127.0.0.1:3000/posts/x")), "http://127.0.0.1:3000/posts/x");
  assert.equal(browserPage(navigate("https://docs.rs/reqwest/")), "https://docs.rs/reqwest/");
  // Another browser server's navigate counts; its clicks and screenshots do not.
  assert.equal(stepPage(step("mcp", 'mcp__chrome__browser_navigate {"url":"https://x.org/"}', { command: "mcp__chrome__browser_navigate" })), "https://x.org/");
  assert.equal(stepPage(step("mcp", 'mcp__playwright__browser_click {"ref":"e12"}', { command: "mcp__playwright__browser_click" })), "");
  assert.equal(stepPage(step("mcp", 'mcp__playwright__browser_take_screenshot {"filename":"check.png"}', { command: "mcp__playwright__browser_take_screenshot" })), "");
  // A url that is not a web page, or arguments cut short before it, open nothing.
  assert.equal(stepPage(navigate("file:///etc/passwd")), "");
  assert.equal(stepPage(step("mcp", 'mcp__playwright__browser_navigate {"ur', { command: "mcp__playwright__browser_navigate" })), "");
  // Escapes in the url come through as the agent meant them.
  assert.equal(stepPage(step("mcp", 'mcp__playwright__browser_navigate {"url":"https://x.org/a\\u0026b=1"}', { command: "mcp__playwright__browser_navigate" })), "https://x.org/a&b=1");
});

test("a browser tool's local page opens live in the Browser tab, a web page as a Page with its snapshot", () => {
  reset();
  const steps = [step("command", "npm run dev &", { command: "npm run dev &" }), step("observation", "started"), navigate("http://127.0.0.1:3000/"), step("observation", "- Page URL: http://127.0.0.1:3000/\n- Page Title: Blog\n- Page Snapshot:\n```yaml\n- heading \"Hello\"\n```", { exit_code: 0 })];
  const opened = autoOpen(steps, 0);
  assert.deepEqual(
    opened.open.map((t) => t.id),
    ["terminal", "browser:http://127.0.0.1:3000/"],
  );
  assert.equal(opened.front, "browser:http://127.0.0.1:3000/");
  assert.equal(makeTab("page", "http://127.0.0.1:3000/").label, "127.0.0.1");
  assert.equal(makeTab("browser", "http://127.0.0.1:3000/").label, "127.0.0.1:3000");
  assert.equal(makeTab("browser", "http://localhost:3000/settings/x").label, "localhost:3000/settings");
  assert.equal(makeTab("browser").label, "Browser");
  // The snapshot stays a page away in the Pages menu.
  assert.deepEqual(visitedPages(steps), ["http://127.0.0.1:3000/"]);
  assert.deepEqual(localPages(steps), ["http://127.0.0.1:3000/"]);
  assert.equal(pageText(steps, "http://127.0.0.1:3000/").text, steps[3].content);
  // A web page is not framed: it opens as a Page.
  const web = autoOpen([navigate("https://docs.rs/reqwest/"), step("observation", "- Page URL: https://docs.rs/reqwest/", { exit_code: 0 })], 0);
  assert.deepEqual(
    web.open.map((t) => t.id),
    ["page:https://docs.rs/reqwest/"],
  );
  // A navigation that failed still shows what came back.
  const broken = [navigate("http://localhost:3123/"), step("observation", "mcp__playwright__browser_navigate: npx closed its stdin: Broken pipe", { exit_code: 1 })];
  assert.equal(pageText(broken, "http://localhost:3123/").exit_code, 1);
});

test("local addresses are the Browser tab's; 0.0.0.0 is where a server listens, not where a browser goes", () => {
  for (const u of ["http://localhost:3000/", "http://127.0.0.1:8787/x", "http://[::1]:3000/", "http://0.0.0.0:5173/", "https://app.localhost/", "http://mymac.local:3000/"]) assert.equal(isLocalUrl(u), true, u);
  for (const u of ["https://docs.rs/", "http://example.com/", "file:///etc/hosts", "not a url", "http://localhost.evil.com/"]) assert.equal(isLocalUrl(u), false, u);
  assert.equal(browserAddress("http://0.0.0.0:5173/app"), "http://localhost:5173/app");
  assert.equal(browserAddress("http://127.0.0.1:5173/"), "http://127.0.0.1:5173/");
  assert.equal(browserLabel("http://0.0.0.0:5173/"), "0.0.0.0:5173");
});

test("a dev server announcing itself in a command's output opens the Browser tab", () => {
  reset();
  assert.equal(devServerUrl("\n  VITE v5.4.2  ready in 300 ms\n\n  \u279c  Local:   http://localhost:5173/\n  \u279c  Network: use --host"), "http://localhost:5173/");
  assert.equal(devServerUrl("   \u25b2 Next.js 16.0.0\n   - Local:        http://localhost:3000\n   - Network:      http://192.168.1.4:3000"), "http://localhost:3000");
  assert.equal(devServerUrl("Listening on http://0.0.0.0:8080"), "http://localhost:8080");
  assert.equal(devServerUrl("Server running at http://127.0.0.1:8787/."), "http://127.0.0.1:8787/");
  // A local URL quoted in passing - a test's fixture, an error - is not a server.
  assert.equal(devServerUrl('assert.equal(url, "http://localhost:8765/chat/")'), "");
  assert.equal(devServerUrl("curl: (7) Failed to connect to localhost port 3000"), "");
  assert.equal(devServerUrl("PASS src/a.test.ts"), "");
  // A web address is never one.
  assert.equal(devServerUrl("Local: https://docs.rs/"), "");

  const start = step("command", "npm run dev", { command: "npm run dev" });
  const up = step("observation", "  \u279c  Local:   http://localhost:5173/", { exit_code: null });
  assert.equal(stepBrowser(up, start), "http://localhost:5173/");
  // The same words after a failed command, or without a command before them, open nothing.
  assert.equal(stepBrowser(step("observation", "Local: http://localhost:5173/", { exit_code: 1 }), start), "");
  assert.equal(stepBrowser(up, step("assistant", "hi")), "");
  assert.equal(stepBrowser(up, null), "");

  reset();
  const steps = [step("command", "npm run dev", { command: "npm run dev" }), step("observation", "  \u279c  Local:   http://localhost:5173/", { exit_code: null }), step("edit", "src/App.tsx\n<<<<<<< SEARCH\na\n=======\nb\n>>>>>>> REPLACE")];
  const opened = autoOpen(steps, 0);
  assert.deepEqual(
    opened.open.map((t) => t.id),
    ["terminal", "browser:http://localhost:5173/", "file:src/App.tsx"],
  );
  assert.equal(opened.front, "file:src/App.tsx");
  // Only the newest step counts for the front: the server coming up after the edit brings the browser forward.
  const later = autoOpen([...steps, step("command", "npm run dev", { command: "npm run dev" }), step("observation", "Local: http://localhost:5173/", { exit_code: null })], 3);
  assert.equal(later.front, "browser:http://localhost:5173/");
  // A subagent's server is its own story.
  assert.deepEqual(localPages([step("command", "npm run dev", { command: "npm run dev", depth: 1 }), step("observation", "Local: http://localhost:5173/", { depth: 1 })]), []);
});

test("the console's own address never opens a Browser tab", () => {
  const consoleAt = "http://127.0.0.1:8765";
  // The same port on any loopback name is the console; another port, or another host, is not.
  for (const u of ["http://127.0.0.1:8765/", "http://localhost:8765/chat/", "http://[::1]:8765/", "http://0.0.0.0:8765/", "http://hive.localhost:8765/"]) assert.equal(isConsoleUrl(u, consoleAt), true, u);
  for (const u of ["http://127.0.0.1:8766/", "http://localhost:3000/", "http://mymac.local:8765/", "not a url"]) assert.equal(isConsoleUrl(u, consoleAt), false, u);
  assert.equal(isConsoleUrl("http://127.0.0.1:8765/", ""), false);
  assert.equal(isConsoleUrl("http://localhost/", "http://127.0.0.1"), true);

  // Hive.app's own log line names the console: no tab, nothing under + -> Browser.
  reset();
  const appLog = [step("command", "tail -n 5 ~/Library/Logs/Hive.log", { command: "tail -n 5 ~/Library/Logs/Hive.log" }), step("observation", "state: ready(http://127.0.0.1:8765/)", { exit_code: 0 })];
  assert.equal(devServerUrl("state: ready(http://127.0.0.1:8765/)", consoleAt), "");
  assert.equal(stepBrowser(appLog[1], appLog[0], consoleAt), "");
  assert.deepEqual(autoOpen(appLog, 0, consoleAt).open.map((t) => t.id), ["terminal"]);
  assert.deepEqual(localPages(appLog, consoleAt), []);
  // A browser tool sent to the console is no live page either.
  assert.deepEqual(localPages([navigate("http://localhost:8765/chat/")], consoleAt), []);
  // Seen from a console on another port, the same line is a server like any other.
  assert.deepEqual(autoOpen(appLog, 0, "http://127.0.0.1:9000").open.map((t) => t.id), ["terminal", "browser:http://127.0.0.1:8765/"]);
  assert.deepEqual(localPages(appLog, "http://127.0.0.1:9000"), ["http://127.0.0.1:8765/"]);
  // A line naming the console and then a dev server gives the dev server.
  assert.equal(devServerUrl("hub ready at http://localhost:8765/, app listening on http://localhost:3000/", consoleAt), "http://localhost:3000/");
  // A dev server on another port opens as before.
  const dev = [step("command", "npm run dev", { command: "npm run dev" }), step("observation", "Local: http://localhost:3000", { exit_code: null })];
  assert.deepEqual(autoOpen(dev, 0, consoleAt).open.map((t) => t.id), ["terminal", "browser:http://localhost:3000"]);
  assert.deepEqual(localPages(dev, consoleAt), ["http://localhost:3000"]);
});

test("labels: file names, page hosts, search queries", () => {
  assert.equal(fileName("web/hub/src/lib/canvas.ts"), "canvas.ts");
  assert.equal(fileName("README.md"), "README.md");
  assert.equal(pageLabel("https://www.docs.rs/reqwest/latest/reqwest/"), "docs.rs/reqwest");
  assert.equal(pageLabel("https://example.com"), "example.com");
  assert.equal(pageLabel("retry after"), "Search: retry after");
  assert.equal(makeTab("file", "src/a.ts").id, "file:src/a.ts");
  assert.equal(makeTab("terminal").label, "Terminal");
  assert.equal(tabId("artifact", "report.html"), "artifact:report.html");
});

test("touchedFiles and visitedPages are newest first and unique", () => {
  reset();
  const steps = [step("edit", "a.ts\n<<<<<<< SEARCH\nx\n=======\ny\n>>>>>>> REPLACE"), step("read", "b.ts:1-3"), step("write", "c.ts (10 bytes)"), step("edit", "a.ts\n<<<<<<< SEARCH\nx\n=======\nz\n>>>>>>> REPLACE"), step("fetch", "https://x.org/p"), step("search", "q"), step("fetch", "https://x.org/p")];
  assert.deepEqual(touchedFiles(steps), ["a.ts", "c.ts", "b.ts"]);
  assert.deepEqual(visitedPages(steps), ["https://x.org/p", "q"]);
});

test("terminalEntries pairs each command with the observation after it", () => {
  reset();
  const steps = [
    step("command", "npm test", { command: "npm test", title: "Run the tests" }),
    step("observation", "FAIL 1 test", { command: "npm test", exit_code: 1, duration_ms: 1200 }),
    step("assistant", "Fixing it."),
    step("command", "npm test", { command: "npm test" }),
    step("observation", "PASS", { command: "npm test", exit_code: 0, duration_ms: 900 }),
    step("command", "sleep 5", { command: "sleep 5 &", depth: 1 }),
    step("observation", "started", { depth: 1 }),
    step("process", "output 3", { command: "output 3" }),
  ];
  const live = terminalEntries(steps, true);
  assert.equal(live.length, 3, "the subagent's command stays out");
  assert.equal(live[0].command, "npm test");
  assert.equal(live[0].title, "Run the tests");
  assert.equal(live[0].output, "FAIL 1 test");
  assert.equal(live[0].exit_code, 1);
  assert.equal(live[0].duration_ms, 1200);
  assert.equal(live[0].running, false);
  assert.equal(live[1].exit_code, 0);
  assert.equal(live[2].kind, "process");
  assert.equal(live[2].running, true, "the last command with no observation yet runs while the session is live");
  assert.equal(terminalEntries(steps, false)[2].running, false);
});

test("pageText finds what a fetch left; editBlocks the blocks for a path", () => {
  reset();
  const steps = [step("fetch", "https://x.org/p"), step("observation", "# Page\nbody", { exit_code: 0 }), step("edit", "a.ts\n<<<<<<< SEARCH\nold\n=======\nnew\n>>>>>>> REPLACE\n<<<<<<< SEARCH\no2\n=======\nn2\n>>>>>>> REPLACE"), step("edit", "b.ts\n<<<<<<< SEARCH\nq\n=======\nr\n>>>>>>> REPLACE")];
  assert.deepEqual(pageText(steps, "https://x.org/p"), { text: "# Page\nbody", at: steps[1].at, exit_code: 0 });
  assert.equal(pageText(steps, "https://none"), null);
  const blocks = editBlocks(steps, "a.ts");
  assert.equal(blocks.length, 2);
  assert.deepEqual([blocks[0].search, blocks[0].replace, blocks[1].search, blocks[1].replace], ["old", "new", "o2", "n2"]);
  assert.equal(editBlocks(steps, "c.ts").length, 0);
  assert.equal(latestPlanStep(steps), null);
});

test("autoOpen opens what new steps touch and brings the newest to the front", () => {
  reset();
  const steps = [step("plan", "plan: 0/2 done\n- [~] a\n- [ ] b"), step("command", "npm test", { command: "npm test" }), step("observation", "ok"), step("edit", "src/a.ts\n<<<<<<< SEARCH\nx\n=======\ny\n>>>>>>> REPLACE"), step("observation", "edited")];
  const all = autoOpen(steps, 0);
  assert.deepEqual(
    all.open.map((t) => t.id),
    ["plan", "terminal", "file:src/a.ts"],
  );
  assert.equal(all.front, "file:src/a.ts");
  // Only what came after step 4 counts on the next pass.
  const later = autoOpen([...steps, step("fetch", "https://x.org/doc"), step("observation", "text")], 5);
  assert.deepEqual(
    later.open.map((t) => t.id),
    ["page:https://x.org/doc"],
  );
  assert.equal(later.front, "page:https://x.org/doc");
  // A plan alone comes forward.
  const planOnly = autoOpen([step("plan", "plan: 1/2 done\n- [x] a\n- [~] b")], 7);
  assert.equal(planOnly.front, "plan");
  // Nothing new, nothing opens.
  assert.deepEqual(autoOpen(steps, 99), { open: [], front: null });
});

test("autoOpen's first look at a long run opens the last three files and one page", () => {
  reset();
  const steps = [];
  for (const p of ["a", "b", "c", "d", "e"]) steps.push(step("write", p + ".ts (1 bytes)"));
  steps.push(step("fetch", "https://x.org/1"), step("fetch", "https://x.org/2"));
  steps.push(step("write", "a.ts (2 bytes)"));
  const first = autoOpen(steps, 0);
  assert.deepEqual(
    first.open.map((t) => t.id),
    ["file:d.ts", "file:e.ts", "page:https://x.org/2", "file:a.ts"],
  );
  assert.equal(first.front, "file:a.ts");
  // Subagent steps do not open tabs.
  assert.deepEqual(autoOpen([step("write", "z.ts (1 bytes)", { depth: 1 })], 0).open, []);
});

test("tab lists: addTabs keeps order, afterClose picks the left neighbour", () => {
  const a = makeTab("terminal");
  const b = makeTab("file", "a.ts");
  const c = makeTab("plan");
  assert.deepEqual(
    addTabs([a, b], [b, c]).map((t) => t.id),
    ["terminal", "file:a.ts", "plan"],
  );
  assert.deepEqual(afterClose([a, b, c], "file:a.ts", "file:a.ts"), { tabs: [a, c], active: "terminal" });
  assert.deepEqual(afterClose([a, b, c], "plan", "file:a.ts"), { tabs: [a, c], active: "plan" });
  assert.deepEqual(afterClose([a], "terminal", "terminal"), { tabs: [], active: "" });
  assert.deepEqual(afterClose([a, b], "terminal", "terminal"), { tabs: [b], active: "file:a.ts" });
  assert.deepEqual(afterClose([a], "terminal", "nope"), { tabs: [a], active: "terminal" });
});

test("links come out newest first, once each, with short labels", () => {
  const links = extractLinks(["See https://github.com/o/r/pull/12 and https://docs.rs/x/latest/x/.", "Opened https://github.com/o/r/pull/12.", "Home http://localhost:8765/chat/ and https://example.com/a/very/long/path/that/goes/on/and/on/for/a/while/longer"], "localhost:8765");
  assert.deepEqual(
    links.map((l) => l.url),
    ["https://example.com/a/very/long/path/that/goes/on/and/on/for/a/while/longer", "https://github.com/o/r/pull/12", "https://docs.rs/x/latest/x/"],
  );
  assert.equal(links[1].label, "o/r#12");
  assert.equal(linkLabel("https://docs.rs/x/latest/x/"), "docs.rs/x/latest/x");
  assert.equal(links[0].label.startsWith("example.com…"), true);
  assert.deepEqual(extractLinks([]), []);
});

test("changedNewLines maps a file's hunks to the new line numbers added", () => {
  const lines = [
    { kind: "meta", text: "--- a/x" },
    { kind: "hunk", text: "@@ -10,3 +10,5 @@" },
    { kind: "context", text: "a" },
    { kind: "add", text: "b" },
    { kind: "add", text: "c" },
    { kind: "del", text: "gone" },
    { kind: "context", text: "d" },
    { kind: "hunk", text: "@@ -30,1 +32,2 @@ fn x(a: i32) -> i32 {" },
    { kind: "add", text: "e" },
  ];
  assert.deepEqual([...changedNewLines(lines)], [11, 12, 32]);
});

test("the agent typing in the shared terminal opens the Terminal tab; its lines stay out of the commands list", () => {
  reset();
  const steps = [
    step("command", "npm test", { command: "npm test", title: "Run the tests" }),
    step("observation", "212 passed", { exit_code: 0 }),
    step("terminal", "type npm publish", { command: "type npm publish" }),
    step("observation", "Enter OTP:", { command: "type npm publish", exit_code: 0 }),
  ];
  // The shared shell is one live process; the commands list holds what ran each in a process of its own.
  assert.deepEqual(terminalEntries(steps, false).map((e) => e.command), ["npm test"]);
  // A run whose only shell work was typed into the shared terminal still opens the tab.
  reset();
  const typed = [step("terminal", "type npm publish", { command: "type npm publish" }), step("observation", "Enter OTP:", { exit_code: 0 })];
  assert.deepEqual(autoOpen(typed, 0).open.map((t) => t.id), ["terminal"]);
  assert.deepEqual(terminalEntries(typed, true), []);
});

test("the newest plan is the one a waiting step is read against", () => {
  reset();
  const steps = [step("plan", "plan: 0/2 done\n- [~] Build\n- [ ] (owner) Type the code"), step("command", "npm run build"), step("plan", "plan: 1/2 done\n- [x] Build\n- [~] (owner) Type the code")];
  assert.equal(latestPlanStep(steps).n, 3);
});

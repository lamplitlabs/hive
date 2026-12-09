// The markup that makes a docs page's commands copy with one click: what each
// control copies, what it is called, and that nothing of it reaches the search
// index, the table of contents, a link or a heading.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import { unified } from "unified";
import rehypeParse from "rehype-parse";
import { toString } from "hast-util-to-string";
import { visit } from "unist-util-visit";

const md = await import("./markdown.ts");
const { boxWords, copyName } = await import("./doc-copy.ts");
const docs = await import("./docs.ts");

const render = (source) => md.renderMarkdown(source, { file: "harness.md", pages: new Map([["landing.md", "/docs/landing/"]]) });
const parse = (html) => unified().use(rehypeParse, { fragment: true }).parse(html);
const has = (node, name) => (node.properties?.className ?? []).includes(name);
function all(root, pick) {
  const found = [];
  visit(root, "element", (node) => {
    if (node !== root && pick(node)) found.push(node);
  });
  return found;
}
const byClass = (root, name) => all(root, (n) => has(n, name));
const byTag = (root, tag) => all(root, (n) => n.tagName === tag);
const fence = (lang, body) => `\`\`\`${lang}\n${body}\n\`\`\`\n`;

test("a block of commands is rows under a bar: each row copies its command, the bar copies them all", () => {
  const body = [
    "# a program Hive starts on this machine",
    "hive mcp add --name playwright --transport stdio --command npx \\",
    "  --arg -y --arg @playwright/mcp@latest   # a real browser",
    "",
    "hive mcp list   # id, name, project",
  ].join("\n");
  const tree = parse(render(`# T\n\n${fence("bash", body)}`).html);
  const [figure] = byTag(tree, "figure");
  assert.deepEqual(figure.properties.className, ["copy-block"]);
  assert.equal(toString(byClass(figure, "copy-name")[0]), "Terminal · 2 commands");
  const [copyAll] = byClass(figure, "copy-all");
  assert.equal(copyAll.tagName, "button");
  assert.equal(copyAll.properties.type, "button");
  // The commands, one per line, a command that goes on kept whole; no comment, no prompt.
  assert.equal(copyAll.properties.dataCopy, "hive mcp add --name playwright --transport stdio --command npx \\\n  --arg -y --arg @playwright/mcp@latest\nhive mcp list");
  assert.equal(copyAll.properties.ariaLabel, "Copy all 2 commands");
  assert.deepEqual(byClass(copyAll, "copy-word").concat(byClass(copyAll, "copy-done")).map((n) => toString(n)), ["Copy all", "Copied"]);

  const rows = byClass(figure, "copy-rows")[0].children;
  assert.deepEqual(rows.map((r) => r.properties.className[0]), ["copy-caption", "copy-row", "copy-row"]);
  // A caption has no prompt and no button.
  assert.equal(toString(rows[0]), "# a program Hive starts on this machine");
  assert.equal(byTag(rows[0], "button").length, 0);
  // A command that goes on after a backslash is one row, its line break kept.
  const buttons = rows.slice(1).map((r) => byTag(r, "button")[0]);
  assert.deepEqual(buttons.map((b) => b.properties.dataCopy), ["hive mcp add --name playwright --transport stdio --command npx \\\n  --arg -y --arg @playwright/mcp@latest", "hive mcp list"]);
  assert.deepEqual(buttons.map((b) => b.properties.ariaLabel), ["Copy the command hive mcp add --name playwright --transport stdio --command npx \\ --arg -y --arg…", "Copy the command hive mcp list"]);
  assert.deepEqual(rows.slice(1).map((r) => toString(byClass(r, "copy-text")[0])), ["hive mcp add --name playwright --transport stdio --command npx \\\n  --arg -y --arg @playwright/mcp@latest", "hive mcp list"]);
  // The prompt is drawn for the eye only.
  for (const row of rows.slice(1)) {
    const [prompt] = byClass(row, "copy-prompt");
    assert.equal(toString(prompt), "$");
    assert.equal(prompt.properties.ariaHidden, "true");
  }
  // The note keeps its hash and stands after the command: a row selected by hand is the line of the file.
  assert.deepEqual(rows.slice(1).map((r) => toString(byClass(r, "copy-line")[0])), [
    "hive mcp add --name playwright --transport stdio --command npx \\\n  --arg -y --arg @playwright/mcp@latest   # a real browser",
    "hive mcp list   # id, name, project",
  ]);
  // The commands are coloured as before.
  assert.ok(byTag(rows[1], "span").some((s) => (s.properties.className ?? []).some((c) => String(c).startsWith("hljs-"))) || byClass(rows[1], "w").length > 0);
  assert.equal(byTag(tree, "pre").length, 0);
});

test("PowerShell names itself and draws its own prompt", () => {
  const tree = parse(render(`# T\n\n${fence("powershell", "wsl --install   # once\nwsl --status")}`).html);
  assert.equal(toString(byClass(tree, "copy-name")[0]), "PowerShell · 2 commands");
  assert.deepEqual(byClass(tree, "copy-prompt").map((p) => toString(p)), [">", ">"]);
  assert.equal(byClass(tree, "copy-all")[0].properties.dataCopy, "wsl --install\nwsl --status");
});

test("one command is a box without a bar, its button says Copy in words", () => {
  const tree = parse(render(`# T\n\n${fence("bash", "brew install lamplitlabs/tap/hivefleet")}`).html);
  assert.equal(byTag(tree, "figure").length, 0);
  assert.equal(byTag(tree, "figcaption").length, 0);
  const [box] = byClass(tree, "copy-single");
  assert.equal(box.tagName, "div");
  const buttons = byTag(box, "button");
  assert.equal(buttons.length, 1);
  assert.equal(buttons[0].properties.dataCopy, "brew install lamplitlabs/tap/hivefleet");
  assert.equal(buttons[0].properties.ariaLabel, "Copy the command brew install lamplitlabs/tap/hivefleet");
  assert.deepEqual([toString(byClass(buttons[0], "copy-word")[0]), toString(byClass(buttons[0], "copy-done")[0])], ["Copy", "Copied"]);
});

test("a transcript shows what the program answered, and copies only what was typed", () => {
  const tree = parse(render(`# T\n\n${fence("console", "$ hive store archive --dry-run\nstore archive: would move 12 events\n$ hive status")}`).html);
  const rows = byClass(tree, "copy-rows")[0].children;
  assert.deepEqual(rows.map((r) => [r.properties.className[0], byTag(r, "button").length]), [["copy-row", 1], ["copy-output", 0], ["copy-row", 1]]);
  assert.equal(toString(rows[1]), "store archive: would move 12 events");
  assert.equal(byClass(tree, "copy-all")[0].properties.dataCopy, "hive store archive --dry-run\nhive status");
});

test("a script, a file and an answer keep their block and get one button in its corner", () => {
  const script = '#!/bin/sh\nset -eu\nfor f in *.md; do\n  wc -l "$f"   # every one\ndone';
  const json = '{"hooks": [{"event": "pre_tool"}]}';
  const answer = "ID       NAME        PROJECT\nMCP-001  playwright  *";
  const tree = parse(render(`# T\n\n${fence("sh", script)}\n${fence("json", json)}\n${fence("text", answer)}\n${fence("", answer)}`).html);
  const boxes = byClass(tree, "copy-code");
  assert.equal(boxes.length, 4);
  // The block is the block it was: its text exactly, focusable so a keyboard can scroll it.
  assert.deepEqual(boxes.map((b) => toString(byTag(b, "pre")[0])), [`${script}\n`, `${json}\n`, `${answer}\n`, `${answer}\n`]);
  assert.deepEqual(boxes.map((b) => byTag(b, "pre")[0].properties.tabIndex), [0, 0, 0, 0]);
  // One button each, beside the block and not inside it; it copies the block as written, comments and all.
  const buttons = boxes.map((b) => byTag(b, "button"));
  assert.deepEqual(buttons.map((b) => b.length), [1, 1, 1, 1]);
  assert.deepEqual(boxes.map((b) => byTag(byTag(b, "pre")[0], "button").length), [0, 0, 0, 0]);
  assert.deepEqual(buttons.map(([b]) => b.properties.dataCopy), [script, json, answer, answer]);
  assert.deepEqual(buttons.map(([b]) => b.properties.ariaLabel), ["Copy the script", "Copy the json block", "Copy the block", "Copy the block"]);
  // The width of the first line, for the stylesheet to keep it clear of the button.
  assert.deepEqual(boxes.map((b) => b.properties.style), ["--copy-first:9", "--copy-first:34", "--copy-first:28", "--copy-first:28"]);
  assert.equal(byClass(tree, "copy-block").length, 0);
});

test("a diagram is left as it is: no button", () => {
  const tree = parse(render(`# T\n\n${fence("text", "┌───────┐  task   ┌──────┐\n│ owner │ ──────→ │ lead │\n└───────┘         └──────┘")}`).html);
  assert.equal(byTag(tree, "figure").length, 1);
  assert.equal(byTag(tree, "button").length, 0);
  assert.equal(all(tree, (n) => n.properties.dataCopy !== undefined).length, 0);
});

test("a command inside a sentence copies with a click: a plain code with a small button after its text", () => {
  const r = render("# T\n\nRun `hive status`, then `$ hive update`. Set `evolve.loop` in `~/.hive/config`, and `hive settings set daemon.self_update release` last.\n\n- `git push origin main`\n\n| Do | With |\n| --- | --- |\n| See it | `hive board --project my-app` |\n");
  const tree = parse(r.html);
  const commands = byClass(tree, "command");
  assert.deepEqual(commands.map((c) => [c.tagName, c.properties.dataCopy]), [
    ["code", "hive status"],
    // What a click takes has no prompt.
    ["code", "hive update"],
    ["code", "hive settings set daemon.self_update release"],
    ["code", "git push origin main"],
    ["code", "hive board --project my-app"],
  ]);
  // The code is text like the words around it: no role, not in the Tab order, its characters as written.
  for (const c of commands) {
    assert.equal(c.properties.role, undefined);
    assert.equal(c.properties.tabIndex, undefined);
  }
  assert.deepEqual(commands.map((c) => toString(c)), ["hive status", "$ hive update", "hive settings set daemon.self_update release", "git push origin main", "hive board --project my-app"]);
  // The keyboard's way: one real button, named by the command, with no text of its own.
  const buttons = commands.map((c) => byTag(c, "button"));
  assert.deepEqual(buttons.map((b) => b.length), [1, 1, 1, 1, 1]);
  assert.deepEqual(buttons.map(([b]) => [b.properties.type, b.properties.ariaLabel, toString(b)]), [
    ["button", "Copy the command hive status", ""],
    ["button", "Copy the command hive update", ""],
    ["button", "Copy the command hive settings set daemon.self_update release", ""],
    ["button", "Copy the command git push origin main", ""],
    ["button", "Copy the command hive board --project my-app", ""],
  ]);
  // The button never starts a line alone: it is held with the command's last word.
  assert.deepEqual(commands.map((c) => toString(byClass(c, "copy-end")[0])), ["status", "update", "release", "main", "my-app"]);
  // A setting and a path are code as before.
  const plain = byTag(tree, "code").filter((c) => !has(c, "command"));
  assert.deepEqual(plain.map((c) => [toString(c), byTag(c, "button").length, c.properties.dataCopy]), [["evolve.loop", 0, undefined], ["~/.hive/config", 0, undefined]]);
});

test("a last word too long to keep whole wraps like the rest, and the sign follows it", () => {
  const tree = parse(render("# T\n\nUse `curl -fsSLO https://github.com/lamplitlabs/hive/releases/latest/download/SHA256SUMS` there.\n").html);
  const [command] = byClass(tree, "command");
  assert.equal(toString(command), "curl -fsSLO https://github.com/lamplitlabs/hive/releases/latest/download/SHA256SUMS");
  assert.equal(byClass(command, "copy-end").length, 0);
  // The button is the last thing in the code, straight after its text.
  assert.deepEqual(command.children.map((c) => (c.type === "text" ? "text" : c.tagName)), ["text", "button"]);
  assert.equal(command.properties.dataCopy, "curl -fsSLO https://github.com/lamplitlabs/hive/releases/latest/download/SHA256SUMS");
});

test("a command in a link or a heading stays plain code, and no button stands in a button", () => {
  const r = render("# The `hive update` page\n\n## Standing jobs: `hive schedule list`\n\nSee [`hive land --branch B`](landing.md) and [the guide](landing.md), then `hive status`.\n");
  const tree = parse(r.html);
  assert.equal(r.titleHtml, "The <code>hive update</code> page");
  for (const holder of [...byTag(tree, "a"), ...byTag(tree, "h2")]) {
    assert.equal(byTag(holder, "button").length, 0);
    assert.equal(all(holder, (n) => n.properties.dataCopy !== undefined).length, 0);
  }
  assert.deepEqual(byClass(tree, "command").map((c) => c.properties.dataCopy), ["hive status"]);
  assert.equal(byTag(tree, "button").flatMap((b) => byTag(b, "button")).length, 0);
});

test("no word of a button reaches the search index, the table of contents or a heading's id", () => {
  const r = render(`# T\n\nIntro with \`hive status\`.\n\n## Run \`hive evolve status\`\n\nThen \`hive evolve run --project my-app\`.\n\n${fence("bash", "hive evolve status   # the gates\nhive evolve run")}\n${fence("json", '{"a": 1}')}`);
  assert.deepEqual(r.toc, [{ id: "run-hive-evolve-status", text: "Run hive evolve status", level: 2 }]);
  assert.deepEqual(r.sections.map((s) => [s.id, s.text, s.code]), [
    ["", "Intro with hive status.", ["hive status"]],
    ["run-hive-evolve-status", 'Then hive evolve run --project my-app. hive evolve status # the gates hive evolve run {"a": 1}', ["hive evolve run --project my-app"]],
  ]);
  assert.doesNotMatch(JSON.stringify(r.sections), /Cop(y|ied)|Terminal/);
  assert.deepEqual(r.paragraphs, ["Intro with hive status.", "Then hive evolve run --project my-app."]);
});

test("boxWords keeps every character and boxes the words that could break in their middle", () => {
  const span = (className, value) => ({ type: "element", tagName: "span", properties: { className: [className] }, children: [{ type: "text", value }] });
  const nodes = [{ type: "text", value: "hive mcp add --name x \\\n  --url " }, span("hljs-string", '"https://a.example/mcp v2"'), { type: "text", value: " | sh" }];
  const out = { type: "root", children: boxWords(nodes) };
  assert.equal(toString(out), 'hive mcp add --name x \\\n  --url "https://a.example/mcp v2" | sh');
  assert.deepEqual(byClass(out, "w").map((w) => toString(w)), ["--name", "--url", '"https://a.example/mcp', 'v2"']);
  // The colour of a word is kept on both sides of the cut.
  assert.deepEqual(byClass(out, "hljs-string").map((s) => toString(s)), ['"https://a.example/mcp', " ", 'v2"']);
});

test("a button's name says the command on one line, a long one cut at a word", () => {
  assert.equal(copyName("hive status"), "Copy the command hive status");
  assert.equal(copyName("hive mcp add \\\n  --name x"), "Copy the command hive mcp add \\ --name x");
  const long = copyName(`cargo install --git https://github.com/lamplitlabs/hive --locked --root ~/.hive hive ${"--flag ".repeat(20)}`);
  assert.ok(long.length <= "Copy the command ".length + 81 && long.endsWith("…"), long);
});

test("when the clipboard refuses, every button finds the text on the page it stands for", () => {
  // The listener then selects that text, for Ctrl+C. The way from a button to it is written in copy-commands.tsx as
  // selectors (up to a box, down to the text); here each is walked over the markup, so the two cannot drift apart.
  const source = fs.readFileSync(new URL("../components/copy-commands.tsx", import.meta.url), "utf8");
  const ways = [...source.matchAll(/\["(copy-[a-z]+)", "([^"]+)", "([^"]+)"\]/g)].map((m) => m.slice(1));
  assert.deepEqual(ways.map(([kind]) => kind).sort(), ["copy-all", "copy-corner", "copy-one"]);
  const script = "#!/bin/sh\nset -eu\ncargo test";
  const tree = parse(render(`# T\n\n${fence("bash", "# first\nhive a --b   # note\nhive c d")}\n${fence("bash", "hive e f")}\n${fence("sh", script)}\n${fence("json", '{"a": 1}')}`).html);
  const parents = new Map();
  visit(tree, "element", (node, _i, parent) => void parents.set(node, parent));
  // The two shapes of selector the listener uses: one class, or tags one inside the other.
  const closest = (node, selector) => {
    for (let at = parents.get(node); at; at = parents.get(at)) if (at.type === "element" && has(at, selector.slice(1))) return at;
    return null;
  };
  const find = (root, selector) => (selector.startsWith(".") ? byClass(root, selector.slice(1)) : selector.split(" ").reduce((roots, tag) => roots.flatMap((r) => byTag(r, tag)), [root]))[0] ?? null;
  const seen = {};
  for (const button of byTag(tree, "button")) {
    const way = ways.find(([kind]) => has(button, kind));
    if (!way) continue;
    const [kind, box, text] = way;
    assert.ok(box.startsWith("."), `${kind}: the box is found by its class`);
    const holder = closest(button, box);
    assert.ok(holder, `${kind}: no ${box} above the button`);
    const shown = find(holder, text);
    assert.ok(shown, `${kind}: no ${text} inside ${box}`);
    const copied = String(button.properties.dataCopy);
    // A row and a block of code show exactly what their button copies; the rows of a block show every command of it.
    if (kind === "copy-all") for (const line of copied.split("\n")) assert.ok(toString(shown).includes(line), `${kind}: the rows do not show ${line}`);
    else assert.equal(toString(shown).replace(/\s+$/, ""), copied, kind);
    seen[kind] = (seen[kind] ?? 0) + 1;
  }
  assert.deepEqual(seen, { "copy-all": 1, "copy-one": 3, "copy-corner": 2 });
});

test("the stylesheet draws every class the markup writes", () => {
  const css = fs.readFileSync(new URL("../app/docs-copy.css", import.meta.url), "utf8");
  const html = render(`# T\n\nRun \`hive status\`.\n\n${fence("bash", "# first\nhive a --b   # note\nhive c d")}\n${fence("bash", "hive e f")}\n${fence("console", "$ hive g h\nanswer")}\n${fence("json", "{}")}`).html;
  const classes = new Set();
  visit(parse(html), "element", (node) => {
    for (const c of node.properties.className ?? []) if (/^(copy-|command$|w$)/.test(String(c))) classes.add(String(c));
  });
  assert.deepEqual([...classes].sort(), ["command", "copy-all", "copy-bar", "copy-block", "copy-button", "copy-caption", "copy-code", "copy-corner", "copy-done", "copy-end", "copy-line", "copy-name", "copy-note", "copy-one", "copy-output", "copy-prompt", "copy-row", "copy-rows", "copy-sign", "copy-single", "copy-text", "copy-word", "copy-words", "w"]);
  for (const c of classes) assert.ok(css.includes(`.${c}`), `docs-copy.css has no rule for .${c}`);
  // What the listener sets while a control says "copied", and the fact a page read on paper has nothing to click.
  assert.ok(css.includes("[data-copied]"));
  assert.match(css, /@media print/);
});

test("the docs as they are: every control copies something, is named, and stands where a click is its own", () => {
  const { docs: pages } = docs.loadDocs();
  let blocks = 0;
  let rows = 0;
  let inline = 0;
  let corners = 0;
  for (const page of pages) {
    const tree = parse(page.html);
    for (const control of all(tree, (n) => n.properties.dataCopy !== undefined)) {
      assert.ok(String(control.properties.dataCopy).trim() !== "", `${page.file}: a control that copies nothing`);
      const button = control.tagName === "button" ? control : byTag(control, "button")[0];
      assert.ok(button, `${page.file}: a control without a button`);
      assert.ok(String(button.properties.ariaLabel ?? "").startsWith("Copy "), `${page.file}: a button without a name`);
      assert.equal(button.properties.type, "button");
      if (has(control, "copy-one")) rows++;
      else if (has(control, "copy-corner")) corners++;
      else if (has(control, "command")) inline++;
    }
    blocks += byClass(tree, "copy-block").length;
    for (const holder of all(tree, (n) => /^(a|h[1-6]|summary)$/.test(n.tagName))) assert.equal(byTag(holder, "button").length, 0, `${page.file}: a button inside <${holder.tagName}>`);
    for (const button of byTag(tree, "button")) assert.equal(byTag(button, "button").length, 0, `${page.file}: a button inside a button`);
    for (const diagram of byClass(tree, "diagram")) assert.equal(byTag(diagram, "button").length, 0, `${page.file}: a diagram with a button`);
  }
  // The docs hold hundreds of each; a count that falls to a handful means the reader stopped seeing them.
  assert.ok(blocks > 100 && rows > 300 && inline > 500 && corners > 50, JSON.stringify({ blocks, rows, inline, corners }));
});

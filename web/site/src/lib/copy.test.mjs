// The reader of commands the site shares with the console. The file itself is
// the console's, held here word for word; what it decides about the docs is
// held here too, because every docs page is drawn from it.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";

const { commandText, isCommand, readBlock, terminalOf } = await import("./copy.ts");

test("the site's copy.ts is the console's, word for word", () => {
  const root = new URL("../../../../", import.meta.url);
  const site = fs.readFileSync(new URL("web/site/src/lib/copy.ts", root), "utf8");
  const hub = fs.readFileSync(new URL("web/hub/src/lib/copy.ts", root), "utf8");
  assert.ok(site === hub, "web/site/src/lib/copy.ts and web/hub/src/lib/copy.ts differ: change one, then copy it over the other (cp web/hub/src/lib/copy.ts web/site/src/lib/copy.ts)");
});

test("a block of the install guide is its commands: the comments are notes, shown and never copied", () => {
  const block = readBlock(
    [
      "curl -fsSL https://hivefleet.dev/install.sh | sh -s -- --version v0.1.16   # that release, not the latest",
      "curl -fsSL https://hivefleet.dev/install.sh | sh -s -- --dir ~/bin         # another folder",
      "wget -qO- https://hivefleet.dev/install.sh | sh                            # a machine with wget and no curl",
      "",
    ].join("\n"),
    "bash",
  );
  assert.equal(block.kind, "commands");
  assert.equal(block.count, 3);
  assert.deepEqual(block.rows[1], { kind: "command", text: "curl -fsSL https://hivefleet.dev/install.sh | sh -s -- --dir ~/bin", note: "another folder" });
  assert.equal(block.copy, "curl -fsSL https://hivefleet.dev/install.sh | sh -s -- --version v0.1.16\ncurl -fsSL https://hivefleet.dev/install.sh | sh -s -- --dir ~/bin\nwget -qO- https://hivefleet.dev/install.sh | sh");
});

test("a command that goes on after a backslash is one row, and a comment line is a caption", () => {
  const block = readBlock("# a program Hive starts on this machine\nhive mcp add --name playwright --transport stdio --command npx \\\n  --arg -y --arg @playwright/mcp@latest\n\nhive mcp list\n", "bash");
  assert.deepEqual(block.rows, [
    { kind: "note", text: "a program Hive starts on this machine" },
    { kind: "command", text: "hive mcp add --name playwright --transport stdio --command npx \\\n  --arg -y --arg @playwright/mcp@latest", note: "" },
    { kind: "command", text: "hive mcp list", note: "" },
  ]);
  assert.equal(block.count, 2);
});

test("a script, a file and an answer are not commands: they are copied as written", () => {
  assert.deepEqual(readBlock("#!/bin/sh\nset -eu\ncargo test -p hive-store\n", "sh"), { kind: "script", copy: "#!/bin/sh\nset -eu\ncargo test -p hive-store" });
  assert.deepEqual(readBlock("for f in *.md; do\n  wc -l \"$f\"\ndone\n", "bash"), { kind: "script", copy: 'for f in *.md; do\n  wc -l "$f"\ndone' });
  assert.deepEqual(readBlock('{"hooks": []}\n', "json"), { kind: "code", copy: '{"hooks": []}' });
  assert.equal(readBlock("ID       NAME        PROJECT\nMCP-001  playwright  *\n", "text").kind, "code");
});

test("a terminal names itself and its prompt", () => {
  assert.deepEqual(terminalOf("bash"), { name: "Terminal", prompt: "$" });
  assert.deepEqual(terminalOf("powershell"), { name: "PowerShell", prompt: ">" });
});

test("of the code inside a sentence only a command is one, and a click takes it without its prompt", () => {
  for (const yes of ["hive status", "brew upgrade hivefleet", "hive task new", "git push origin main", "$ hive update", "uname -sm"]) assert.equal(isCommand(yes), true, yes);
  for (const no of ["hive", "PATH", "SHA256SUMS", "worker_model", "~/.hive/bin", "--dir ~/bin", "| less", "evolve.loop", "Darwin arm64", "https://hivefleet.dev/install.sh"]) assert.equal(isCommand(no), false, no);
  assert.equal(commandText("$ hive update"), "hive update");
  assert.equal(commandText("  hive status "), "hive status");
});

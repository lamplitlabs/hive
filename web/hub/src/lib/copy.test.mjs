import assert from "node:assert/strict";
import { test } from "node:test";
import { blockCopy, commandAndNote, commandOnly, commandText, isCommand, isShell, readBlock, signSplit, terminalOf, terminalRows } from "./copy.ts";

const command = (text, note = "") => ({ kind: "command", text, note });

test("a shell block is one row per command", () => {
  assert.deepEqual(terminalRows("git fetch origin hive/chat-a1b2c3\ngit switch hive/chat-a1b2c3\nnpm test\n", "sh"), [command("git fetch origin hive/chat-a1b2c3"), command("git switch hive/chat-a1b2c3"), command("npm test")]);
  // Blank lines between commands are spacing, not rows.
  assert.deepEqual(terminalRows("hive status\n\n\nhive board\n", "bash"), [command("hive status"), command("hive board")]);
});

test("a comment after a command is its note, a comment line is a caption, and neither is copied", () => {
  const block = "# a program Hive starts on this machine\nhive mcp connect github            # initialize + tools/list\nhive mcp list [--project my-app]   # id, name, project\n";
  assert.deepEqual(terminalRows(block, "bash"), [
    { kind: "note", text: "a program Hive starts on this machine" },
    command("hive mcp connect github", "initialize + tools/list"),
    command("hive mcp list [--project my-app]", "id, name, project"),
  ]);
  // zsh answers "command not found: #" to a pasted comment.
  assert.equal(blockCopy(block, "bash"), "hive mcp connect github\nhive mcp list [--project my-app]");
});

test("a # inside a word or a quote is not a comment", () => {
  assert.deepEqual(terminalRows("gh issue list --jq '.[] | \"#\\(.number) \\(.title)\"'", "sh"), [command("gh issue list --jq '.[] | \"#\\(.number) \\(.title)\"'")]);
  assert.deepEqual(terminalRows('echo "${#name} # of them" # counted', "sh"), [command('echo "${#name} # of them"', "counted")]);
  assert.deepEqual(terminalRows("open https://hivefleet.dev/docs#install", "sh"), [command("open https://hivefleet.dev/docs#install")]);
  assert.deepEqual(terminalRows("echo it\\'s \\# fine", "sh"), [command("echo it\\'s \\# fine")]);
});

test("a command goes on after a backslash, an operator, an open quote or a here-document", () => {
  assert.deepEqual(terminalRows("hive tracker add --name shop-jira \\\n  --url https://acme.atlassian.net --scope SHOP\nhive tracker list\n", "sh"), [
    command("hive tracker add --name shop-jira \\\n  --url https://acme.atlassian.net --scope SHOP"),
    command("hive tracker list"),
  ]);
  assert.deepEqual(terminalRows("curl -fsSL https://hivefleet.dev/install.sh |\n  sh\n", "sh"), [command("curl -fsSL https://hivefleet.dev/install.sh |\n  sh")]);
  assert.deepEqual(terminalRows("cargo build &&\ncargo test\n", "sh"), [command("cargo build &&\ncargo test")]);
  assert.deepEqual(terminalRows("hive evolve score -- sh -c 'cd web/hub &&\n  node --test \\\n    \"src/**/*.test.mjs\" | python3 gaps.py'\n# gaps.py reads lcov\n", "sh"), [
    command("hive evolve score -- sh -c 'cd web/hub &&\n  node --test \\\n    \"src/**/*.test.mjs\" | python3 gaps.py'"),
    { kind: "note", text: "gaps.py reads lcov" },
  ]);
  // The lines of a here-document are kept as written, a `#` in them too.
  assert.deepEqual(terminalRows("hive post finding --summary \"root cause\" <<'EOF'\n# The retry loop never reads `Retry-After`.\n\nEOF\nhive board\n", "bash"), [
    command("hive post finding --summary \"root cause\" <<'EOF'\n# The retry loop never reads `Retry-After`.\n\nEOF"),
    command("hive board"),
  ]);
  // `<<<` is a word, not a document.
  assert.deepEqual(terminalRows("grep hive <<< \"$PATH\"\nhive status", "bash"), [command('grep hive <<< "$PATH"'), command("hive status")]);
});

test("a transcript gives its typed lines; the answers are shown, not copied", () => {
  const block = "$ hive store archive --dry-run\nstore archive: would move 3 runs\nto the archive\n$ hive store archive\nstore archive: moved 3 runs\n";
  assert.deepEqual(terminalRows(block, "console"), [
    command("hive store archive --dry-run"),
    { kind: "output", text: "store archive: would move 3 runs\nto the archive" },
    command("hive store archive"),
    { kind: "output", text: "store archive: moved 3 runs" },
  ]);
  assert.equal(blockCopy(block, "console"), "hive store archive --dry-run\nhive store archive");
  // Marked as text or not marked at all, a prompt still says what was typed.
  assert.equal(blockCopy("$ hive status\nrunner: on", "text"), "hive status");
  assert.equal(blockCopy("$ hive status\nrunner: on"), "hive status");
  // A typed line that goes on keeps its next line.
  assert.equal(blockCopy("$ curl -fsSL https://example.test/install.sh \\\n    | sh\ninstalled\n", "sh"), "curl -fsSL https://example.test/install.sh \\\n    | sh");
});

test("a script is not cut into commands: it is copied as written", () => {
  for (const script of [
    "#!/bin/sh\n# A check: exit 0 when the tests pass.\nexec cargo test --quiet\n",
    "for f in *.md; do\n  echo \"$f\"\ndone\n",
    "if hive status >/dev/null; then\n  echo up\nfi\n",
    "deploy() {\n  hive land\n}\n",
    "echo 'never closed\nhive status\n",
    "cat <<EOF\nnever closed\n",
  ]) {
    assert.equal(terminalRows(script, "sh"), null, script);
    assert.deepEqual(readBlock(script, "sh"), { kind: "script", copy: script.replace(/\s+$/, "") }, script);
  }
});

test("PowerShell: # is a comment and the backtick goes on", () => {
  assert.deepEqual(terminalRows("wsl --install        # once, as administrator\nwsl sh -c \"curl -fsSL https://hivefleet.dev/install.sh | sh\"\n", "powershell"), [
    command("wsl --install", "once, as administrator"),
    command('wsl sh -c "curl -fsSL https://hivefleet.dev/install.sh | sh"'),
  ]);
  assert.deepEqual(terminalRows("wsl --list `\n  --verbose\n", "powershell"), [command("wsl --list `\n  --verbose")]);
});

test("readBlock: a shell language is commands, another language is code", () => {
  assert.deepEqual(readBlock("hive status\nhive board\n", "bash"), { kind: "commands", rows: [command("hive status"), command("hive board")], count: 2, copy: "hive status\nhive board" });
  assert.deepEqual(readBlock("a:\r\n  b: 1\r\n", "yaml"), { kind: "code", copy: "a:\n  b: 1" });
  assert.deepEqual(readBlock("hive status\n", "text"), { kind: "code", copy: "hive status" });
  assert.deepEqual(readBlock("$ total = 3\nprint", "python"), { kind: "code", copy: "$ total = 3\nprint" });
  assert.deepEqual(readBlock("", "sh"), { kind: "script", copy: "" });
  assert.deepEqual(readBlock(""), { kind: "code", copy: "" });
});

test("readBlock: a block in no language is commands only when every line starts like one", () => {
  assert.equal(readBlock("hive update [--check] [--json]\n").kind, "commands");
  assert.equal(readBlock("ssh -N -L 8765:127.0.0.1:8765 YOU@HOST &   # HOST is the brain's machine\nhive-hand join --brain http://127.0.0.1:8765 CODE\n").kind, "commands");
  assert.equal(readBlock("hive mcp add --name linear \\\n  --url https://mcp.linear.app/mcp\n").kind, "commands");
  for (const notCommands of [
    "A newer Hive v1.2.3 is available - run: hive update\n",
    "by=Homebrew\nupgrade=brew upgrade hivefleet\n",
    "cost today task 12 runs\n           lead 30 runs\n",
    "npm error code ELIFECYCLE\nnpm error errno 1\n",
    "make sure the tests still pass\n",
    "hive status\nrunner: on, 3 jobs\n",
    "don't cut this\n",
    "src/lib/theme.ts\nsrc/app/layout.tsx\n",
  ])
    assert.equal(readBlock(notCommands).kind, "code", notCommands);
});

test("isShell knows the fences of a terminal", () => {
  for (const lang of ["sh", "bash", "zsh", "console", "PowerShell", " shell "]) assert.equal(isShell(lang), true, lang);
  for (const lang of ["", "text", "yaml", "json", "ts", "bat"]) assert.equal(isShell(lang), false, lang);
});

test("terminalOf names the terminal and its prompt", () => {
  assert.deepEqual(terminalOf("bash"), { name: "Terminal", prompt: "$" });
  assert.deepEqual(terminalOf(""), { name: "Terminal", prompt: "$" });
  assert.deepEqual(terminalOf("PowerShell"), { name: "PowerShell", prompt: ">" });
});

test("commandOnly drops the note the CLI writes after a command", () => {
  assert.equal(commandOnly("hive service install  (starts at login), or hive daemon"), "hive service install");
  assert.equal(commandOnly("  hive start "), "hive start");
  assert.equal(commandOnly(""), "");
});

test("commandAndNote cuts a bracketed note off the end, and nothing else", () => {
  assert.deepEqual(commandAndNote("hive init /srv/demo-app  (registers it again)"), { command: "hive init /srv/demo-app", note: "registers it again" });
  assert.deepEqual(commandAndNote("  ssh-keygen -R vm1.example "), { command: "ssh-keygen -R vm1.example", note: "" });
  // Two spaces inside a quoted path are part of the path: a shortened rm -rf would remove another folder.
  assert.deepEqual(commandAndNote("rm -rf '/Users/me/My  Folder'"), { command: "rm -rf '/Users/me/My  Folder'", note: "" });
  assert.deepEqual(commandAndNote("rm -rf '/Users/me/My  (old)'"), { command: "rm -rf '/Users/me/My  (old)'", note: "" });
  assert.deepEqual(commandAndNote("rm -rf '/x/a  (b)'  (only if you want it gone)"), { command: "rm -rf '/x/a  (b)'", note: "only if you want it gone" });
  // A subshell is not a note: one space before it, or brackets inside it.
  assert.deepEqual(commandAndNote("cd /srv && (make clean)"), { command: "cd /srv && (make clean)", note: "" });
  assert.deepEqual(commandAndNote("kill  (echo $(cat pid))"), { command: "kill  (echo $(cat pid))", note: "" });
});

test("commandText drops a prompt before a command and a comment after it", () => {
  assert.equal(commandText("$ hive init ."), "hive init .");
  assert.equal(commandText("  npm test "), "npm test");
  assert.equal(commandText("$HOME/x"), "$HOME/x");
  assert.equal(commandText("hive status   # the fleet"), "hive status");
  // A # inside a word or a quote belongs to the command.
  assert.equal(commandText("open https://hivefleet.dev/docs#install"), "open https://hivefleet.dev/docs#install");
  assert.equal(commandText("gh issue list --jq '.[] | \"#\\(.number)\"'"), "gh issue list --jq '.[] | \"#\\(.number)\"'");
  // A program named beside a remark is still only a name.
  assert.equal(isCommand("hive   # the command line"), false);
  assert.equal(isCommand("hive status   # the fleet"), true);
});

test("signSplit keeps a command's last word with the copy sign", () => {
  assert.deepEqual(signSplit("hive land --project demo-app --branch hive/chat-a1b2c3"), { head: "hive land --project demo-app --branch ", tail: "hive/chat-a1b2c3" });
  assert.deepEqual(signSplit("hive status"), { head: "hive ", tail: "status" });
  assert.deepEqual(signSplit("./install.sh"), { head: "", tail: "./install.sh" });
  // A last word too long to keep whole wraps like the rest, and the sign follows it.
  const long = "curl -fsSL https://hivefleet.dev/install.sh";
  assert.deepEqual(signSplit(long), { head: long, tail: "" });
  // Nothing is lost either way.
  for (const t of ["hive status", long, "a  b", ""]) assert.equal(signSplit(t).head + signSplit(t).tail, t);
});

test("isCommand: a program with something after it", () => {
  for (const yes of [
    "hive init",
    "hive land --project demo-app --branch hive/chat-a1b2c3",
    "hive mcp call NAME TOOL",
    "hive-hand dial",
    "npm test",
    "$ npm test",
    "git switch main",
    "brew install anthropics/tap/ant",
    "CI=1 cargo test --workspace",
    "sh scripts/verify-check.sh",
    "./scripts/verify-check.sh",
    "./gradlew build",
    "curl -fsSL https://hivefleet.dev/install.sh | sh",
    "make test",
    "go test ./...",
    "open .",
    "export HIVE_HOME=/tmp/probe",
    "node --test 'src/**/*.test.mjs'",
    "cat notes.md",
    "bun install",
    "find . -name '*.rs'",
    // A program this file does not know, named by its options.
    "vitest run --coverage",
    "ruff check --fix",
    "ps -ax",
    "clang -std=c++17 main.cc",
  ])
    assert.equal(isCommand(yes), true, yes);
});

test("isCommand: not a name, a path, a flag, a value or a sentence", () => {
  for (const no of [
    "",
    "hive",
    "git",
    "ant",
    "src/components/settings/theme-row.tsx",
    "./src/lib/theme.ts",
    "--needs macos,xcode",
    "theme",
    "<html>",
    "text-muted-foreground",
    "$HIVE_ARTIFACTS",
    "HIVE_HOME=/tmp/x",
    "daemon.sweep",
    "job-20261030T042839Z-6380cd",
    "npm test\nnpm run build",
    "Theme row",
    "npm ERR! code ELIFECYCLE",
    "npm warn deprecated inflight",
    "make sure the tests pass",
    "make sure",
    "open it",
    "go back",
    "find them",
    "open the settings page again",
    // Class names and numbers start with a dash too.
    "absolute -top-2 -right-2",
    "flex -mt-1",
    "retry -1",
    "usage: hive [--home DIR]",
    "Error --verbose given",
  ])
    assert.equal(isCommand(no), false, no);
});

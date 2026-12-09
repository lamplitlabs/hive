// Copying a command: what goes on the clipboard, which block of code is typed
// into a terminal and where one command of it ends, and which short text set
// as code is a command at all. Pure, so it is tested without a browser.
//
// The console (web/hub/src/lib/copy.ts) and the docs website
// (web/site/src/lib/copy.ts) hold this file word for word; the site's
// copy.test.mjs fails when they differ. Change one, copy it to the other.

/** One line of a terminal block as the page shows it. */
export type Row =
  /** A command to run: `text` is shown and copied, `note` is the comment that followed it on its line. */
  | { kind: "command"; text: string; note: string }
  /** A comment on a line of its own: a caption for the commands under it. */
  | { kind: "note"; text: string }
  /** What the program answered, in a transcript. */
  | { kind: "output"; text: string };

export type Block =
  /** Commands, one row each; `copy` is all of them, one per line. */
  | { kind: "commands"; rows: Row[]; count: number; copy: string }
  /** A shell script that cannot be cut into commands by line: kept whole. */
  | { kind: "script"; copy: string }
  /** Any other code: a file, an answer, a sample. */
  | { kind: "code"; copy: string };

const SH = new Set(["sh", "bash", "zsh", "fish", "shell", "console", "terminal", "shell-session", "shellsession", "sh-session"]);
const POWERSHELL = new Set(["powershell", "pwsh", "ps1"]);
const PLAIN = new Set(["", "text", "txt", "plain", "plaintext"]);

/** Whether a fence language is one typed into a terminal. */
export function isShell(lang: string): boolean {
  const l = lang.trim().toLowerCase();
  return SH.has(l) || POWERSHELL.has(l);
}

/** What a terminal block calls itself, and the sign it puts before each command. */
export function terminalOf(lang: string): { name: string; prompt: string } {
  return POWERSHELL.has(lang.trim().toLowerCase()) ? { name: "PowerShell", prompt: ">" } : { name: "Terminal", prompt: "$" };
}

/** A line of a transcript that was typed: `$ hive status`. */
const PROMPT = /^\s*\$ +/;

/** The block as written, less its blank end: a line break at the end of a paste runs the last line before it was read. */
function written(text: string): string {
  return text.replace(/\r\n?/g, "\n").replace(/\s+$/, "");
}

type Heredoc = { tag: string; tabs: boolean };

/**
 * One line of shell: where its comment starts and what it leaves open for the
 * next line (a quote, a here-document, a backslash or an operator at its end).
 * `escape` is the character that takes the next one literally: a backslash, or
 * PowerShell's backtick.
 */
function scan(line: string, quote: string, escape: string): { code: string; note: string; quote: string; heredocs: Heredoc[]; goesOn: boolean } {
  let q = quote;
  let cut = -1;
  let escapedEnd = false;
  const heredocs: Heredoc[] = [];
  for (let i = 0; i < line.length; i++) {
    const c = line[i];
    if (q === "'") {
      if (c === "'") q = "";
      continue;
    }
    if (c === escape) {
      if (i === line.length - 1) escapedEnd = true;
      i++;
      continue;
    }
    if (q === '"') {
      if (c === '"') q = "";
      continue;
    }
    if (c === "'" || c === '"') {
      q = c;
      continue;
    }
    // A comment starts at a `#` that starts a word: not `${#name}`, not `page#part`.
    if (c === "#" && (i === 0 || /\s/.test(line[i - 1]))) {
      cut = i;
      break;
    }
    if (c === "<" && line[i + 1] === "<" && escape === "\\") {
      const m = /^<<(-?)\s*(?:'([^']+)'|"([^"]+)"|\\?([A-Za-z_][A-Za-z0-9_]*))/.exec(line.slice(i));
      if (m && line[i + 2] !== "<") {
        heredocs.push({ tag: m[2] ?? m[3] ?? m[4], tabs: m[1] === "-" });
        i += m[0].length - 1;
      } else {
        // `<<<` gives a word, not a document.
        while (line[i + 1] === "<") i++;
      }
    }
  }
  const code = cut < 0 ? line : line.slice(0, cut).replace(/\s+$/, "");
  const note = cut < 0 ? "" : line.slice(cut + 1).trim();
  return { code, note, quote: q, heredocs, goesOn: q !== "" || heredocs.length > 0 || escapedEnd || /(\|\||&&|\|)\s*$/.test(code) };
}

/** Words that open or close a compound command: a block with one is a script, read as a whole. */
const COMPOUND = new Set(["if", "then", "else", "elif", "fi", "for", "foreach", "while", "until", "do", "done", "case", "esac", "select", "function", "switch", "try", "begin", "end", "{", "}"]);

function compound(line: string): boolean {
  const first = line.trim().split(/\s+/)[0] ?? "";
  return COMPOUND.has(first) || /\(\)\s*(\{.*)?$/.test(line) || /\{\s*$/.test(line);
}

/**
 * The commands of a block typed into a terminal, one row each, or null when the
 * block is not a list of commands: a script file (`#!`), a compound command
 * (`if`, `for`, a function), or a quote that never closes.
 *
 * A command ends where its line ends, unless the line goes on: a backslash or
 * an operator at its end, an open quote, a here-document. A comment after a
 * command is its note and a comment line is a caption; neither is copied,
 * because zsh - the terminal of a Mac - does not know `#` on a typed line and
 * answers "command not found: #". A block whose first line starts with `$ ` is
 * a transcript: the lines behind a prompt were typed, the rest is the answer.
 */
export function terminalRows(text: string, lang = ""): Row[] | null {
  const lines = written(text).split("\n");
  const first = lines.find((l) => l.trim() !== "");
  if (first === undefined || /^\s*#!/.test(first)) return null;
  const escape = POWERSHELL.has(lang.trim().toLowerCase()) ? "`" : "\\";
  const transcript = PROMPT.test(first);
  const rows: Row[] = [];
  let open: { lines: string[]; notes: string[] } | null = null;
  let quote = "";
  let heredocs: Heredoc[] = [];
  let goesOn = false;
  const close = () => {
    if (open) rows.push({ kind: "command", text: open.lines.join("\n").replace(/\s+$/, ""), note: open.notes.join(" ") });
    open = null;
    quote = "";
    goesOn = false;
  };
  for (const raw of lines) {
    if (open && heredocs.length) {
      // The lines of a here-document are the program's input, kept as written.
      open.lines.push(raw);
      if ((heredocs[0].tabs ? raw.replace(/^\t+/, "") : raw) === heredocs[0].tag) heredocs.shift();
      if (!heredocs.length) close();
      continue;
    }
    if (open && goesOn) {
      const s = scan(raw, quote, escape);
      open.lines.push(s.note ? s.code : raw);
      if (s.note) open.notes.push(s.note);
      ({ quote, heredocs, goesOn } = s);
      if (!goesOn) close();
      continue;
    }
    if (raw.trim() === "") continue;
    if (transcript && !PROMPT.test(raw)) {
      const last = rows[rows.length - 1];
      if (last?.kind === "output") last.text += "\n" + raw;
      else rows.push({ kind: "output", text: raw });
      continue;
    }
    const line = transcript ? raw.replace(PROMPT, "") : raw.trim();
    if (line.startsWith("#")) {
      rows.push({ kind: "note", text: line.replace(/^#+\s*/, "") });
      continue;
    }
    if (compound(line)) return null;
    const s = scan(line, "", escape);
    open = { lines: [s.code], notes: s.note ? [s.note] : [] };
    ({ quote, heredocs, goesOn } = s);
    if (!goesOn) close();
  }
  // A quote or a here-document that never closed: not ours to cut.
  if (open) return null;
  return rows.some((r) => r.kind === "command") ? rows : null;
}

/**
 * What a code block is and what Copy takes from it. A block in a shell
 * language is commands (or a script, kept whole). A block in no language is
 * commands when it starts with a `$ ` prompt or when every line of it starts
 * like a command; a block marked `text` only with the prompt. The rest is code,
 * copied as written.
 */
export function readBlock(text: string, lang = ""): Block {
  const l = lang.trim().toLowerCase();
  const shell = isShell(l);
  if (shell || PLAIN.has(l)) {
    const rows = terminalRows(text, l);
    const commands = (rows ?? []).filter((r) => r.kind === "command");
    const first = written(text)
      .split("\n")
      .find((line) => line.trim() !== "");
    const sure = shell || PROMPT.test(first ?? "") || (l === "" && commands.every((c) => isCommand(c.text.split("\n")[0].replace(/\s*\\$/, ""))));
    if (rows && sure) return { kind: "commands", rows, count: commands.length, copy: commands.map((c) => c.text).join("\n") };
    if (shell) return { kind: "script", copy: written(text) };
  }
  return { kind: "code", copy: written(text) };
}

/** What Copy takes from a code block. */
export function blockCopy(text: string, lang = ""): string {
  return readBlock(text, lang).copy;
}

/**
 * The CLI writes a command and its note as `cmd  (note), or alt ...`; only the
 * command is worth copying.
 */
export function commandOnly(s: string): string {
  return s.trim().split(/\s{2,}/)[0] ?? "";
}

/**
 * A step the CLI wrote as `cmd  (note)`: the command, and the note without its
 * brackets. Only a note in brackets at the very end of the line is cut off:
 * two spaces inside a quoted path must never shorten an `rm -rf`.
 */
export function commandAndNote(line: string): { command: string; note: string } {
  const t = line.trim();
  const m = /^(.*\S)\s{2,}\(([^()]*)\)$/.exec(t);
  return m ? { command: m[1], note: m[2] } : { command: t, note: "" };
}

/**
 * What Copy takes from a command set inside a sentence: the command without a
 * prompt before it or a comment after it (`hive status  # the fleet`): zsh
 * would hand the comment's words to the program as arguments.
 */
export function commandText(text: string): string {
  const line = text.trim().replace(/^\$ +/, "");
  return /[\n\r]/.test(line) ? line : scan(line, "", "\\").code;
}

/** The longest last word that is kept on one line with the copy sign after it. */
const GLUED = 24;

/**
 * A command set inside a sentence ends with a small copy sign. So that the
 * sign never starts a line alone, the command's last word is kept on one line
 * with it: `head` wraps like any text, `tail` and the sign do not part. A last
 * word too long to keep whole (an address, a long path) is left to wrap, and
 * the sign follows it.
 */
export function signSplit(text: string): { head: string; tail: string } {
  const cut = text.lastIndexOf(" ") + 1;
  return text.length - cut <= GLUED ? { head: text.slice(0, cut), tail: text.slice(cut) } : { head: text, tail: "" };
}

/** Programs whose name is no English word: with anything after it, a text that starts with one is a command. */
const PROGRAMS = new Set([
  "hive",
  "hive-hand",
  "git",
  "gh",
  "npm",
  "npx",
  "pnpm",
  "yarn",
  "cargo",
  "rustup",
  "python",
  "python3",
  "pip",
  "pip3",
  "pytest",
  "poetry",
  "docker",
  "kubectl",
  "terraform",
  "aws",
  "gcloud",
  "brew",
  "apt-get",
  "curl",
  "wget",
  "ssh",
  "scp",
  "rsync",
  "bash",
  "zsh",
  "sudo",
  "cd",
  "ls",
  "mkdir",
  "chmod",
  "grep",
  "sed",
  "awk",
  "jq",
  "lsof",
  "xattr",
  "launchctl",
  "systemctl",
  "tailscale",
  "xcodebuild",
  "xcrun",
  "adb",
  "flutter",
  "gradle",
  "mvn",
  "dotnet",
  "tsc",
  "eslint",
  "psql",
  "sqlite3",
  "wsl",
]);

/** Programs whose name is also a word of a sentence ("make sure the tests pass"): a command only when what follows reads like one. */
const WORD_PROGRAMS = new Set([
  "go",
  "make",
  "open",
  "source",
  "export",
  "env",
  "cat",
  "cp",
  "mv",
  "rm",
  "node",
  "deno",
  "bun",
  "uv",
  "az",
  "apt",
  "tar",
  "sh",
  "swift",
  "ant",
  "echo",
  "touch",
  "find",
  "kill",
  "head",
  "tail",
  "which",
  "diff",
  "code",
  "ruby",
  "java",
  "rails",
  "ping",
]);

/** What follows such a word in a sentence, never in a command: "make sure", "open it", "go back". */
const SENTENCE = new Set(["a", "all", "an", "and", "any", "back", "for", "in", "is", "it", "my", "not", "of", "on", "or", "sure", "that", "the", "them", "this", "to", "up", "was", "your"]);

/** A word that could name a program: lowercase, no punctuation but `.`, `_`, `+` and `-`. */
const PROGRAM_LIKE = /^[a-z][a-z0-9._+-]{1,30}$/;

/** An option: `-v`, `-rn`, `--no-color`, `--jobs=4`. Not a number (`-1`), not a class name (`-mt-1`). */
const OPTION = /^(--[a-z][\w-]*|-[A-Za-z]{1,4})(=\S*)?$/;

/** A word only a command has: a path, an option, an address, a value, a pipe. */
const ARGUMENT = /[-./=$~"'|<>&:\d]/;

/**
 * Whether a short text set as code is a command someone runs (`hive init .`,
 * `npm test`, `CI=1 cargo test`, `./install.sh`, `pytest -q`), so that it gets
 * a way to copy it. A name alone, a path, a flag, a setting, a value and a
 * sentence do not.
 */
export function isCommand(text: string): boolean {
  const t = commandText(text);
  if (!t || t.length > 400 || /[\n\r]/.test(t)) return false;
  const words = t.split(/\s+/);
  // `NAME=value` words before the program set its environment.
  let at = 0;
  while (at < words.length - 1 && /^[A-Za-z_][A-Za-z0-9_]*=/.test(words[at])) at++;
  const program = words[at];
  const rest = words.slice(at + 1);
  // A script run by its path: `./scripts/check.sh`, `./gradlew build`.
  if (/^(\.{1,2}|~)\/\S/.test(program)) return rest.length > 0 || /\.(sh|bash|zsh|py|mjs|js|rb|pl)$/.test(program);
  if (!rest.length) return false;
  // What npm prints starts with its name too: `npm error code ELIFECYCLE`.
  if (PROGRAMS.has(program)) return !(program === "npm" && /^(err!|error|warn|notice)$/i.test(rest[0]));
  if (WORD_PROGRAMS.has(program)) return rest.some((w) => ARGUMENT.test(w)) || (rest.length <= 2 && !SENTENCE.has(rest[0].toLowerCase()));
  // Any other program, when an option says it is one: `vitest run --coverage`, `tail -f log`.
  return PROGRAM_LIKE.test(program) && rest.some((w) => OPTION.test(w));
}

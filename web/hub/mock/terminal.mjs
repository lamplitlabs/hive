// The shared terminal of a session, as the mock plays it. The hub keeps one
// real shell per session that the owner and the agent both type in; here it
// is scripted, so the Shell view, the keyboard bar and a step that waits for
// the owner can be driven offline:
//
// - the "Publish 0.4.2 of demo-lib" session (STEP_SESSION) has a shell open
//   from the start. It replays what the agent ran and stops at npm's
//   "Enter OTP: " prompt, with npm in front. What is typed is echoed; Enter
//   after at least one digit publishes, puts the prompt back in front and
//   tells the server the program ended (the step card goes: its `until` is
//   "program"). The agent then types the next command by itself.
// - every other session has no shell until one is opened, and that one
//   echoes each line back after a "$ " prompt. `sudo ...` asks for a
//   password without showing it, `exit` (or Ctrl+D) ends the shell.
//
// The routes and the events are the hub's: GET terminal, POST terminal/open,
// /input, /resize, /close, and the stream's `state`, `out` and `closed`.

export const STEP_SESSION = "chat-20261018T110000-70617a";

// What the stream keeps of a shell's output: older bytes are dropped, and a
// reader that asks for them gets what is left with `reset: true`.
export const KEPT_BYTES = 256 * 1024;

const PROMPT = "$ ";
const OTP = "Enter OTP: ";
const GREEN = "\x1b[32m";
const DIM = "\x1b[2m";
const OFF = "\x1b[0m";

// What the agent ran before it needed the owner, as a terminal prints it.
export const STEP_SCRIPT = [
  PROMPT + "npm test",
  "",
  DIM + "> demo-lib@0.4.2 test" + OFF,
  DIM + "> vitest run" + OFF,
  "",
  " Test Files  " + GREEN + "31 passed" + OFF + " (31)",
  "      Tests  " + GREEN + "212 passed" + OFF + " (212)",
  "",
  PROMPT + "npm run build",
  "",
  DIM + "> demo-lib@0.4.2 build" + OFF,
  DIM + "> tsup" + OFF,
  "",
  "dist/ written: 48 files, 212 kB",
  "",
  PROMPT + "npm publish",
  "npm notice demo-lib@0.4.2",
  "npm notice total files: 48",
  "npm notice Publishing to https://registry.npmjs.org/ with tag latest",
  "This operation requires a one-time password.",
  OTP,
].join("\r\n");

const REMOTE_WHY = "The shared terminal is typed in on the Mac that runs Hive. This is the team's address, so there is no shell to show here.";
const REMOTE_FIX = "Open the console on that Mac, at http://127.0.0.1:8765.";

const refuse = (status, error, why, fix) => ({ status, body: { error, why, fix } });
const size = (v) => Number.isInteger(v) && v >= 2 && v <= 1000;
// Arrow keys and the like arrive as escape sequences; the scripted shells read lines only.
const plain = (text) => text.replace(/\x1b\[[0-9;?]*[ -/]*[@-~]|\x1bO.|\x1b./g, "");

// `remote`: the console is the team's address, where no shell is shown.
// `ended(id)`: the program in front of a session's shell ended.
// `pace`: milliseconds between the agent's own keystrokes after the publish (0 = none of them).
export function createTerminalMock({ remote = false, ended = () => {}, pace = 500 } = {}) {
  const shells = new Map();

  function shellOf(id) {
    let sh = shells.get(id);
    if (!sh) {
      sh = { id, open: false, cols: 0, rows: 0, front: "", hidden: false, typing: "", buf: Buffer.alloc(0), base: 0, line: "", held: null, readers: new Set(), timers: [] };
      shells.set(id, sh);
      if (id === STEP_SESSION && !remote) start(sh, 100, 30);
    }
    return sh;
  }

  const end = (sh) => sh.base + sh.buf.length;
  const stateOf = (sh) => ({ open: sh.open, cols: sh.cols, rows: sh.rows, front: sh.front, hidden: sh.hidden, typing: sh.typing, at: end(sh) });
  const info = (sh) => ({ terminal: { available: true, open: sh.open, why: "", cols: sh.cols, rows: sh.rows } });
  const tell = (sh, event, data) => {
    for (const write of sh.readers) write(event, data);
  };
  const said = (sh) => {
    flush(sh);
    tell(sh, "state", stateOf(sh));
  };

  // Bytes the shell printed: kept for the next reader, sent to the ones
  // connected. While a batch of keys is read (`held`), what they print is
  // gathered and sent as one event, in order with the states around it.
  function print(sh, text, reset = false) {
    if (sh.held !== null && !reset) {
      sh.held += text;
      return;
    }
    const bytes = Buffer.from(text, "utf8");
    const at = end(sh);
    sh.buf = Buffer.concat([sh.buf, bytes]);
    if (sh.buf.length > KEPT_BYTES) {
      const cut = sh.buf.length - KEPT_BYTES;
      sh.buf = sh.buf.subarray(cut);
      sh.base += cut;
    }
    tell(sh, "out", { at, data: bytes.toString("base64"), ...(reset ? { reset: true } : {}) });
  }

  function flush(sh) {
    const text = sh.held;
    if (!text) return;
    sh.held = null;
    print(sh, text);
    sh.held = "";
  }

  // A new shell carries on at the offsets of the one before it: what that
  // one printed stays above, so a reader clears nothing.
  function start(sh, cols, rows) {
    Object.assign(sh, { open: true, cols, rows, front: "", hidden: false, typing: "", line: "" });
    if (sh.id === STEP_SESSION && !sh.published) {
      sh.front = "npm";
      said(sh);
      return print(sh, STEP_SCRIPT);
    }
    said(sh);
    print(sh, PROMPT);
  }

  function stop(sh, exit) {
    for (const t of sh.timers.splice(0)) clearTimeout(t);
    const hadFront = sh.front !== "";
    Object.assign(sh, { open: false, front: "", hidden: false, typing: "", line: "" });
    said(sh);
    tell(sh, "closed", { exit });
    if (hadFront) ended(sh.id);
  }

  // The program in front ended: the prompt is back, and whoever waited on it is told.
  function back(sh, text) {
    Object.assign(sh, { front: "", hidden: false, line: "" });
    print(sh, text + PROMPT);
    said(sh);
    ended(sh.id);
  }

  // After the publish the agent carries on in the same shell, by itself.
  function agentCarriesOn(sh) {
    if (!pace) return;
    const later = (ms, fn) => {
      const t = setTimeout(() => sh.open && fn(), ms);
      t.unref?.();
      sh.timers.push(t);
    };
    later(pace, () => {
      sh.typing = "agent";
      said(sh);
      print(sh, "npm view demo-lib version\r\n");
    });
    later(pace * 3, () => {
      print(sh, "0.4.2\r\n" + PROMPT);
      sh.typing = "";
      said(sh);
    });
  }

  function enter(sh) {
    const line = sh.line;
    sh.line = "";
    if (sh.front === "npm") {
      if (!/\d/.test(line)) return print(sh, "\r\n" + OTP);
      sh.published = true;
      back(sh, "\r\n+ demo-lib@0.4.2\r\n");
      return agentCarriesOn(sh);
    }
    if (sh.front) return back(sh, "\r\n");
    const words = line.trim();
    if (words === "exit") {
      print(sh, "\r\n");
      return stop(sh, 0);
    }
    if (words.startsWith("sudo ")) {
      Object.assign(sh, { front: "sudo", hidden: true });
      print(sh, "\r\nPassword:");
      return said(sh);
    }
    print(sh, "\r\n" + (words ? words + "\r\n" : "") + PROMPT);
  }

  function type(sh, text) {
    sh.held = "";
    try {
      keys(sh, text);
    } finally {
      flush(sh);
      sh.held = null;
    }
  }

  function keys(sh, text) {
    for (const ch of plain(text)) {
      if (!sh.open) return;
      if (ch === "\r" || ch === "\n") enter(sh);
      else if (ch === "\x03") {
        // Ctrl+C: the program in front stops; at the prompt the line is dropped.
        if (sh.front) back(sh, "^C\r\n");
        else {
          sh.line = "";
          print(sh, "^C\r\n" + PROMPT);
        }
      } else if (ch === "\x04") {
        if (!sh.front && !sh.line) {
          print(sh, "\r\n");
          stop(sh, 0);
        }
      } else if (ch === "\x7f" || ch === "\b") {
        if (!sh.line) continue;
        sh.line = sh.line.slice(0, -1);
        if (!sh.hidden) print(sh, "\b \b");
      } else if (ch >= " " || ch === "\t") {
        sh.line += ch;
        if (!sh.hidden) print(sh, ch);
      }
    }
  }

  const away = () => refuse(403, "The shared terminal is on the Mac that runs Hive", REMOTE_WHY, REMOTE_FIX);
  const noShell = () => refuse(409, "No shell is open", "This session has no shell running right now.", "Open a shell first, then type.");

  return {
    /** Whether a shell runs in this session (`live.terminal`). */
    isOpen: (id) => !remote && shellOf(id).open,
    get(id, { archived = false } = {}) {
      if (remote) return { status: 200, body: { terminal: { available: false, open: false, why: REMOTE_WHY, cols: 0, rows: 0 } } };
      if (archived) return { status: 200, body: { terminal: { available: false, open: false, why: "This session is archived, so it has no shell. Bring it back to open one.", cols: 0, rows: 0 } } };
      return { status: 200, body: info(shellOf(id)) };
    },
    open(id, body) {
      if (remote) return away();
      if (!size(body?.cols) || !size(body?.rows)) return refuse(400, "Invalid size", "cols and rows are whole numbers from 2 to 1000.", 'Send {"cols":100,"rows":30}.');
      const sh = shellOf(id);
      if (!sh.open) start(sh, body.cols, body.rows);
      return { status: 200, body: info(sh) };
    },
    input(id, body) {
      if (remote) return away();
      const data = typeof body?.data === "string" ? body.data : "";
      if (!data || !/^[A-Za-z0-9+/]+={0,2}$/.test(data)) return refuse(400, "Invalid data", "data is the bytes typed, in base64.", 'Send {"data":"bHMK"}.');
      const sh = shellOf(id);
      if (!sh.open) return noShell();
      type(sh, Buffer.from(data, "base64").toString("utf8"));
      return { status: 200, body: { ok: true } };
    },
    resize(id, body) {
      if (remote) return away();
      if (!size(body?.cols) || !size(body?.rows)) return refuse(400, "Invalid size", "cols and rows are whole numbers from 2 to 1000.", 'Send {"cols":100,"rows":30}.');
      const sh = shellOf(id);
      if (!sh.open) return noShell();
      if (sh.cols !== body.cols || sh.rows !== body.rows) {
        Object.assign(sh, { cols: body.cols, rows: body.rows });
        said(sh);
      }
      return { status: 200, body: { ok: true } };
    },
    close(id) {
      if (remote) return away();
      const sh = shellOf(id);
      if (sh.open) stop(sh, null);
      return { status: 200, body: info(sh) };
    },
    /**
     * A reader of the stream: `write(event, data)` gets the state, then what
     * is kept from `since` on (all of it with `reset` when `since` is older
     * than what is kept), then every event as it happens. Returns the
     * function that ends the reading, or null where there is no shell to read.
     */
    attach(id, since, write) {
      if (remote) return null;
      const sh = shellOf(id);
      write("state", stateOf(sh));
      const known = Number.isInteger(since) && since >= 0;
      const from = known && since >= sh.base && since <= end(sh) ? since : sh.base;
      const lost = known && since < sh.base;
      if (from < end(sh) || lost) write("out", { at: from, data: sh.buf.subarray(from - sh.base).toString("base64"), ...(lost ? { reset: true } : {}) });
      sh.readers.add(write);
      return () => sh.readers.delete(write);
    },
    refusal: away,
  };
}

// What the transcript keeps of a step the owner was asked to do (role
// `note`, `extra.step`): asked, then how it ended.
export function stepWords(state, step, reason = "") {
  if (state === "done") return "You did it: " + step;
  if (state === "cant") return "You could not do it: " + step + (reason ? " (" + reason + ")" : "");
  if (state === "program") return "The program ended, so the agent carried on: " + step;
  return "Your step: " + step;
}

// The plan with the owner's step ticked and the next one begun, the way the
// hub writes a new plan step once the owner's is done.
export function planAfterStep(content, step) {
  const lines = String(content).split("\n");
  const at = lines.findIndex((l) => /^- \[[ ~]\] \(owner\) /.test(l) && l.replace(/^- \[[ ~]\] \(owner\) /, "") === step);
  if (at < 0) return null;
  lines[at] = "- [x] (owner) " + step;
  const next = lines.findIndex((l, i) => i > at && l.startsWith("- [ ] "));
  if (next >= 0) lines[next] = "- [~] " + lines[next].slice(6);
  const items = lines.filter((l) => /^- \[.\] /.test(l));
  const done = items.filter((l) => l.startsWith("- [x] ")).length;
  lines[0] = "plan: " + done + "/" + items.length + " done";
  return lines.join("\n");
}

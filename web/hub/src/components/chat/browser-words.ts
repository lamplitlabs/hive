// What a step of kind `browser` says: the agent used the session's shared
// browser (`open http://localhost:3000/`, `click e12`, `type e6 "a@b.c"`,
// `read`, `screenshot after.png`, `key Enter`). Like a computer step it
// carries its own result, so no observation follows it. Pure: no React and
// no "@/" imports, so browser-words.test.mjs drives it under node --test;
// activity.tsx, work-steps.ts and the Runs page draw from it.

export interface BrowserStepView {
  /** "Opened a page"; "Could not open a page" when it was refused or failed. */
  label: string;
  /** The action as the agent wrote it: `click e12`. */
  request: string;
  /** What came back: the page's address and title, then what is on it or what changed. */
  result: string;
  /** A screenshot's picture, a file name in the session's artifacts; "" otherwise. */
  image: string;
  /** The action was not done: refused or failed. */
  bad: boolean;
  /** For a line in plain words: where a page was opened ("localhost:5173/help"); "" otherwise. */
  subject: string;
}

const DID: Record<string, string> = {
  open: "Opened a page",
  goto: "Opened a page",
  navigate: "Opened a page",
  read: "Read the page",
  outline: "Read the page",
  click: "Clicked on the page",
  hover: "Pointed at something on the page",
  type: "Typed on the page",
  fill: "Typed on the page",
  key: "Pressed a key on the page",
  press: "Pressed a key on the page",
  select: "Chose from a list on the page",
  scroll: "Scrolled the page",
  wait: "Waited for the page",
  screenshot: "Took a picture of the page",
  console: "Read what the page reported",
  eval: "Ran a script on the page",
  tabs: "Looked at the open pages",
  tab: "Changed to another page",
  dialog: "Answered the page's question",
  resize: "Changed the size of the page",
  back: "Went back a page",
  forward: "Went forward a page",
  reload: "Loaded the page again",
  close: "Closed the browser",
};
const TRIED: Record<string, string> = {
  open: "Could not open a page",
  goto: "Could not open a page",
  navigate: "Could not open a page",
  read: "Could not read the page",
  outline: "Could not read the page",
  click: "Could not click on the page",
  hover: "Could not point at something on the page",
  type: "Could not type on the page",
  fill: "Could not type on the page",
  key: "Could not press a key on the page",
  press: "Could not press a key on the page",
  select: "Could not choose from a list on the page",
  scroll: "Could not scroll the page",
  wait: "The page did not get there in time",
  screenshot: "Could not take a picture of the page",
  console: "Could not read what the page reported",
  eval: "Could not run a script on the page",
  tabs: "Could not look at the open pages",
  tab: "Could not change to another page",
  dialog: "Could not answer the page's question",
  resize: "Could not change the size of the page",
  back: "Could not go back a page",
  forward: "Could not go forward a page",
  reload: "Could not load the page again",
  close: "Could not close the browser",
};

/** "localhost:5173/help" - an address without its scheme, its query and a closing slash; cut when long. */
export function addressWords(url: string, max = 64): string {
  let t = (url || "").trim();
  try {
    const u = new URL(t);
    if (/^https?:$/.test(u.protocol)) t = u.host + u.pathname;
  } catch {
    t = t.replace(/^https?:\/\//i, "").split(/[?#]/)[0];
  }
  t = t.replace(/\/+$/, "");
  return t.length > max ? t.slice(0, max - 1) + "…" : t;
}

/** What a step of kind `browser` shows. */
export function browserStep(s: { command?: string; content?: string; image?: string | null; exit_code?: number | null }): BrowserStepView {
  const request = (s.command || "").trim();
  const result = (s.content || "").trim();
  const code = s.exit_code;
  const bad = (typeof code === "number" && code !== 0) || /^(refused|denied|not allowed)\b/i.test(result);
  const action = (/^[a-z_]+/i.exec(request)?.[0] ?? "").toLowerCase();
  const rest = request.slice(action.length).trim();
  const opens = action === "open" || action === "goto" || action === "navigate";
  return {
    label: (bad ? TRIED[action] : DID[action]) ?? (bad ? "Could not use the browser" : "Used the browser"),
    request: request || result.split("\n")[0] || "",
    result,
    image: typeof s.image === "string" ? s.image.trim() : "",
    bad,
    subject: opens && rest ? addressWords(rest.split(/\s+/)[0]) : "",
  };
}

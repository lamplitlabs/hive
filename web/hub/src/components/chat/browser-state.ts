// What the Browser tab says when its frame stays empty, kept apart from the
// component so node --test can check it (browser-state.test.mjs). No imports.
//
// The tab frames a page served on this machine (the agent's dev server). Two
// things leave that frame an empty white box with no word from the browser:
//
// - Nothing answers at the address (the server stopped, or was never
//   started). WebKit - Hive.app's web view, and the engine Safari is built
//   on - draws nothing and fires no load or error event (measured in a
//   WKWebView), so the only sign is that the load never comes. Chromium
//   does fire the load event for such a frame, so there the tab cannot tell
//   and says nothing (measured in headless Chromium, where the frame was
//   blank as well).
// - A Hive.app from before it framed local pages cancelled the frame's
//   navigation outright (apps/macos, LinkPolicy.allowsFrame). The page gets
//   no event for that either.
//
// So the tab waits a moment for the load and then says which of the two it
// is. The words for a silent address stay true of a page that is only slow
// to build: they say "yet", and they go away when the page arrives.

/** How long the frame may stay silent before the tab says so. */
export const SILENT_AFTER_MS = 5000;

/** Where the console is shown: a browser, Hive.app, or a Hive.app from before it framed local pages. */
export type FrameHost = "browser" | "app" | "old-app";

/**
 * Reads the host from the message handlers Hive.app gives the console's
 * page (`window.webkit.messageHandlers`; a browser has none). `hiveFrames`
 * is there in an app that lets a local page into a frame; `hiveNotify`
 * alone is an app from before that.
 */
export function frameHost(handlers: unknown): FrameHost {
  if (!handlers || typeof handlers !== "object") return "browser";
  const h = handlers as Record<string, unknown>;
  if (h.hiveFrames) return "app";
  return h.hiveNotify ? "old-app" : "browser";
}

export type FrameNotice = "none" | "old-app" | "silent";

/**
 * What the tab says over an empty frame. `loaded`: the frame's load event
 * came. `silent`: SILENT_AFTER_MS passed without it. An old app is named at
 * once, since its frame can never load; a page that did load says nothing.
 */
export function frameNotice(o: {
  host: FrameHost;
  src: string;
  loaded: boolean;
  silent: boolean;
}): FrameNotice {
  if (!o.src || o.loaded) return "none";
  if (o.host === "old-app") return "old-app";
  return o.silent ? "silent" : "none";
}

/** "localhost:3000" of "http://localhost:3000/settings": the part that names the server. */
export function frameServer(src: string): string {
  try {
    return new URL(src).host || src;
  } catch {
    return src;
  }
}

/**
 * Whether the console is open on another machine than the one the frame's
 * address names: the address is a loopback one (`localhost`, `127.0.0.1`, a
 * `*.localhost` name) and the console's own is not, so "localhost" there is
 * the device the page is read on, not the machine Hive runs on.
 */
export function elsewhere(consoleUrl: string, src: string): boolean {
  const loopback = (url: string): boolean | null => {
    try {
      const h = new URL(url).hostname.toLowerCase();
      return h === "localhost" || h === "127.0.0.1" || h === "[::1]" || h.endsWith(".localhost");
    } catch {
      return null;
    }
  };
  return loopback(src) === true && loopback(consoleUrl) === false;
}

/**
 * The notice's words: a line that says what is so, and one that says what to
 * do. `far`: the console is open on another machine (elsewhere()).
 */
export function frameWords(
  notice: FrameNotice,
  src: string,
  far = false,
): { title: string; body: string } | null {
  if (notice === "silent" && far)
    return {
      title: "Nothing answers at " + frameServer(src) + " on this device.",
      body: "The agent's dev server runs on the machine Hive runs on, and this console is open on another one, where that address is this device. Open the session on that machine to see the page.",
    };
  if (notice === "silent")
    return {
      title: "Nothing has answered at " + frameServer(src) + " yet.",
      body: "If the agent's dev server has stopped, ask the agent to start it again, then press Reload. A page that is slow to build shows here when it is ready.",
    };
  if (notice === "old-app")
    return {
      title: "This Hive.app cannot show a page here.",
      body: "It is older than the console and blocks pages inside it. Update Hive.app, or open the page beside the console with the arrow button above.",
    };
  return null;
}

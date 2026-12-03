import assert from "node:assert/strict";
import { test } from "node:test";
import { SILENT_AFTER_MS, elsewhere, frameHost, frameNotice, frameServer, frameWords } from "./browser-state.ts";

test("the host is read from the handlers Hive.app gives the page", () => {
  // A browser has no window.webkit at all, or one without Hive's handlers.
  assert.equal(frameHost(undefined), "browser");
  assert.equal(frameHost(null), "browser");
  assert.equal(frameHost({}), "browser");
  assert.equal(frameHost("hiveFrames"), "browser");
  // Hive.app from before it framed local pages: the notifier and nothing else.
  assert.equal(frameHost({ hiveNotify: {} }), "old-app");
  // Hive.app that frames them.
  assert.equal(frameHost({ hiveNotify: {}, hiveFrames: {} }), "app");
  assert.equal(frameHost({ hiveFrames: {} }), "app");
});

test("a frame that loaded, or has no address, says nothing", () => {
  for (const host of ["browser", "app", "old-app"]) {
    assert.equal(frameNotice({ host, src: "http://localhost:3000/", loaded: true, silent: true }), "none", host);
    assert.equal(frameNotice({ host, src: "", loaded: false, silent: true }), "none", host);
  }
});

test("an old app is named at once; a silent address only after the wait", () => {
  const src = "http://localhost:3000/";
  // The old app cancels the frame, so there is nothing to wait for.
  assert.equal(frameNotice({ host: "old-app", src, loaded: false, silent: false }), "old-app");
  assert.equal(frameNotice({ host: "old-app", src, loaded: false, silent: true }), "old-app");
  // Elsewhere the page gets its moment first.
  for (const host of ["browser", "app"]) {
    assert.equal(frameNotice({ host, src, loaded: false, silent: false }), "none", host);
    assert.equal(frameNotice({ host, src, loaded: false, silent: true }), "silent", host);
  }
  assert.ok(SILENT_AFTER_MS >= 3000, "a local page that is building gets a few seconds before the tab speaks");
});

test("the words name the server and what to do, and promise nothing about a slow page", () => {
  assert.equal(frameServer("http://localhost:3941/chat/?id=1"), "localhost:3941");
  assert.equal(frameServer("http://app.localhost:8080"), "app.localhost:8080");
  assert.equal(frameServer("not a url"), "not a url");

  const silent = frameWords("silent", "http://localhost:3941/chat/");
  assert.equal(silent.title, "Nothing has answered at localhost:3941 yet.");
  assert.match(silent.body, /dev server has stopped/);
  assert.match(silent.body, /press Reload/);
  assert.match(silent.body, /slow to build/);

  const old = frameWords("old-app", "http://localhost:3941/");
  assert.equal(old.title, "This Hive.app cannot show a page here.");
  assert.match(old.body, /Update Hive\.app/);
  assert.match(old.body, /beside the console/);

  assert.equal(frameWords("none", "http://localhost:3941/"), null);
});

test("a console open on another machine is told the address is its own device, not to restart a server", () => {
  // The console on this machine, under each local spelling: not elsewhere.
  for (const consoleUrl of ["http://127.0.0.1:8765", "http://localhost:8765", "http://hive.localhost:8765"])
    assert.equal(elsewhere(consoleUrl, "http://localhost:3000/"), false, consoleUrl);
  // The console under the team's address, or a machine's name on the network.
  for (const consoleUrl of ["https://hive.example.test", "http://192.168.1.20:8765", "http://studio.local:8765"])
    assert.equal(elsewhere(consoleUrl, "http://localhost:3000/"), true, consoleUrl);
  assert.equal(elsewhere("https://hive.example.test", "http://127.0.0.1:5173/x"), true);
  assert.equal(elsewhere("https://hive.example.test", "http://app.localhost:8080/"), true);
  // An address that names a machine is the same machine from anywhere.
  assert.equal(elsewhere("https://hive.example.test", "http://studio.local:3000/"), false);
  // Nothing to read: say nothing about where.
  assert.equal(elsewhere("", "http://localhost:3000/"), false);
  assert.equal(elsewhere("https://hive.example.test", ""), false);

  const far = frameWords("silent", "http://localhost:3941/chat/", true);
  assert.equal(far.title, "Nothing answers at localhost:3941 on this device.");
  assert.match(far.body, /machine Hive runs on/);
  assert.doesNotMatch(far.body, /start it again/, "the server is not known to have stopped");
  // Only the silent notice has a far form; an old app is an old app anywhere.
  assert.equal(frameWords("old-app", "http://localhost:3941/", true).title, "This Hive.app cannot show a page here.");
});

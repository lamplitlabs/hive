import assert from "node:assert/strict";
import { test } from "node:test";
import { addressWords, browserStep } from "./browser-words.ts";

test("a browser step shows the action as the request and what came back as the result", () => {
  assert.deepEqual(browserStep({ command: "click e5", content: 'Clicked button "Search" [e5].', exit_code: 0 }), {
    label: "Clicked on the page",
    request: "click e5",
    result: 'Clicked button "Search" [e5].',
    image: "",
    bad: false,
    subject: "",
  });
  // A page that was opened is named by where it is, without the scheme.
  const open = browserStep({ command: "open http://localhost:5173/help?tab=2", content: "http://localhost:5173/help?tab=2\nHelp - Demo shop", exit_code: 0 });
  assert.equal(open.label, "Opened a page");
  assert.equal(open.subject, "localhost:5173/help");
  assert.equal(open.request, "open http://localhost:5173/help?tab=2");
});

test("every action of the browser tool is said in plain words", () => {
  const said = (command) => browserStep({ command, content: "ok", exit_code: 0 }).label;
  assert.equal(said("open http://localhost:3000/"), "Opened a page");
  assert.equal(said("read"), "Read the page");
  assert.equal(said("click e12"), "Clicked on the page");
  assert.equal(said('type e6 "a@b.c"'), "Typed on the page");
  assert.equal(said("key Enter"), "Pressed a key on the page");
  assert.equal(said("select e4 Newest"), "Chose from a list on the page");
  assert.equal(said("scroll down"), "Scrolled the page");
  assert.equal(said("wait text Saved"), "Waited for the page");
  assert.equal(said("screenshot after-settings.png"), "Took a picture of the page");
  assert.equal(said("console"), "Read what the page reported");
  assert.equal(said("eval document.title"), "Ran a script on the page");
  assert.equal(said("tabs"), "Looked at the open pages");
  assert.equal(said("dialog accept"), "Answered the page's question");
  assert.equal(said("resize 390 844"), "Changed the size of the page");
  assert.equal(said("back"), "Went back a page");
  assert.equal(said("reload"), "Loaded the page again");
  assert.equal(said("close"), "Closed the browser");
  // An action this console does not know yet still reads as the browser's.
  assert.equal(said("zoom 2"), "Used the browser");
  assert.equal(said(""), "Used the browser");
  // The action's name is read whatever its case.
  assert.equal(said("CLICK e3"), "Clicked on the page");
});

test("an action that was refused or failed says so", () => {
  const refused = browserStep({ command: "open https://example.com/", content: "refused: example.com is not a page on this machine", exit_code: 1 });
  assert.equal(refused.bad, true);
  assert.equal(refused.label, "Could not open a page");
  assert.equal(refused.subject, "example.com");
  assert.equal(refused.result, "refused: example.com is not a page on this machine");
  // The words alone say it, when the hub sends no code.
  assert.equal(browserStep({ command: "click e9", content: "Denied by the owner.", exit_code: null }).bad, true);
  assert.equal(browserStep({ command: "click e9", content: "not allowed: the browser is off", exit_code: null }).label, "Could not click on the page");
  assert.equal(browserStep({ command: "zoom 2", content: "", exit_code: 2 }).label, "Could not use the browser");
  // A page that says "refused" is not a refusal of the step.
  assert.equal(browserStep({ command: "read", content: 'http://localhost:3000/\nOrders\n\ntext "Refused: card declined"', exit_code: 0 }).bad, false);
});

test("a screenshot carries its picture, and a step without a request shows its first line", () => {
  const shot = browserStep({ command: "screenshot search-desk-lamp.png", content: "Saved search-desk-lamp.png (1280x800).", exit_code: 0, image: " search-desk-lamp.png " });
  assert.equal(shot.image, "search-desk-lamp.png");
  assert.equal(shot.label, "Took a picture of the page");
  assert.equal(browserStep({ command: "read", content: "x", image: null }).image, "");
  assert.equal(browserStep({ content: "http://localhost:3000/\nOrders" }).request, "http://localhost:3000/");
  assert.deepEqual(browserStep({}), { label: "Used the browser", request: "", result: "", image: "", bad: false, subject: "" });
});

test("an address is said without its scheme, its query and a closing slash", () => {
  assert.equal(addressWords("http://localhost:5173/"), "localhost:5173");
  assert.equal(addressWords("https://app.example.com/orders/?page=2#top"), "app.example.com/orders");
  // What is not an address yet (typed without a scheme) is cleaned the same way.
  assert.equal(addressWords("localhost:3000/settings/"), "localhost:3000/settings");
  assert.equal(addressWords(""), "");
  // A long one is cut.
  const long = addressWords("http://localhost:3000/" + "a".repeat(100));
  assert.equal(long.length, 64);
  assert.ok(long.endsWith("…"));
});

import assert from "node:assert/strict";
import { test } from "node:test";
import { LOCAL_ONLY, alwaysLabel, appInSummary, approvalHeading, canAnswerHere, computerStep, imageCaption, isComputerApproval, markPosition, mustAskNote, parseAlways } from "./computer-words.ts";

test("a computer step shows its command as the request and its content as the result", () => {
  assert.deepEqual(computerStep({ command: "click left 412,233 · Safari", content: "clicked left at 412,233 in Safari", exit_code: 0 }), {
    label: "Clicked",
    request: "click left 412,233 · Safari",
    result: "clicked left at 412,233 in Safari",
    image: "",
    bad: false,
  });
  // A screenshot names its picture; no other step does.
  assert.equal(computerStep({ command: "screenshot", content: "screenshot 1280x800 of Safari; saved as shot-0003.jpg", image: "shot-0003.jpg" }).image, "shot-0003.jpg");
  assert.equal(computerStep({ command: "screenshot", content: "x", image: null }).image, "");
  // Without a command the first line of the result stands in.
  assert.equal(computerStep({ command: "", content: "Safari is in front\nmore" }).request, "Safari is in front");
  assert.deepEqual(computerStep({}), { label: "Used the computer", request: "", result: "", image: "", bad: false });
});

test("a computer step says what the agent did in plain words", () => {
  const label = (command, exit_code = 0) => computerStep({ command, content: "x", exit_code }).label;
  assert.equal(label("screenshot"), "Took a screenshot");
  assert.equal(label("click left 412,233 · Safari"), "Clicked");
  assert.equal(label("scroll 5 down 412,233 · Safari"), "Scrolled");
  assert.equal(label("type 18 characters · Safari"), "Typed");
  assert.equal(label("key cmd+l · Safari"), "Pressed a key");
  assert.equal(label("focus · Safari"), "Brought an app to the front");
  assert.equal(label("drag 1,2 3,4 · Safari"), "Used the computer");
  assert.equal(label("click left 640,12 · Safari", 1), "Could not click");
  assert.equal(label("screenshot", 1), "Could not take a screenshot");
  assert.equal(label("drag", 1), "Could not use the computer");
});

test("a step that was not done is marked", () => {
  assert.equal(computerStep({ command: "click left 640,12 · Safari", content: "refused (outside): the menu bar", exit_code: 1 }).bad, true);
  assert.equal(computerStep({ command: "click", content: "clicked", exit_code: 2 }).bad, true);
  // The words alone mark it too, for a hub that leaves the exit code out.
  assert.equal(computerStep({ command: "type", content: "Refused: a password field has the keyboard", exit_code: null }).bad, true);
  assert.equal(computerStep({ command: "type", content: "denied by you" }).bad, true);
  assert.equal(computerStep({ command: "type", content: "typed 5 characters into Safari", exit_code: null }).bad, false);
});

test("only the computer tool gets the computer card", () => {
  assert.equal(isComputerApproval({ tool: "computer" }), true);
  assert.equal(isComputerApproval({ tool: "bash" }), false);
  assert.equal(isComputerApproval(null), false);
});

test("the heading is the summary as a sentence", () => {
  assert.equal(approvalHeading("click left at 412,233 in Safari"), "Click left at 412,233 in Safari");
  assert.equal(approvalHeading("  type 18 characters  into Safari "), "Type 18 characters into Safari");
  assert.equal(approvalHeading(""), "Use the computer");
  assert.equal(approvalHeading(null), "Use the computer");
});

test("the Always rule is read into its action and app", () => {
  assert.deepEqual(parseAlways("computer(screenshot)"), { action: "screenshot", app: "" });
  assert.deepEqual(parseAlways("computer(click:com.apple.Safari)"), { action: "click", app: "com.apple.Safari" });
  assert.deepEqual(parseAlways(" computer( key : com.apple.Notes ) "), { action: "key", app: "com.apple.Notes" });
  assert.equal(parseAlways("bash(npm test)"), null);
  assert.equal(parseAlways("computer"), null);
  assert.equal(parseAlways(""), null);
});

test("the Always choice says what it allows", () => {
  const safari = (always, summary = "click left at 412,233 in Safari") => alwaysLabel({ always, summary });
  assert.equal(safari("computer(screenshot)", "screenshot"), "Always allow screenshots in this session");
  assert.equal(safari("computer(click:com.apple.Safari)"), "Always allow clicks in Safari in this session");
  assert.equal(safari("computer(type:com.apple.Safari)", "type 18 characters into Safari"), "Always allow typing in Safari in this session");
  assert.equal(safari("computer(key:com.apple.Safari)", "press cmd+l in Safari"), "Always allow key presses in Safari in this session");
  assert.equal(safari("computer(scroll:com.apple.Safari)", "scroll 5 lines down at 412,233 in Safari"), "Always allow scrolling in Safari in this session");
  assert.equal(safari("computer(focus:com.apple.Safari)", "bring Safari to the front"), "Always allow bringing Safari to the front in this session");
  assert.equal(safari("computer(focus:com.apple.Safari)", "focus Safari"), "Always allow bringing Safari to the front in this session");
});

test("the app's name comes from the hub, then the summary, then the bundle id", () => {
  assert.equal(alwaysLabel({ always: "computer(focus:com.apple.Safari)", summary: "make it frontmost", app_name: "Safari" }), "Always allow bringing Safari to the front in this session");
  assert.equal(alwaysLabel({ always: "computer(focus:com.apple.Safari)", summary: "make it frontmost" }), "Always allow bringing com.apple.Safari to the front in this session");
  assert.equal(alwaysLabel({ always: "computer(click:com.apple.Safari)", summary: "click left at 412,233 in Safari", app_name: "Safari Technology Preview" }), "Always allow clicks in Safari Technology Preview in this session");
  assert.equal(alwaysLabel({ always: "computer(click:com.apple.Safari)", summary: "click left at 412,233" }), "Always allow clicks in com.apple.Safari in this session");
  assert.equal(appInSummary("click left at 412,233 in Safari"), "Safari");
  assert.equal(appInSummary("type 18 characters into Google Chrome"), "Google Chrome");
  assert.equal(appInSummary("screenshot"), "");
});

test("an empty rule offers no Always choice, and other tools keep theirs", () => {
  assert.equal(alwaysLabel({ always: "", summary: "click left at 412,233 in Safari" }), "");
  assert.equal(alwaysLabel({ always: "  ", summary: "" }), "");
  assert.equal(alwaysLabel({ always: "bash(npm test)", summary: "npm test" }), "Always allow");
  // A computer rule this console does not know still says where it holds.
  assert.equal(alwaysLabel({ always: "computer(drag:com.apple.Safari)", summary: "drag in Safari" }), "Always allow this in this session");
  assert.equal(alwaysLabel({ always: "computer(click)", summary: "click" }), "Always allow this in this session");
});

test("the ring sits at the mark's fractions of the picture, and nowhere without one", () => {
  assert.deepEqual(markPosition({ x: 0.322, y: 0.291 }), { left: "32.2%", top: "29.1%" });
  assert.deepEqual(markPosition({ x: 0, y: 1 }), { left: "0%", top: "100%" });
  assert.deepEqual(markPosition({ x: 0.5, y: 0.6775 }), { left: "50%", top: "67.75%" });
  assert.equal(markPosition(null), null);
  assert.equal(markPosition(undefined), null);
  assert.equal(markPosition({ x: 0.5 }), null);
  assert.equal(markPosition({ x: "0.5", y: 0.5 }), null);
  assert.equal(markPosition({ x: 1.2, y: 0.5 }), null);
  assert.equal(markPosition({ x: 0.5, y: -0.1 }), null);
  assert.equal(markPosition({ x: Number.NaN, y: 0.5 }), null);
  assert.match(imageCaption(true), /ring marks where it would land/);
  assert.equal(imageCaption(false), "The newest screenshot.");
});

test("a card Auto does not answer says so, only while the session is on Auto", () => {
  assert.equal(mustAskNote({ must_ask: true }, true), "Auto does not answer this one. It waits for your own yes.");
  assert.equal(mustAskNote({ must_ask: true }, false), "");
  assert.equal(mustAskNote({ must_ask: false }, true), "");
  assert.equal(mustAskNote({}, true), "");
  assert.equal(mustAskNote(null, true), "");
});

test("a card seen through the team's address has no buttons and says where to answer", () => {
  assert.equal(canAnswerHere({ local_only: true }), false);
  assert.equal(canAnswerHere({ local_only: false }), true);
  assert.equal(canAnswerHere({}), true);
  assert.equal(canAnswerHere(null), true);
  assert.equal(LOCAL_ONLY.title, "Answer this on the Mac that runs Hive");
  assert.match(LOCAL_ONLY.body, /no picture here and no button/);
});

test("a double click that stopped after one is a click that was made", () => {
  const v = computerStep({
    command: "click double 640,400 \u00b7 Safari",
    content: "clicked once at 640,400 in Safari: the second click of the double click was not made, because what is at that point changed after the first. Take a screenshot to see what the one click did.",
    exit_code: 0,
  });
  assert.equal(v.label, "Clicked");
  assert.equal(v.bad, false);
  assert.match(v.result, /^clicked once at 640,400 in Safari/);
});

import { test } from "node:test";
import assert from "node:assert/strict";
import { answerAfter, pendingChoices, pictureName } from "./pending-question.ts";

test("a pending question is answered with one pick, the recommended first and marked, nothing typed", () => {
  const { choices, typed } = pendingChoices({
    choices: ["tabs - indent with tabs", "spaces - indent with four spaces"],
    recommended: "spaces - indent with four spaces",
  });
  assert.equal(typed, false, "no box to type into when the agent named choices");
  assert.deepEqual(
    choices.map((c) => [c.label, c.effect, c.recommended]),
    [
      ["spaces", "indent with four spaces", true],
      ["tabs", "indent with tabs", false],
    ],
  );
  assert.equal(pendingChoices({ choices: ["a", "b"], recommended: "a" }).shown, false, "a question in words shows no pictures");
  assert.equal(choices[0].answer, "spaces - indent with four spaces", "the answer sent is the choice as written");
  // The recommended one may be named by its label, in any case.
  assert.equal(pendingChoices({ choices: ["red", "Blue - the sea"], recommended: "blue" }).choices[0].label, "Blue");
});

test("an older question without choices is still answered by typing; one without a recommended marks none", () => {
  assert.deepEqual(pendingChoices({ choices: [] }), { choices: [], typed: true, shown: false });
  assert.deepEqual(pendingChoices({}), { choices: [], typed: true, shown: false });
  const old = pendingChoices({ choices: ["red", "blue"] });
  assert.equal(old.typed, false);
  assert.deepEqual(old.choices.map((c) => [c.label, c.recommended]), [["red", false], ["blue", false]]);
});

test("a question whose choices are looks keeps each picture with its choice", () => {
  // As the hub sends it: the recommended choice first, the pictures in the same order.
  const asked = pendingChoices({
    choices: ["Cards - three plans side by side", "Table - one table", "Neither - describe another"],
    recommended: "Cards - three plans side by side",
    pictures: ["option-a.png", "option-b.webp", ""],
  });
  assert.equal(asked.shown, true);
  assert.deepEqual(
    asked.choices.map((c) => [c.label, c.picture, c.recommended]),
    [
      ["Cards", "option-a.png", true],
      ["Table", "option-b.webp", false],
      ["Neither", "", false],
    ],
  );
  // A recommended one that is not first moves first, and takes its picture along.
  const moved = pendingChoices({ choices: ["A - one", "B - two"], recommended: "b", pictures: ["a.png", "b.png"] });
  assert.deepEqual(moved.choices.map((c) => [c.label, c.picture]), [["B", "b.png"], ["A", "a.png"]]);
});

test("pictures that do not match the choices one to one, or are not picture files, are not shown", () => {
  for (const pictures of [["a.png"], ["a.png", "b.png", "c.png"], null, undefined, []]) {
    const asked = pendingChoices({ choices: ["A", "B"], recommended: "A", pictures });
    assert.equal(asked.shown, false, JSON.stringify(pictures));
    assert.deepEqual(asked.choices.map((c) => c.picture), ["", ""]);
  }
  const odd = pendingChoices({ choices: ["A", "B", "C", "D"], recommended: "A", pictures: ["../a.png", "notes.html", ".hidden.png", "ok.JPG"] });
  assert.deepEqual(odd.choices.map((c) => c.picture), ["", "", "", "ok.JPG"]);
  assert.equal(pictureName(" take one.jpeg "), "take one.jpeg");
  for (const bad of ["", "a/b.png", "a\\b.png", "page.svg", 7, null]) assert.equal(pictureName(bad), "", String(bad));
});

test("a question's row knows the answer that followed it, and only that", () => {
  const rows = [
    { role: "user", content: "redesign it" },
    { role: "question", content: "which?" },
    { role: "answer", content: "Cards - three plans side by side" },
    { role: "question", content: "and the colour?" },
    { role: "user", content: "never mind, keep it" },
    { role: "question", content: "still waiting" },
  ];
  assert.equal(answerAfter(rows, 1), "Cards - three plans side by side");
  assert.equal(answerAfter(rows, 3), "", "a message is not a pick");
  assert.equal(answerAfter(rows, 5), "", "nothing follows yet");
  assert.equal(answerAfter(rows, 0), "", "only a question has an answer");
  assert.equal(answerAfter(rows, 9), "");
});

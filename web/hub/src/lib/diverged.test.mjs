import assert from "node:assert/strict";
import { test } from "node:test";
import { divergedLine } from "./diverged.ts";

test("the card says how many finished jobs a diverged main holds back, without the slug", () => {
  assert.equal(
    divergedLine({ slug: "proj", diverged: "proj: 2 finished jobs cannot be delivered until main follows origin/main" }),
    "2 finished jobs cannot be delivered until main follows origin/main.",
  );
});

test("a project with nothing held back shows no line", () => {
  assert.equal(divergedLine({ slug: "proj", diverged: null }), "");
  assert.equal(divergedLine({ slug: "proj" }), "");
  assert.equal(divergedLine({ slug: "proj", diverged: "  " }), "");
});

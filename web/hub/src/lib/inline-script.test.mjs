import assert from "node:assert/strict";
import { test } from "node:test";
import { scriptLiteral } from "./inline-script.ts";

// What a script holding the literal reads back.
const read = (literal) => new Function("return " + literal)();

test("a plain value is written the way JSON writes it", () => {
  for (const v of ["hive.sidebar", "data-mode", "", 7, true, null, ["a", ["b", 1]], { k: "v" }]) {
    assert.equal(scriptLiteral(v), JSON.stringify(v));
    assert.deepEqual(read(scriptLiteral(v)), v);
  }
});

test("nothing in the literal can end the script or open a comment, and the value is unchanged", () => {
  const hostile = [
    "</script><script>alert(1)</script>",
    "<!-- <script>",
    "a\u2028b\u2029c",
    'quote " and backslash \\ and newline \n',
    ["</SCRIPT >", { "</script>": "<" }],
  ];
  for (const v of hostile) {
    const literal = scriptLiteral(v);
    assert.doesNotMatch(literal, /[<>/\u2028\u2029]/, literal);
    assert.deepEqual(read(literal), v);
  }
  assert.equal(scriptLiteral("</script>"), '"\\u003c\\u002fscript\\u003e"');
});

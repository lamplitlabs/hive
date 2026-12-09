import assert from "node:assert/strict";
import { test } from "node:test";
import { copyText } from "./clipboard.ts";

// A page with the old way only: what happened to the hidden box is kept in `log`.
function page({ exec = true, throws = false } = {}) {
  const log = { copied: null, attached: 0, removed: 0, refocused: 0, attrs: {} };
  const document = {
    activeElement: { focus: () => log.refocused++ },
    createElement: () => {
      const box = { value: "", style: {}, selected: false, setAttribute: (k, v) => (log.attrs[k] = v), select: () => (box.selected = true) };
      return box;
    },
    body: {
      appendChild: (box) => {
        log.attached++;
        log.box = box;
      },
      removeChild: () => log.removed++,
    },
    execCommand: (command) => {
      if (throws) throw new Error("not allowed");
      if (exec && command === "copy" && log.box.selected) log.copied = log.box.value;
      return exec;
    },
  };
  return { document, log };
}

test("the browser's clipboard is used when it is there", async () => {
  const wrote = [];
  const { document, log } = page();
  await copyText("hive status", { navigator: { clipboard: { writeText: async (t) => void wrote.push(t) } }, document });
  assert.deepEqual(wrote, ["hive status"]);
  assert.equal(log.attached, 0, "no hidden box when the clipboard took it");
});

test("a page without a clipboard copies with a hidden box and tidies up", async () => {
  // The console opened over plain http from another machine: navigator.clipboard is undefined.
  for (const navigator of [undefined, {}, { clipboard: {} }]) {
    const { document, log } = page();
    await copyText("git fetch origin\nnpm test", { navigator, document });
    assert.equal(log.copied, "git fetch origin\nnpm test");
    assert.deepEqual([log.attached, log.removed, log.refocused], [1, 1, 1], "the box is removed and the focus goes back");
    assert.equal(log.attrs.readonly, "", "no keyboard pops up on a phone");
    assert.equal(log.box.style.position, "fixed", "the page does not jump to the box");
  }
});

test("a clipboard that refuses falls back to the hidden box", async () => {
  const { document, log } = page();
  await copyText("npm test", { navigator: { clipboard: { writeText: () => Promise.reject(new Error("NotAllowedError")) } }, document });
  assert.equal(log.copied, "npm test");
});

test("when neither way works the caller hears it, and nothing is left on the page", async () => {
  for (const options of [{ exec: false }, { throws: true }]) {
    const { document, log } = page(options);
    await assert.rejects(copyText("npm test", { navigator: {}, document }), /the browser refused/);
    assert.deepEqual([log.attached, log.removed], [1, 1]);
  }
  await assert.rejects(copyText("npm test", {}), /the browser refused/);
});

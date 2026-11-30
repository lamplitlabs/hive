// Loaded with `node --import` before mock/server.mjs by console-pictures.mjs:
// every Date the mock makes reads MOCK_NOW, so what it stamps on the fly (the
// roster's heartbeats, a task's "now", the runner's "now") is the same instant
// on every run, the one the browser's clock is pinned to.
const fixed = Date.parse(process.env.MOCK_NOW ?? "");
if (!Number.isNaN(fixed)) {
  const Real = Date;
  class FixedDate extends Real {
    constructor(...args) {
      if (args.length === 0) super(fixed);
      else super(...args);
    }
    static now() {
      return fixed;
    }
  }
  globalThis.Date = FixedDate;
}

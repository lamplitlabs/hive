// The site's pure facts, checked without a browser: node --test runs this
// against the TypeScript module through the strip-types loader.
import test from "node:test";
import assert from "node:assert/strict";

const site = await import("./site.ts");

test("the site names hivefleet.dev and the repository", () => {
  assert.equal(site.SITE.domain, "hivefleet.dev");
  assert.equal(site.SITE.url, "https://hivefleet.dev");
  assert.equal(site.SITE.repo, "https://github.com/lamplitlabs/hive");
  assert.equal(site.repoFile("/docs/harness.md"), "https://github.com/lamplitlabs/hive/blob/main/docs/harness.md");
  assert.equal(site.absoluteUrl("/install/"), "https://hivefleet.dev/install/");
});

test("the words are the open tool's: the category line and the one sentence", () => {
  assert.equal(site.SITE.tagline, "The agent harness that improves your projects, and itself");
  assert.match(site.SITE.sentence, /^Hive is an open-source harness for coding agents\./);
  assert.match(site.SITE.sentence, /your own machine as one binary/);
  // What it improves is every project it works on, not only itself (TASK-127).
  assert.match(site.SITE.sentence, /automations/);
  assert.match(site.SITE.sentence, /improves every project it works on, its own source included, under rules you write/);
  assert.doesNotMatch(JSON.stringify(site.PAGES), /self-improving|improves itself/i);
});

test("the install lines are the contract's, character for character", () => {
  assert.equal(site.INSTALL.script, "curl -fsSL https://hivefleet.dev/install.sh | sh");
  assert.equal(site.INSTALL.source, "cargo install --git https://github.com/lamplitlabs/hive --locked --root ~/.hive hive");
  assert.equal(site.INSTALL.blocks.script, "curl -fsSL https://hivefleet.dev/install.sh | sh      # macOS, Linux and WSL; installs ~/.hive/bin/hive");
  assert.equal(site.INSTALL.brew, "brew install lamplitlabs/tap/hivefleet");
  assert.equal(site.INSTALL.blocks.brew, "brew install lamplitlabs/tap/hivefleet   # with Homebrew, on macOS, Linux and WSL; installs hive");
  assert.equal(
    site.INSTALL.blocks.source,
    "cargo install --git https://github.com/lamplitlabs/hive --locked --root ~/.hive hive   # from source: Rust 1.95+, Node.js 22+",
  );
  assert.equal(
    site.INSTALL.blocks.after,
    [
      'export PATH="$HOME/.hive/bin:$PATH"    # add to your shell profile',
      "hive version",
      "hive hub                               # the console, at http://127.0.0.1:8765",
    ].join("\n"),
  );
  // The block is the bare command and its note, nothing else.
  assert.ok(site.INSTALL.blocks.script.startsWith(`${site.INSTALL.script} `));
  assert.ok(site.INSTALL.blocks.brew.startsWith(`${site.INSTALL.brew} `));
  assert.ok(site.INSTALL.blocks.source.startsWith(`${site.INSTALL.source} `));
});

test("the Mac app's download is the disk image a release publishes, and the console links to the same one", async () => {
  const fs = await import("node:fs");
  const root = new URL("../../../../", import.meta.url);
  assert.equal(site.INSTALL.app, "https://github.com/lamplitlabs/hive/releases/latest/download/Hive.dmg");
  assert.ok(site.INSTALL.app.startsWith(`${site.SITE.repo}/releases/latest/download/`));
  const name = site.INSTALL.app.split("/").pop();
  // The release workflow uploads a file of that name, and the release check asks every release for it.
  assert.ok(fs.readFileSync(new URL(".github/workflows/release.yml", root), "utf8").includes(`dist/${name}`), `release.yml uploads dist/${name}`);
  assert.match(fs.readFileSync(new URL("scripts/release-check.sh", root), "utf8"), new RegExp(`^APP="${name}"$`, "m"));
  // The console's Get started page offers the same file.
  assert.ok(fs.readFileSync(new URL("web/hub/src/components/get-started/get-started-state.ts", root), "utf8").includes(`"${site.INSTALL.app}"`));
});

test("nothing of the hosted product is left in the site's own words", () => {
  const words = JSON.stringify([site.SITE, site.INSTALL, site.PAGES, site.NOT_FOUND]);
  assert.doesNotMatch(words, /clerk|sign[ -]?in|sign[ -]?up|\baccounts?\b|team brain|hosted/i);
});

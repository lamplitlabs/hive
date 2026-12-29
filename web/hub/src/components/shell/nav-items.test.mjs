import assert from "node:assert/strict";
import { test } from "node:test";
import { FILES_ITEM, GET_STARTED_ITEM, MORE_GROUPS, NAV_GROUPS, NAV_ITEMS, PRIMARY_ITEMS, SETTINGS_ITEM, WORK_ITEMS, WORK_MEMORY_ITEM, WORK_SIDE_ITEMS, activeIn, activeItem, isCodeQueue, machineName, moreGroups, pagesFor, primaryItems, shortcutWords } from "./nav-items.ts";
import { GO } from "../../lib/shortcuts.ts";

test("the Code queue supplies its own title, New session and decision count, not a detail or Work", () => {
  for (const path of ["/", "/chat", "/chat/"]) {
    assert.equal(isCodeQueue("code", path, new URLSearchParams("filter=waiting")), true);
    assert.equal(isCodeQueue("work", path, new URLSearchParams()), false);
    assert.equal(isCodeQueue("code", path, new URLSearchParams("new=1")), true);
    for (const query of ["id=s1", "task=t1", "job=j1"]) {
      assert.equal(isCodeQueue("code", path, new URLSearchParams(query)), false);
    }
  }
  assert.equal(isCodeQueue("code", "/tasks/", new URLSearchParams()), false);
});

test("four groups in the spec's order: no label, Knowledge, Projects is rendered live, System", () => {
  assert.deepEqual(
    NAV_GROUPS.map((g) => g.label),
    [null, "Knowledge", "System"],
  );
  assert.deepEqual(
    NAV_GROUPS[0].items.map((i) => i.label),
    ["Sessions", "Tasks", "Artifacts"],
  );
  assert.deepEqual(
    NAV_GROUPS[1].items.map((i) => i.label),
    ["Records", "Reports", "Votes", "Memory"],
  );
  assert.deepEqual(
    NAV_GROUPS[2].items.map((i) => i.label),
    ["Runs", "Machines", "Connections", "Automations", "Insights"],
  );
});

test("every href is unique, trailing-slashed (static export) and every item has a hint and an icon", () => {
  const hrefs = [...NAV_ITEMS, SETTINGS_ITEM, GET_STARTED_ITEM].map((i) => i.href);
  assert.equal(new Set(hrefs).size, hrefs.length, "no two items share an href");
  for (const i of [...NAV_ITEMS, SETTINGS_ITEM, GET_STARTED_ITEM]) {
    assert.ok(i.href === "/" || i.href.endsWith("/"), i.href + " ends with a slash");
    assert.ok(i.hint.length > 10, i.label + " has a hint");
    assert.ok(i.icon, i.label + " names an icon");
  }
});

test("the G-shortcuts map to the hrefs lib/shortcuts.ts navigates to", () => {
  const byKey = Object.fromEntries(NAV_ITEMS.filter((i) => i.shortcut).map((i) => [i.shortcut.toLowerCase(), i.href]));
  assert.deepEqual(byKey, GO);
  assert.equal(shortcutWords(NAV_ITEMS[0]), "G then S");
  assert.equal(shortcutWords({ shortcut: undefined }), null);
});

test("each item matches its own route and nothing else's", () => {
  for (const i of NAV_ITEMS) {
    assert.ok(i.match(i.href), i.label + " matches its own href");
    assert.ok(i.match(i.href.replace(/\/$/, "")), i.label + " matches without the slash");
    for (const other of NAV_ITEMS) {
      if (other === i) continue;
      assert.ok(!other.match(i.href), other.label + " does not match " + i.href);
    }
  }
  assert.equal(activeItem("/records/")?.label, "Records");
  assert.equal(activeItem("/code-deliveries/")?.label, "Insights", "merged work lives under Insights");
  assert.equal(activeItem("/reports/")?.label, "Reports");
  assert.equal(activeItem("/reports/?project=demo-app")?.label, "Reports");
  assert.equal(activeItem("/settings/")?.label, "Settings");
  assert.equal(activeItem("/project/"), undefined, "a project page lights no item");
  assert.equal(activeItem("/")?.label, "Sessions", "the console opens on Sessions");
  assert.equal(activeItem("/for-you/"), undefined, "For you is gone");
});

test("Get started is a page of its own, in no group", () => {
  assert.ok(!NAV_ITEMS.includes(GET_STARTED_ITEM), "the groups stay as they were: two pages, then More");
  assert.equal(GET_STARTED_ITEM.href, "/get-started/");
  assert.equal(activeItem("/get-started/")?.label, "Get started");
  assert.equal(activeItem("/get-started")?.label, "Get started");
  for (const i of [...NAV_ITEMS, SETTINGS_ITEM]) {
    assert.ok(!i.match("/get-started/"), i.label + " does not light on Get started");
    assert.ok(!GET_STARTED_ITEM.match(i.href), "Get started does not light on " + i.href);
  }
  assert.equal(shortcutWords(GET_STARTED_ITEM), null, "no G-chord: the keys stay as lib/shortcuts.ts lists them");
});

test("the phone bar takes the first group and More the rest", () => {
  assert.deepEqual(PRIMARY_ITEMS.map((i) => i.label), ["Sessions", "Tasks", "Artifacts"]);
  assert.deepEqual(MORE_GROUPS.map((g) => g.label), ["Knowledge", "System"]);
});

test("Work's rail and phone bar are Sessions, Files and Tools; Memory sits beside them", () => {
  assert.deepEqual(WORK_ITEMS.map((i) => i.label), ["Sessions", "Files", "Tools"]);
  assert.deepEqual(WORK_ITEMS.map((i) => i.href), ["/chat/", "/files/", "/connections/"]);
  assert.deepEqual(WORK_ITEMS.map((i) => i.icon), ["sessions", "files", "connections"]);
  assert.ok(!WORK_ITEMS.some((i) => i.label === "Automations"), "Work automations are a later task");
  assert.deepEqual(primaryItems("work"), WORK_ITEMS);
  assert.deepEqual(primaryItems("code"), PRIMARY_ITEMS);
  // The open sidebar lists the sessions themselves, so it has no Sessions
  // row: Files, Artifacts, Reports, Tools and Memory stand over the projects and the sessions.
  assert.deepEqual(WORK_SIDE_ITEMS.map((i) => i.label), ["Files", "Artifacts", "Reports", "Tools", "Memory"]);
  assert.deepEqual(WORK_SIDE_ITEMS.map((i) => i.href), ["/files/", "/artifacts/", "/reports/?view=pages", "/connections/", "/memory/"]);
  assert.ok(WORK_MEMORY_ITEM.match("/memory/") && WORK_MEMORY_ITEM.match("/memory/?key=work-sessions"));
  assert.ok(!WORK_ITEMS.some((i) => i.match("/memory/")), "no bar page claims Memory");
  // The phone's bar has no room for a fourth page: Memory is under More.
  assert.deepEqual(moreGroups("work").map((g) => g.items.map((i) => i.label)), [["Artifacts", "Reports", "Memory"]]);
  assert.equal(activeIn("work", "/memory/")?.hint, WORK_MEMORY_ITEM.hint, "Memory reads as Work's in Work");
  assert.notEqual(activeIn("code", "/memory/")?.hint, WORK_MEMORY_ITEM.hint, "and as Code's in Code");
  assert.deepEqual(moreGroups("code"), MORE_GROUPS);
  for (const i of WORK_ITEMS) {
    assert.ok(i.hint.length > 10, i.label + " says what it is for");
    assert.ok(i.match(i.href), i.label + " matches its own href");
    assert.ok(i.match(i.href.replace(/\/$/, "")), i.label + " matches without the slash");
    for (const other of WORK_ITEMS) {
      if (other !== i) assert.ok(!other.match(i.href), other.label + " does not match " + i.href);
    }
  }
  assert.equal(shortcutWords(WORK_ITEMS[0]), "G then S", "the G-chord for Sessions holds in Work");
});

test("a page is named in its mode's words", () => {
  assert.equal(activeIn("work", "/connections/")?.label, "Tools");
  assert.equal(activeIn("code", "/connections/")?.label, "Connections");
  assert.equal(activeIn("work", "/files/")?.label, "Files");
  assert.equal(activeIn("code", "/files/")?.label, "Files", "Files opened by its address in Code still has a name");
  assert.equal(activeIn("code", "/files/"), FILES_ITEM);
  assert.equal(activeIn("work", "/chat/")?.label, "Sessions");
  assert.equal(activeIn("work", "/")?.label, "Sessions");
  assert.equal(activeIn("work", "/tasks/")?.label, "Tasks", "a Code page opened in Work keeps its name");
  assert.equal(activeIn("work", "/settings/")?.label, "Settings");
  assert.equal(activeIn("code", "/tasks/")?.label, "Tasks");
  assert.equal(activeIn("code", "/project/"), undefined);
  // Code's own list is unchanged by Work: Files is no Code group's page.
  assert.ok(!NAV_ITEMS.includes(FILES_ITEM));
  assert.ok(!NAV_ITEMS.some((i) => i.match("/files/")), "no Code page lights on Files");
  assert.equal(pagesFor("code").filter((i) => i.match("/connections/")).length, 1);
  assert.equal(pagesFor("work")[0].label, "Sessions");
});

test("the machine name tidies the host and falls back", () => {
  assert.equal(machineName("manishs-mac"), "manishs mac");
  assert.equal(machineName("Manishs-MacBook-Pro.local"), "Manishs MacBook Pro");
  assert.equal(machineName(""), "This machine");
  assert.equal(machineName(undefined), "This machine");
  assert.equal(machineName("  "), "This machine");
});

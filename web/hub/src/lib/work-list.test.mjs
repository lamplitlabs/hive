import assert from "node:assert/strict";
import { test } from "node:test";
import {
  MARK_WORD,
  OPEN_KEY,
  PROJECT_NAME_MAX,
  SIDEBAR_PROJECT_ROWS,
  dateHeading,
  isOpen,
  listRows,
  movedAt,
  movedShort,
  olderPath,
  parseOpen,
  projectCount,
  projectHref,
  projectNameProblem,
  projectOrder,
  relAgo,
  remembersWords,
  rowMark,
  toggleOpen,
  workList,
} from "./work-list.ts";

// Local times, so the headings read the same in any time zone.
const at = (y, m, d, h = 12) => new Date(y, m - 1, d, h).toISOString();
const NOW = new Date(2026, 11, 9, 15).getTime(); // 9 December 2026, 15:00

const row = (id, last, extra = {}) => ({ id, title: id, status: "idle", parent: "", work_project: "", last_at: last, created_at: last, ...extra });
const project = (id, name, extra = {}) => ({ id, name, folder: "", note: "", created_at: at(2026, 1, 1), updated_at: at(2026, 1, 1), sessions: 0, last_at: "", memory_key: "work-project-" + id.toLowerCase(), memories: 0, ...extra });

test("a session falls under the day or the month it last moved", () => {
  assert.equal(dateHeading(at(2026, 12, 9, 9), NOW), "Today");
  assert.equal(dateHeading(at(2026, 12, 9, 0), NOW), "Today");
  assert.equal(dateHeading(at(2026, 12, 8, 23), NOW), "Yesterday");
  assert.equal(dateHeading(at(2026, 12, 4), NOW), "Last 7 days");
  assert.equal(dateHeading(at(2026, 11, 20), NOW), "Last 30 days");
  assert.equal(dateHeading(at(2026, 8, 28), NOW), "August");
  assert.equal(dateHeading(at(2026, 3, 14), NOW), "March");
  assert.equal(dateHeading(at(2025, 6, 3), NOW), "June 2025", "another year is named");
  assert.equal(dateHeading("", NOW), "Earlier");
  assert.equal(dateHeading("not a date", NOW), "Earlier");
});

test("a row's when is short today and a date after a week", () => {
  assert.equal(movedShort(new Date(NOW - 20_000).toISOString(), NOW), "now");
  assert.equal(movedShort(new Date(NOW - 5 * 60_000).toISOString(), NOW), "5m");
  assert.equal(movedShort(new Date(NOW - 3 * 3_600_000).toISOString(), NOW), "3h");
  assert.equal(movedShort(new Date(NOW - 2 * 86_400_000).toISOString(), NOW), "2d");
  assert.equal(movedShort(at(2026, 11, 12), NOW), "12 Nov");
  assert.equal(movedShort(at(2025, 6, 3), NOW), "3 Jun 2025");
  assert.equal(movedShort("", NOW), "");
  assert.equal(relAgo(new Date(NOW - 2 * 86_400_000).toISOString(), NOW), " ago", "a span reads 2d ago");
  assert.equal(relAgo(at(2026, 11, 12), NOW), "", "a date stands alone");
  assert.equal(relAgo(new Date(NOW - 20_000).toISOString(), NOW), "", "so does now");
});

test("a row is marked while its agent works and when it waits for the owner", () => {
  assert.equal(rowMark(row("a", "")), null);
  assert.equal(rowMark(row("a", "", { status: "running" })), "working");
  assert.equal(rowMark(row("a", "", { status: "idle", live: { status: "waiting" } })), "asks", "the live status wins");
  assert.equal(rowMark(row("a", "", { live: { status: "idle", background: [{}] } })), "working", "a command it left running");
  assert.equal(rowMark(row("a", ""), [row("b", "", { status: "running" })]), "working", "a sub-session at work");
  assert.equal(rowMark(row("a", "", { status: "running" }), [row("b", "", { status: "waiting" })]), "asks", "asking wins: it is the owner's move");
  assert.equal(rowMark(row("a", "", { status: "closed" })), "finished", "the owner finished it");
  assert.equal(rowMark(row("a", "", { status: "closed" }), [row("b", "", { status: "running" })]), "working", "what still runs is said first");
  assert.equal(rowMark(row("a", ""), [row("b", "", { status: "closed" })]), null, "a sub-session's end is not the session's");
  assert.deepEqual(Object.keys(MARK_WORD).sort(), ["asks", "finished", "working"]);
});

test("sub-sessions sit inside their session, not in the list", () => {
  const rows = [row("old", at(2026, 12, 1)), row("child", at(2026, 12, 9, 10), { parent: "top" }), row("top", at(2026, 12, 8)), row("orphan", at(2026, 12, 2), { parent: "gone" })];
  const list = listRows(rows);
  assert.deepEqual(list.map((r) => r.c.id), ["top", "orphan", "old"], "newest first; a sub-session without its parent stands alone");
  assert.deepEqual(list[0].subs.map((c) => c.id), ["child"]);
  assert.equal(movedAt({ created_at: "c" }), "c");
  assert.equal(movedAt({ last_at: "l", created_at: "c" }), "l");
});

test("the list is the projects, then the sessions without one by date", () => {
  const projects = [project("WP-001", "Tax return 2026"), project("WP-002", "Board pack Q3"), project("WP-003", "Flat hunt")];
  const rows = [
    row("b1", at(2026, 12, 8), { work_project: "WP-002" }),
    row("b2", at(2026, 11, 30), { work_project: "WP-002", status: "running" }),
    row("t1", at(2026, 12, 7), { work_project: "WP-001" }),
    row("x1", at(2026, 12, 9, 10), { status: "waiting" }),
    row("x2", at(2026, 12, 9, 8)),
    row("x3", at(2026, 12, 5)),
    row("x4", at(2026, 8, 28)),
    row("x5", at(2025, 6, 3)),
    row("gone", at(2026, 12, 6), { work_project: "WP-009" }),
    row("put-away", at(2026, 12, 9, 11), { status: "archived" }),
    row("sub", at(2026, 12, 9, 12), { parent: "x2" }),
  ];
  const list = workList(rows, projects, NOW);
  assert.deepEqual(list.projects.map((g) => g.project.id), ["WP-002", "WP-001", "WP-003"], "the project worked in last comes first, an empty one last");
  assert.deepEqual(list.projects[0].rows.map((r) => r.c.id), ["b1", "b2"]);
  assert.equal(list.projects[0].mark, "working", "a folded folder says one of its sessions works");
  assert.equal(list.projects[1].mark, null);
  assert.deepEqual(list.projects[2].rows, []);
  assert.deepEqual(list.dated.map((g) => [g.heading, g.rows.map((r) => r.c.id)]), [
    ["Today", ["x1", "x2"]],
    ["Last 7 days", ["gone", "x3"]],
    ["August", ["x4"]],
    ["June 2025", ["x5"]],
  ]);
  assert.equal(list.dated[0].rows[1].subs.length, 1);
  assert.equal(list.loose, 6, "a session of a project that is gone is listed by date");
  assert.equal(list.total, 9, "archived sessions and sub-sessions are not counted");
  assert.deepEqual(workList([], [], NOW), { projects: [], dated: [], loose: 0, total: 0 });
});

test("projects without a session are ordered by when they were made, then by name", () => {
  const a = project("WP-001", "Beta", { created_at: at(2026, 5, 1) });
  const b = project("WP-002", "Alpha", { created_at: at(2026, 5, 1) });
  const c = project("WP-003", "New", { created_at: at(2026, 12, 9) });
  const d = project("WP-004", "Busy", { last_at: at(2026, 12, 1) });
  assert.deepEqual(projectOrder([a, b, c, d], () => "").map((p) => p.name), ["New", "Busy", "Alpha", "Beta"]);
  assert.deepEqual(projectOrder([a, d], (id) => (id === "WP-001" ? at(2026, 12, 8) : "")).map((p) => p.name), ["Beta", "Busy"], "the rows held win over the hub's own count");
});

test("the folders the owner opened are kept, and the one in use stands open", () => {
  assert.deepEqual(parseOpen(null), []);
  assert.deepEqual(parseOpen("not json"), []);
  assert.deepEqual(parseOpen('{"a":1}'), []);
  assert.deepEqual(parseOpen('["WP-001","WP-001",3,""]'), ["WP-001"]);
  assert.deepEqual(toggleOpen([], "WP-001"), ["WP-001"]);
  assert.deepEqual(toggleOpen(["WP-001"], "WP-001"), []);
  const same = ["WP-001"];
  assert.equal(toggleOpen(same, "WP-001", true), same, "nothing to change");
  assert.deepEqual(toggleOpen(same, "WP-002", false), same);
  assert.equal(isOpen([], "WP-001", {}), false);
  assert.equal(isOpen(["WP-001"], "WP-001", {}), true);
  assert.equal(isOpen([], "WP-001", { project: "WP-001" }), true, "its own page is open");
  assert.equal(isOpen([], "WP-001", { session: row("s", "", { work_project: "WP-001" }) }), true, "it holds the open session");
  assert.equal(isOpen([], "WP-001", { session: row("s", "", { work_project: "WP-002" }) }), false);
  assert.equal(OPEN_KEY, "hive.work.projects.open");
  assert.ok(SIDEBAR_PROJECT_ROWS >= 3);
});

test("the words count plainly", () => {
  assert.equal(remembersWords(0), "Remembers nothing yet");
  assert.equal(remembersWords(1), "Remembers 1 thing");
  assert.equal(remembersWords(14), "Remembers 14 things");
  assert.equal(projectCount(1), "1 session");
  assert.equal(projectCount(0), "0 sessions");
  assert.equal(projectCount(5), "5 sessions");
});

test("a project's name is one short line no other project has", () => {
  const others = [{ id: "WP-001", name: "Tax return 2026" }];
  assert.equal(projectNameProblem("  ", others), "Give the project a name.");
  assert.equal(projectNameProblem("x".repeat(PROJECT_NAME_MAX + 1), others), "Keep the name under 80 characters.");
  assert.equal(projectNameProblem("tax  return 2026 ", others), "Another project is already called that.");
  assert.equal(projectNameProblem("Tax return 2026", others, "WP-001"), "", "a project may keep its own name");
  assert.equal(projectNameProblem("Board pack", others), "");
});

test("a project and the older pages have their addresses", () => {
  assert.equal(projectHref("WP-001"), "/chat/?project=WP-001");
  assert.equal(olderPath("2026-12-01T10:00:00Z~chat-1"), "chat?mode=work&before=2026-12-01T10%3A00%3A00Z~chat-1");
});

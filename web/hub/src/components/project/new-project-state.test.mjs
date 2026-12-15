import assert from "node:assert/strict";
import { test } from "node:test";
import {
  ABOUT_MAX,
  NAME_MAX,
  defaultRepo,
  doneWords,
  emptyDraft,
  emptyNewProject,
  expandHome,
  folderName,
  formIssue,
  formOf,
  formProblem,
  githubOn,
  leftWords,
  madeLines,
  payloadOf,
  repoOf,
  repoProblem,
  setupSteps,
  targetPath,
} from "./new-project-state.ts";

// "Add a project" -> "Start a new one": the form's logic without React.

const OPTIONS = { where: "/home/owner/src", home: "/home/owner", github: { available: true, login: "owner", why: "" } };
const NO_GH = { ...OPTIONS, github: { available: false, login: "", why: "gh, GitHub's command line, is not installed on this machine." } };
const form = (over = {}) => ({ ...emptyNewProject("/home/owner/src"), name: "Recipe box", ...over });
const result = (over = {}) => ({
  project: { slug: "recipe-box", name: "Recipe box" },
  created: true,
  job: null,
  job_queued: false,
  environment_record: "",
  store: "",
  folder: "/home/owner/src/recipe-box",
  github: null,
  goal: false,
  task: null,
  notes: [],
  ...over,
});

test("the folder is the name in lower case with one - for every run of other characters", () => {
  assert.equal(folderName("Recipe box"), "recipe-box");
  assert.equal(folderName("Recipe box!"), "recipe-box");
  assert.equal(folderName("  My   App 2.0  "), "my-app-2-0");
  assert.equal(folderName("--a__b--"), "a-b");
  assert.equal(folderName("Crème brûlée"), "cr-me-br-l-e");
});

test("a name with no letter or digit leaves no folder name", () => {
  // Only A-Z is lowered, as the hub does it: "İ" is no letter of a-z.
  assert.equal(folderName("İstanbul"), "stanbul");
  assert.equal(folderName("ÀBC"), "bc");
  assert.equal(folderName("食谱"), "");
  assert.equal(folderName("!!!"), "");
  assert.equal(folderName(""), "");
});

test("the folder name stops at 40 characters and never ends on a -", () => {
  assert.equal(folderName("a".repeat(60)), "a".repeat(40));
  // The 40th character is the "-" between the words: it is dropped.
  const cut = folderName("a".repeat(39) + " tail");
  assert.equal(cut, "a".repeat(39));
  assert.ok(cut.length <= 40);
});

test("the target is the place plus the folder name", () => {
  assert.equal(targetPath("/home/owner/src", "Recipe box"), "/home/owner/src/recipe-box");
  assert.equal(targetPath("/home/owner/src/", "Recipe box"), "/home/owner/src/recipe-box");
  assert.equal(targetPath("/", "Recipe box"), "/recipe-box");
  assert.equal(targetPath("~/src", "Recipe box"), "~/src/recipe-box");
  assert.equal(targetPath("~/src", "Recipe box", "/home/owner"), "/home/owner/src/recipe-box");
  assert.equal(targetPath("~", "Recipe box", "/home/owner"), "/home/owner/recipe-box");
});

test("there is no target until the place and the folder name are both known", () => {
  assert.equal(targetPath("", "Recipe box"), "");
  assert.equal(targetPath("/home/owner/src", ""), "");
  assert.equal(targetPath("/home/owner/src", "食谱"), "");
});

test("~ becomes the home folder once the hub has named it", () => {
  assert.equal(expandHome("~/src", "/home/owner"), "/home/owner/src");
  assert.equal(expandHome("~", "/home/owner"), "/home/owner");
  assert.equal(expandHome("~/src"), "~/src");
  assert.equal(expandHome(" /tmp/x ", "/home/owner"), "/tmp/x");
  assert.equal(expandHome("~other/src", "/home/owner"), "~other/src");
});

test("the offered repository is the login and the folder name", () => {
  assert.equal(defaultRepo("owner", "Recipe box"), "owner/recipe-box");
  assert.equal(defaultRepo("", "Recipe box"), "");
  assert.equal(defaultRepo("owner", "食谱"), "");
});

test("the repository follows the name until the owner edits it", () => {
  assert.equal(repoOf(form(), OPTIONS), "owner/recipe-box");
  assert.equal(repoOf(form({ name: "Cook book" }), OPTIONS), "owner/cook-book");
  assert.equal(repoOf(form({ name: "Cook book", repo: " acme/recipes " }), OPTIONS), "acme/recipes");
  assert.equal(repoOf(form({ repo: "" }), OPTIONS), "");
  assert.equal(repoOf(form(), undefined), "");
});

test("a repository is OWNER/NAME with the characters GitHub takes", () => {
  assert.equal(repoProblem("owner/recipe-box"), "");
  assert.equal(repoProblem("Acme-Co/recipe.box_2"), "");
  assert.match(repoProblem(""), /OWNER\/NAME/);
  assert.match(repoProblem("recipe-box"), /OWNER\/NAME/);
  assert.match(repoProblem("owner/"), /OWNER\/NAME/);
  assert.match(repoProblem("/recipe-box"), /OWNER\/NAME/);
  assert.match(repoProblem("a/b/c"), /OWNER\/NAME/);
  assert.match(repoProblem("ow_ner/recipe-box"), /before the \//);
  assert.match(repoProblem("owner/recipe box"), /after the \//);
  // What the hub refuses as well: a name git or gh could read as a flag or
  // a hidden file, and one longer than GitHub takes.
  assert.match(repoProblem("-owner/recipe-box"), /starts with a letter or a digit/);
  assert.match(repoProblem("owner/-recipe"), /starts with a letter, a digit or _/);
  assert.match(repoProblem("owner/.recipe"), /starts with a letter, a digit or _/);
  assert.equal(repoProblem("owner/_recipe"), "");
  assert.equal(repoProblem("owner/" + "a".repeat(100)), "");
  assert.match(repoProblem("owner/" + "a".repeat(101)), /100 characters/);
});

test("GitHub counts only when the owner wants it and the machine can", () => {
  assert.equal(githubOn(form(), OPTIONS), true);
  assert.equal(githubOn(form({ github: false }), OPTIONS), false);
  assert.equal(githubOn(form(), NO_GH), false);
  assert.equal(githubOn(form(), undefined), false);
});

test("a filled form has no problem", () => {
  assert.equal(formProblem(form(), OPTIONS), "");
  assert.equal(formProblem(form({ about: "A place for recipes." }), OPTIONS), "");
  assert.equal(formProblem(form({ where: "~/src" }), OPTIONS), "");
  assert.equal(formProblem(form(), NO_GH), "");
  assert.equal(formProblem(form(), undefined), "");
});

test("the form names the one thing that keeps it from being sent", () => {
  assert.equal(formProblem(form({ name: "  " }), OPTIONS), "Give the project a name.");
  assert.equal(formProblem(form({ name: "a".repeat(NAME_MAX + 1) }), OPTIONS), "Keep the name to 120 characters.");
  assert.equal(formProblem(form({ name: "食谱" }), OPTIONS), "Use at least one letter or digit (a-z, 0-9) in the name: Hive names the folder after it.");
  assert.equal(formProblem(form({ where: "" }), OPTIONS), "Say where the project lives.");
  assert.equal(formProblem(form({ where: "src" }), OPTIONS), "Start the path with / or ~.");
  assert.equal(formProblem(form({ about: "a".repeat(ABOUT_MAX + 1) }), OPTIONS), "Keep the description to 4000 characters.");
  assert.match(formProblem(form({ repo: "recipes" }), OPTIONS), /OWNER\/NAME/);
});

test("a bad repository does not hold the form while the switch is off or GitHub is away", () => {
  assert.equal(formProblem(form({ repo: "recipes", github: false }), OPTIONS), "");
  assert.equal(formProblem(form({ repo: "recipes" }), NO_GH), "");
});

test("a name of exactly 120 characters is fine", () => {
  assert.equal(formProblem(form({ name: "a".repeat(NAME_MAX) }), OPTIONS), "");
});

test("what Hive sets up follows the form", () => {
  assert.deepEqual(setupSteps(form({ about: "A place for recipes." }), OPTIONS), [
    "The folder, with git started and a first commit (a README and a .gitignore).",
    "The private GitHub repository, with that commit pushed.",
    "The project in Hive, with its goal and a first task from your words. That task may choose the stack and add the first dependencies.",
  ]);
  assert.deepEqual(setupSteps(form({ github: false }), OPTIONS), [
    "The folder, with git started and a first commit (a README and a .gitignore).",
    "The project in Hive. Give it a task when you are ready.",
  ]);
  assert.equal(setupSteps(form(), NO_GH).length, 2);
  assert.equal(setupSteps(form({ about: "   " }), OPTIONS)[2], "The project in Hive. Give it a task when you are ready.");
});

test("the payload carries the repository only with GitHub on", () => {
  assert.deepEqual(payloadOf(form({ about: " A place for recipes. " }), OPTIONS), {
    name: "Recipe box",
    where: "/home/owner/src",
    about: "A place for recipes.",
    github: true,
    repo: "owner/recipe-box",
  });
  assert.deepEqual(payloadOf(form({ github: false, repo: "acme/recipes" }), OPTIONS), { name: "Recipe box", where: "/home/owner/src", github: false });
  assert.deepEqual(payloadOf(form(), NO_GH), { name: "Recipe box", where: "/home/owner/src", github: false });
  assert.deepEqual(payloadOf(form({ repo: "acme/recipes" }), OPTIONS).repo, "acme/recipes");
});

test("the payload's place is a full path without a trailing slash", () => {
  assert.equal(payloadOf(form({ where: "~/src/" }), OPTIONS).where, "/home/owner/src");
  assert.equal(payloadOf(form({ where: " /tmp/work// " }), OPTIONS).where, "/tmp/work");
  assert.equal(payloadOf(form({ where: "/" }), OPTIONS).where, "/");
  assert.equal(payloadOf(form({ name: "  Recipe box " }), OPTIONS).name, "Recipe box");
});

test("the toast names the project and the task its lead starts on", () => {
  assert.equal(doneWords(result({ task: { id: "TASK-014", title: "Build the first version of Recipe box" } })), "Created recipe-box. Its lead agent starts on TASK-014.");
  assert.equal(doneWords(result()), "Created recipe-box.");
});

test("the result heading counts what is left", () => {
  assert.equal(leftWords(result({ notes: ["The repository was not made."] })), "recipe-box is ready. 1 thing left for you.");
  assert.equal(leftWords(result({ notes: ["a", "b"] })), "recipe-box is ready. 2 things left for you.");
});

test("the place is the one the hub offers until the owner names another", () => {
  assert.equal(formOf(emptyDraft(), OPTIONS).where, "/home/owner/src");
  assert.equal(formOf({ ...emptyDraft(), where: "/tmp/work" }, OPTIONS).where, "/tmp/work");
  assert.equal(formOf({ ...emptyDraft(), where: "" }, OPTIONS).where, "");
  assert.equal(formOf(emptyDraft(), undefined).where, "");
  assert.equal(formOf(emptyDraft(), OPTIONS).github, true);
});

test("the issue names the field it is about", () => {
  assert.equal(formIssue(form(), OPTIONS), null);
  assert.equal(formIssue(form({ name: "" }), OPTIONS).field, "name");
  assert.equal(formIssue(form({ name: "食谱" }), OPTIONS).field, "name");
  assert.equal(formIssue(form({ where: "src" }), OPTIONS).field, "where");
  assert.equal(formIssue(form({ about: "a".repeat(ABOUT_MAX + 1) }), OPTIONS).field, "about");
  assert.equal(formIssue(form({ repo: "recipes" }), OPTIONS).field, "repo");
});

test("an empty field is a hint, a wrong one an error", () => {
  assert.equal(formIssue(form({ name: "" }), OPTIONS).missing, true);
  assert.equal(formIssue(form({ where: " " }), OPTIONS).missing, true);
  assert.equal(formIssue(form({ repo: "" }), OPTIONS).missing, true);
  assert.equal(formIssue(form({ name: "食谱" }), OPTIONS).missing, false);
  assert.equal(formIssue(form({ where: "src" }), OPTIONS).missing, false);
  assert.equal(formIssue(form({ repo: "recipes" }), OPTIONS).missing, false);
});

test("the result view lists what is there", () => {
  assert.deepEqual(madeLines(result({ github: { repo: "owner/recipe-box", url: "https://github.com/owner/recipe-box", pushed: false }, goal: true, task: { id: "TASK-014", title: "Build it" } })), [
    "The folder /home/owner/src/recipe-box, with git started and a first commit.",
    "The private repository owner/recipe-box on GitHub. The first commit is not pushed yet.",
    "The project in Hive, with its goal and a first task (TASK-014).",
  ]);
  assert.deepEqual(madeLines(result()), ["The folder /home/owner/src/recipe-box, with git started and a first commit.", "The project in Hive."]);
  assert.equal(madeLines(result({ goal: true }))[1], "The project in Hive, with its goal.");
  assert.equal(madeLines(result({ github: { repo: "owner/recipe-box", url: "", pushed: true } }))[1], "The private repository owner/recipe-box on GitHub, with that commit pushed.");
});

test("no sentence a person reads carries an em dash", () => {
  const words = [
    formProblem(form({ name: "" }), OPTIONS),
    formProblem(form({ name: "食谱" }), OPTIONS),
    formProblem(form({ where: "src" }), OPTIONS),
    repoProblem("x"),
    repoProblem("a_b/c"),
    repoProblem("a/b c"),
    ...setupSteps(form({ about: "x" }), OPTIONS),
    ...setupSteps(form(), NO_GH),
  ];
  for (const w of words) assert.ok(!w.includes("\u2014"), w);
});

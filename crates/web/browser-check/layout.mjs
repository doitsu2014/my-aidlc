// Browser check: how much each page shows, and whether a person can read and use it: size limits, what is in view,
// repeated actions, sideways scroll, contrast, dialog frames and the keyboard, at 1440x900 and 375x812, dark and light.
// Usage: node layout.mjs <screenshot-dir> [part of a screen name]. See README.md.
import fs from "node:fs";
import path from "node:path";
import { check, Hub, main, outDir, pick, picture, press, reportText, scrollsSideways, textOf, until, VIEWPORTS } from "./fixture.mjs";

// The limits. `screens` is the document's height in windows, `controls` counts what can be pressed or filled in the
// page area on desktop. A new feature that breaks one is regrouped; a higher limit needs the hub operator's approval.
const LIMITS = {
  // Plus the answer fields of an open question, which the session decides.
  intent: { desktop: 1.5, narrow: 2.5, controls: 25 },
  monitor: { desktop: 1.5, narrow: 2.5, controls: 30 },
  // One checkbox per row.
  picking: { desktop: 1.5, narrow: 2.5 },
  board: { desktop: 1, narrow: 1.5, controls: 12 },
  busy: { desktop: 1.5, narrow: 2.5, controls: 25 },
  // Plus one link per row.
  table: { desktop: 1.3, narrow: 2.5, controls: 13 },
  task: { desktop: 1, narrow: 1.4, controls: 10 },
  assistant: { desktop: 1, narrow: 2.5, controls: 20 },
  extensions: { desktop: 1, narrow: 1.5, controls: 20 },
  settings: { desktop: 1, narrow: 1.1, controls: 20 },
  dialog: { controls: 13 },
};

// The policy the hub serves. Only its nonce changes; a new page may not need more than this.
const POLICY =
  "default-src 'none'; script-src 'self' 'nonce-' 'wasm-unsafe-eval'; style-src 'self'; connect-src 'self'; img-src blob:; frame-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; require-trusted-types-for 'script'; trusted-types 'none'";

const out = outDir();
const THEMES = ["dark", "light"];
const DIALOG = '[aria-modal="true"]:not(#sidebar)';

/**
 * What each hub holds and its screens, with the checks that follow on the same hub. A screen is
 * `{ name, route, anchor, open, limit, ... }`; see `look`. `serving` runs once the hub answers.
 */
const HUBS = [
  { screens: (hub) => [...intentScreens(hub), ...monitorScreens()], after: [repoFilter, sidebar, dialogKeys] },
  { screens: (hub) => [...taskScreens(hub), ...boardDialogs()] },
  { screens: busyBoard },
  { screens: sampleBoard },
  { screens: extensionScreens, after: [layersKept] },
  { screens: settingsScreens },
  { screens: assistantScreens, serving: assistantSession },
];

/** Every state of the intent page this hub can make, its tabs, its open forms and its two dialogs. */
function intentScreens(hub) {
  const task = hub.task("Sort and export the orders", { hints: ["api"] });
  const both = ["api", "web"];
  // More finished intents than a page of Monitor or a small dialog holds.
  for (let i = 1; i <= 7; i++) hub.intent(`Finished intent ${i}`, "done", { repos: i % 2 ? ["api"] : both, files: { api: ["target/app"] } });
  const all = [];
  const add = (name, id, more = {}) => {
    all.push({ name: `intent-${name}`, route: `/board/intent/${id}`, limit: "intent", ready: '#status h2, [aria-modal="true"]', ...more });
    return id;
  };
  // What a person has to see at once: the panel with its reason and the one primary button.
  const person = { inView: [["#status"], ["#status [role=status]"], ["#status .btn-primary"]], primaries: 1 };
  const long = "The list is sorted by date, and the newest order is first. ".repeat(6);
  const at = (stage, title, runner, { ci, ...more } = {}) => {
    const id = hub.intent(title, stage, { repos: both, task, reports: true, ready: true, policy: "human", pushed: true, ...more });
    if (more.ready !== false) fs.writeFileSync(path.join(hub.dirOf(id), "answers.md"), `# Answers from a person\n\n## plan\n\n- **Which order?** Newest first\n`);
    if (ci !== undefined) hub.pr("api", id, { conclusion: ci });
    if (ci !== undefined) hub.pr("web", id);
    if (runner) hub.runner(id, runner);
    return id;
  };
  const waits = { state: "awaiting_approval" };
  const blocked = (reason) => ({ state: "blocked", reason, log: "I looked at the code.\n".repeat(60) });
  const works = { ready: false, pushed: false };
  const over = { ready: false, policy: undefined };
  // What the two layers add to a stage is in its brief.
  hub.extension("agents", "dtech-aidlc-releaser", "Check the export with an empty list.\n");
  hub.extension("agents", "dtech-aidlc-releaser", "Name the API version in the review.\n", "api");

  const clean = add("approval", at("deploy", "Sort the orders by date", waits, { ci: "SUCCESS" }), person);
  hub.rereport(clean, "deploy", reportText("deploy", "Sort the orders by date", { line: long }));
  add("approval-build", at("build", "Sort them by price", waits, { pushed: false, files: { web: ["notes.txt", "draft.txt"] } }), person);
  const failed = add("ci-failed", at("deploy", "Export the orders as CSV", waits, { ci: "FAILURE" }), person);
  const running = add("ci-pending", at("deploy", "Filter the orders", waits, { ci: "" }), person);
  const unknown = add("ci-unknown", at("deploy", "Search the orders", waits, { ci: "SUCCESS" }), person);
  hub.gh(unknown, false);
  add("no-pr", at("deploy", "Print the orders", waits), person);
  const ended = add("blocked", at("build", "Archive old orders", blocked("session exited 0 without reporting or asking"), works), person);
  add("timed-out", at("build", "Merge two orders", blocked("stage_timeout 30m reached"), works), person);
  add("repos-change", at("build", "Split an order", blocked("Build needs a different repo set: docs is missing"), works), person);
  add("push-refused", at("deploy", "Add a release job", blocked("push refused, the GitHub login has no workflow permission: api: refusing to allow an OAuth App to create or update workflow `.github/workflows/ci.yml` without `workflow` scope"), works), person);
  const asked = add("answers", at("build", "Choose the export format", { state: "needs_input", reason: "questions" }, works), { ...person, extra: 5 });
  hub.ask(asked, "The export can use one of two formats.", [{ id: "format", text: "Which format?", options: ["CSV", "Excel", "PDF", "Text"], multi: false, other: true }]);
  add("paused-gate", at("deploy", "Rename the orders page", { state: "paused" }, { ci: "SUCCESS" }), { ...person, inView: [...person.inView, ["#act-approve"], ["#act-back"], ["#act-reject"]] });
  add("running", at("build", "Show the total", { state: "running", log: "Reading the plan.\n".repeat(80) }, works), { primaries: 0 });
  add("queued", at("build", "Show the tax", { state: "queued" }, works), { primaries: 0 });
  const fresh = add("not-started", hub.intent("Show the discount", "plan", { task }), { inView: person.inView, primaries: 1 });
  // A hub queues a new intent; without a row no runner manages it.
  hub.sql("c.execute('DELETE FROM runner WHERE hub=? AND intent=?', (args[0], args[1]))", hub.dir, fresh);
  const back = add("sent-back", at("test", "Show the shipping cost", null, { pushed: false }), { inView: [["#status"], ["#sent-back-note"]] });
  hub.cli(["back", back, "build", "--note", "Cover the empty list too."]);
  add("done", at("done", "Show the order date", null, over), { primaries: 0 });
  const merged = (name, end, title, more = {}) => {
    const id = add(name, at(end, title, null, { ...over, repos: ["api"] }), more);
    hub.pr("api", id, { state: "MERGED", conclusion: "FAILURE" });
    return id;
  };
  merged("merged-failing", "done", "Show the buyer", person);
  merged("merged-extension-error", "maintain", "Show the seller", { ...person, inView: [...person.inView, ["#status [role=alert]"]] });
  // An empty file conflicts with nothing else than its own stage.
  hub.extension("templates", "maintain", " \n");
  merged("follow-up", "closed", "Show the invoice", { inView: [["#status"], ["#act-follow-up"]], primaries: 0 });

  const tab = (name, id, extra = {}) => add(`tab-${name}`, id, { open: (page) => page.click(`#tab-${name}`), ...extra });
  for (const name of ["changes", "repos", "log", "history", "telemetry"]) tab(name, failed);
  const agents = ["dtech-aidlc-planner", "dtech-aidlc-builder", "dtech-aidlc-tester"];
  hub.events(Array.from({ length: 120 }, (_, i) => ({ event: "tool.call", trace_id: failed, stage: ["plan", "build", "test"][i % 3], agent: agents[i % 3], model: "sonnet", ms: 1000 * i, outcome: i % 40 ? "ok" : "error" })));
  for (const [i, sid] of ["6f1c02aa", "91b7de10", "c03a5f7e"].entries()) {
    const usage = { input_tokens: 301137 * (i + 1), output_tokens: 22025, cache_read_input_tokens: 2310007, cache_creation_input_tokens: 102555 };
    hub.events([{ event: "session.usage", session_id: sid, checkpoint: "stop", usage_status: "available", usage_record_count: 61, ...usage }]);
  }
  hub.usage([{ session_id: "6f1c02aa", owner: failed, input: 1200, output: 300 }, { session_id: "91b7de10", owner: "(unattributed)", input: 301137, output: 22025 }]);
  const form = (name, id, label, field) => add(`form-${name}`, id, { limit: undefined, open: (page) => press(page, "#status", label), ready: field, inView: [["#status"]] });
  form("back", clean, "Go back…", "#go-back [data-dtech-editor]:not([hidden])");
  form("reject", clean, "Reject…", "#status [data-dtech-editor]:not([hidden])");
  form("anyway", running, "Approve anyway…", "#status [data-dtech-editor]:not([hidden])");
  add("form-back-ci", failed, {
    limit: undefined,
    open: async (page) => {
      await press(page, "#status", "Back to Build with the CI failure…");
      await until(() => page.$eval("#go-back", (f) => f.textContent.includes("The CI failure is in the reason")).catch(() => false), 10000);
    },
    ready: "#go-back [data-dtech-editor]:not([hidden])",
    inView: [["#status"]],
  });
  form("reply", ended, "Reply…", "#answer [data-dtech-editor]:not([hidden])");
  const menu = async (page, label) => {
    await page.click("#intent-more");
    if (label) await press(page, "[role=menu]", label);
  };
  add("menu", failed, { limit: undefined, open: (page) => menu(page), ready: "[role=menu]" });
  // A running Build with images and no report, and a mockup on its Design card.
  const images = at("build", "Show the images", { state: "running" }, works);
  const proof = path.join(hub.dirOf(images), "proof/build");
  fs.mkdirSync(proof, { recursive: true });
  for (let i = 1; i <= 30; i++) fs.writeFileSync(path.join(proof, `board-${i}.png`), picture(i));
  fs.mkdirSync(path.join(hub.dirOf(images), "mockups"));
  fs.writeFileSync(path.join(hub.dirOf(images), "mockups/design-preview.html"), "<h1>Export</h1><button>Export CSV</button>");
  // A running intent opens on its log.
  const build = async (page) => {
    await until(() => page.$("#stage-tab-build:not([disabled])"));
    await page.click("#stage-tab-build");
  };
  const gallery = async (page) => {
    await build(page);
    await until(() => page.$("#gallery-open"));
    await page.click("#gallery-open");
    await until(() => page.$(`${DIALOG} .gallery button`));
  };
  add("images", images, { open: build, ready: ".thumbs img", primaries: 0 });
  // Plus one button per image.
  add("gallery", images, { dialog: true, extra: 24, open: gallery, ready: `${DIALOG} .gallery img` });
  add("gallery-large", images, { dialog: true, open: async (page) => {
    await gallery(page);
    await page.click("#gallery-current-0");
  }, ready: `${DIALOG} .enlarged img` });
  add("mockup", images, { open: async (page) => {
    await until(() => page.$("#stage-tab-design:not([disabled])"));
    await page.click("#stage-tab-design");
    await press(page, "#report", "Preview design-preview.html");
  }, ready: "iframe.mockup", primaries: 0 });
  // The editor in the place of a report, and what a save resets.
  const paused = at("test", "Edit the plan", { state: "paused" }, works);
  const editor = async (page) => {
    await until(() => page.$("#stage-tab-design:not([disabled])"));
    await page.click("#stage-tab-design");
    await until(() => page.$("#file-edit"));
    await page.click("#file-edit");
    await until(() => page.$eval("#file-text", (e) => !!e.shadowRoot).catch(() => false));
  };
  add("edit", paused, { open: editor, ready: "#file-save" });
  add("edit-resets", paused, { dialog: true, open: async (page) => {
    await editor(page);
    await page.click("#file-save");
  }, ready: "#file-consequences" });
  add("wip", clean, { dialog: true, open: (page) => menu(page, "Commit, PR or close…"), ready: "#wip" });
  add("brief", clean, { dialog: true, open: async (page) => {
    await page.click("#report-more");
    await page.click("#brief-open");
  }, ready: `${DIALOG} .modal-bd pre` });
  // Last: the canned answer stays for this intent. A person can still decide without a scroll.
  const unseen = { count: 2, model: "sample-model-1", support: "no" };
  add("images-unseen", clean, { ...person, before: (page) => page.change(`/api/intents/${clean}`, (v) => ({ ...v, task_images: unseen })), ready: "#task-images-unseen" });
  return all;
}

/** The four tabs of Monitor, over the events of the intents above. */
function monitorScreens() {
  const tab = (name, extra = {}) => ({ name: `monitor-${name}`, route: "/monitor", limit: "monitor", open: (page) => page.click(`#tab-${name}`), ready: "#intents tbody tr", ...extra });
  const pick = async (page) => {
    await page.click("#tab-intents");
    await page.waitForSelector("#pick-start");
    await page.click("#pick-start");
  };
  const showsOnly = (page, selector) => page.$$eval("[role=tabpanel]", (all, s) => all.filter((p) => p.checkVisibility()).length === 1 && !!document.querySelector(s)?.checkVisibility(), selector);
  const opens = (selector) => async (page, what) => check("AC2", await showsOnly(page, selector), `${what}: only its own panel is open`);
  return [
    tab("overview", { inView: [["#tiles"], ["#chart"]], more: opens("#agents") }),
    tab("intents", {
      more: async (page, what) => {
        await opens("#intents")(page, what);
        while (await page.$eval("#intents-next", (b) => !b.disabled)) await page.click("#intents-next");
        const last = await page.$$eval("#intents tbody tr", (all) => all.map((r) => r.textContent));
        check("AC32", last.slice(-2).join().includes("(unattributed)"), `${what}: the last page closes with the usage that has no intent`);
      },
    }),
    tab("events", { more: opens("#events") }),
    tab("sessions", { more: opens("#sessions") }),
    tab("timeline", {
      open: async (page) => {
        await page.click("#tab-intents");
        await page.waitForSelector("#intents tbody tr td:nth-child(5)");
        await page.click("#intents tbody tr td:nth-child(5)");
      },
      ready: "#timeline:not([hidden])",
      more: opens("#timeline"),
    }),
    tab("pick", { limit: "picking", open: pick, ready: "#pick-all" }),
    tab("remove", {
      open: async (page) => {
        await pick(page);
        await page.click("#pick-all");
        await page.click("#remove-intents");
      },
      dialog: true,
      ready: "#remove-confirm",
    }),
  ];
}

/** AC7: one repo filter in the app, and all four tabs of Monitor follow it. */
async function repoFilter(hub) {
  const page = await hub.page(1440, 900);
  for (const route of ["/board", "/settings", "/board/extensions"]) {
    await hub.open(page, route);
    check("AC7", (await page.$$('#repo, select[aria-label="Repo"]:not([hidden])')).length === 0, `${route}: no repo filter`);
  }
  await hub.open(page, "/monitor");
  await until(() => page.$("#intents tbody tr"));
  check("AC7", (await page.$$("#repo")).length === 1, "/monitor: one repo filter");
  const repo = await page.$eval("#repo", (s) => [...s.options].find((o) => o.value)?.value);
  page.sent.length = 0;
  page.asked = [];
  page.on("request", (r) => page.asked.push(r.url()));
  await page.select("#repo", repo);
  const column = () => page.$$eval("#intents-repo, #events-repo", (all) => all.length);
  check("AC7", await until(async () => (await column()) === 0), "one repo: Intents and Events drop the Repo column");
  check("AC7", !!(await until(() => ["events", "usage"].every((p) => page.asked.some((u) => u.includes(`/api/${p}?`) && u.includes(`root=${repo}`))))), "one repo: the tiles, events, sessions and usage are asked for that repo only");
  await page.click("#tab-sessions");
  check("AC7", (await page.$eval("#repo", (s) => s.value)) === repo, "the filter stays while the tabs change");
  await page.select("#repo", "");
  check("AC7", await until(async () => (await column()) === 2), "All repos shows the column again");
  // A chart that was hidden while the window changed fits its place again.
  await page.setViewport({ width: 1100, height: 900 });
  await page.click("#tab-overview");
  check("AC8", await until(() => page.$eval("#chart", (c) => Math.abs(c.getBoundingClientRect().width - c.parentElement.clientWidth) < 2 && c.width > 100)), "the activity chart fills its card after a tab change");
  await page.click("#errors-show");
  check("AC8", (await until(() => page.$eval("#events", (e) => e.checkVisibility()))) && (await page.$eval("#f-outcome", (s) => s.value)) === "error", "Show on the Errors tile opens the errors");
  await page.close();
}

/** The sidebar and the phone's drawer: they never scroll, and hold the pages, the theme and nothing else. */
async function sidebar(hub) {
  // One more each for the Assistant page, approved by the hub operator on 2026-12-25.
  for (const [size, width, height, most] of [["desktop", 1440, 900, 7], ["narrow", 375, 812, 8]]) {
    const page = await hub.page(width, height);
    await hub.open(page, "/monitor");
    if (size === "narrow") {
      await page.click("#nav-open");
      await until(() => page.$eval("#drawer-close", (b) => b.checkVisibility({ visibilityProperty: true })));
    }
    await page.screenshot({ path: path.join(out, `sidebar-${size}.png`) });
    const n = await page.evaluate(controls, "#sidebar");
    check("AC2", n.length <= most, `sidebar ${size}: ${n.length} controls, limit ${most}`);
    check("AC2", await page.$eval("#sidebar", (s) => s.scrollHeight <= s.clientHeight), `sidebar ${size}: it does not scroll`);
    await page.close();
  }
}

/** The Board without tasks, Monitor without events and on a machine without repos. */
async function emptyHub() {
  const hub = new Hub();
  try {
    await hub.serve();
    const page = await hub.page(1440, 900);
    await hub.open(page, "/board");
    check("AC2", (await textOf(page, "main")).includes("No tasks. Create the first one with + New task.") && !(await page.$("#needs")), "no tasks: the Board says how to start");
    await page.screenshot({ path: path.join(out, "board-empty.png") });
    const stop = await page.change("/api/events", (v) => ({ ...v, events: v.events.map((e) => ({ ...e, ts: "2020-01-01T00:00:00Z" })).concat({ event: "seed", ts: "2020-01-01T00:00:00Z", trace_id: "", outcome: "ok" }) }));
    await hub.open(page, "/monitor");
    check("AC8", await until(() => page.$eval("#range-empty", (e) => e.checkVisibility())), "no events in the range: Overview says so (canned answer)");
    await page.screenshot({ path: path.join(out, "monitor-no-events.png") });
    await page.click("#tab-sessions");
    check("AC8", await page.$eval("#no-sessions", (e) => e.checkVisibility() && e.textContent.includes("No sessions in this range")), "and Sessions too (canned answer)");
    stop();
    const none = await page.change("/api/settings/registry", (v) => ({ ...v, roots: [] }));
    await hub.open(page, "/monitor");
    check("AC8", (await until(() => page.$eval("#no-repos", (e) => e.checkVisibility()))) && !(await page.$eval("#tiles", (e) => e.checkVisibility())), "no repos: only the way to register one (canned answer)");
    await page.screenshot({ path: path.join(out, "monitor-no-repos.png") });
    none();
  } finally {
    await hub.close();
  }
}

const DESCRIPTION = "Buyers cannot see which orders were cancelled. Show the status and page the list.";
const KINDS = ["bug", "story", "feature"];

/** `n` tasks without intents. */
const plainTasks = (hub, n) => Array.from({ length: n }, (_, i) => hub.task(`Sample task ${i + 1}`, { type: KINDS[i % 3], hints: ["web"], description: DESCRIPTION }));

/** A task of the Board with one intent at `stage`, whose runner row is `runner`. Returns the intent's id. */
function activeTask(hub, i, title, intent, stage, runner, more = {}) {
  const task = hub.task(title, { type: KINDS[i % 3], hints: ["api", "web"], description: DESCRIPTION });
  const id = hub.intent(intent, stage, { task, repos: ["api", "web"], reports: true, ...more });
  if (runner) hub.runner(id, runner);
  return id;
}

/** 11 New and 5 Active tasks, 4 intents that need a person. */
function busyBoard(hub) {
  const gate = { ready: true, policy: "human", pushed: true };
  const waits = { state: "awaiting_approval" };
  const refused = "push refused, the GitHub login has no workflow permission: api: refusing to allow an OAuth App to create or update workflow `.github/workflows/ci.yml` without `workflow` scope";
  activeTask(hub, 0, "Orders list shows cancelled orders", "Session ended early", "build", { state: "blocked", reason: "session exited 0 without reporting or asking" });
  activeTask(hub, 1, "Fix the login loop", "Push refused", "deploy", { state: "blocked", reason: refused });
  const failed = activeTask(hub, 2, "Speed up the build", "CI fails on the PR", "deploy", waits, gate);
  hub.pr("api", failed, { conclusion: "FAILURE" });
  activeTask(hub, 3, "Page the invoices", "Approve the test report", "test", waits, gate);
  activeTask(hub, 4, "Rename orders to purchases", "Build is running", "build", { state: "running" });
  plainTasks(hub, 11);
  const needs = { inView: [["#needs", "AC4"], ["main .btn-primary", "AC4"]], ready: "#needs" };
  return [
    { name: "board-busy", route: "/board", limit: "busy", tall: ["#needs", { desktop: 220, narrow: 460 }], ...needs, more: phoneColumns },
    { name: "board-needs-all", route: "/board", open: (page) => press(page, "#needs", "+1 more"), ...needs },
  ];
}

/** On a phone the Board shows one column, which its switch picks. */
async function phoneColumns(page, what, size) {
  const shown = () => page.$$eval(".kanban > .col", (all) => all.filter((c) => c.checkVisibility()).map((c) => c.ariaLabel).join());
  if (size === "desktop") return check("AC2", (await shown()) === "New,Active,Done", `${what}: three columns`);
  check("AC2", (await shown()) === "Active", `${what}: only the Active column`);
  await press(page, "main [role=group]", "New");
  check("AC2", await until(async () => (await shown()) === "New"), `${what}: the switch shows New`);
}

/** The Board of the intent's sample: 2 New, 3 Active, 11 Done, nothing to decide; as columns and as a table. */
function sampleBoard(hub) {
  for (const id of plainTasks(hub, 11)) hub.cli(["task", "done", id]);
  activeTask(hub, 0, "Page the invoices", "Show ten invoices", "test", { state: "running" });
  activeTask(hub, 1, "Speed up the build", "Cache the crates", "build", { state: "queued" });
  activeTask(hub, 2, "Rename orders to purchases", "Rename the page", "design", { state: "paused" });
  plainTasks(hub, 2);
  // 16 rows.
  const table = { route: "/board", limit: "table", extra: 16, open: (page) => page.click("#view-table"), ready: "#task-table tbody tr" };
  return [
    { name: "board-sample", route: "/board", limit: "board", ready: ".tcard", inView: [["main .btn-primary", "AC4"]] },
    { name: "board-table", ...table },
    { name: "board-table-filters", ...table, limit: undefined, open: async (page, size) => {
      await page.click("#view-table");
      if (size === "narrow") await page.click("#filter-more");
      await page.type("#filter-text", "zebra");
    }, ready: "#table-empty" },
  ];
}

/** A task in each of its states, its two forms, and each step of Delete. */
function taskScreens(hub) {
  const task = (title) => hub.task(title, { type: "bug", hints: ["api", "web"], description: DESCRIPTION });
  const open = task("Orders list shows cancelled orders");
  const id = hub.intent("Session ended early", "build", { task: open, repos: ["api", "web"], reports: true, files: { api: ["notes.txt", "target/app"] } });
  hub.runner(id, { state: "blocked", reason: "session exited 0 without reporting or asking" });
  hub.usage([{ session_id: "6f1c02aa", owner: id, input: 1204551, output: 88102 }]);
  const empty = task("Clean up the orders page");
  const [ready, finished] = ["Ship the export", "Ship the filter"].map((title) => {
    const t = task(title);
    for (const n of [1, 2]) {
      const id = hub.intent(`${title} ${n}`, "done", { task: t, repos: ["api"] });
      // The hub queued it when it was new; no run of a finished intent waits.
      hub.sql("c.execute('DELETE FROM runner WHERE hub=? AND intent=?', (args[0], args[1]))", hub.dir, id);
    }
    return t;
  });
  hub.cli(["task", "done", finished]);
  const add = (name, id, more = {}) => ({ name: `task-${name}`, route: `/board/task/${id}`, limit: "task", ready: "main .facts", inView: [["main .btn-primary", "AC4"]], primaries: 1, ...more });
  const menu = async (page, label) => {
    await page.click("#task-more");
    await press(page, "[role=menu]", label);
  };
  const form = (name, more) => add(name, open, { limit: undefined, dialog: true, ...more });
  const remove = (name, ready, more) => form(`delete-${name}`, { ready, ...more });
  const confirm = async (page) => {
    await menu(page, "Delete");
    await until(() => page.$("#task-delete-confirm"));
    await page.click("#task-delete-confirm");
  };
  /** A step that this hub cannot repeat: the answer to `method` on `end` is canned. */
  const canned = (name, ready, method, end, answer, act, more = {}) => {
    let stop;
    const open = async (page) => {
      stop = await answer(page, method, end);
      await act(page);
    };
    return remove(name, ready, { open, after: () => stop(), ...more });
  };
  const kept = { intents: [{ id, repos: [{ name: "api", removed: true }, { name: "web", error: "web: could not delete `/srv/sample-hub/.dtech-aidlc/worktrees/.trash/x/web`: Permission denied" }] }], closed: [id], warnings: [] };
  const refused = { refused: { message: "`web` is used as a base clone inside a worktree." } };
  const reply = (body) => (page, method, end) => page.reply(method, end, 200, body);
  return [
    add("open", open),
    add("empty", empty),
    add("ready", ready),
    add("finished", finished, { primaries: 0, inView: [["#task-more", "AC4"]] }),
    add("menu", open, { limit: undefined, open: (page) => page.click("#task-more"), ready: "[role=menu]" }),
    form("add-intent", { open: (page) => press(page, "main", "+ Add intent") }),
    form("edit", { open: (page) => menu(page, "Edit"), ready: `${DIALOG} .cm-content, ${DIALOG} .ed` }),
    form("edit-images", {
      open: async (page) => {
        await menu(page, "Edit");
        await pick(page, "#description-images", hub.png("export-phone.png"));
        await until(async () => (await textOf(page, "#description-notice")).startsWith("1 of 10"));
        await press(page, ".desc-bar", "Preview");
      },
      ready: "#description-preview img",
    }),
    remove("plan", "#task-delete-confirm", { open: (page) => menu(page, "Delete") }),
    remove("losses", "#task-delete-ack", { open: confirm }),
    // It has no buttons while files are deleted.
    canned("progress", "#task-delete-progress", "POST", "/delete", async (page, method, end) => (await page.hold(end, method)).stop, confirm, { dialog: "no buttons" }),
    canned("partial", "#task-delete-result", "POST", "/delete", reply(kept), confirm),
    canned("refused", "#task-delete-refused", "GET", "/deletion", reply(refused), (page) => menu(page, "Delete")),
  ];
}

/** The three layers of a file, a file whose layers conflict, a hub without the open file, and the wizard. */
function extensionScreens(hub) {
  const design = "## Accessibility considerations\nHow the design meets WCAG AA.\n";
  hub.extension("templates", "design", design);
  hub.extension("templates", "design", "## Data\nWhich tables change.\n", "web");
  // The same heading in two layers.
  hub.extension("templates", "deploy", "## Rollout\nWho publishes.\n");
  hub.extension("templates", "deploy", "## Rollout\nHow to undo it.\n", "api");
  const add = (name, more = {}) => ({ name: `extensions-${name}`, route: "/board/extensions", limit: "extensions", ready: "#ext-tab-hub", ...more });
  const tab = (key) => async (page) => {
    await page.waitForSelector(`#ext-tab-${key}`);
    await page.click(`#ext-tab-${key}`);
  };
  const conflict = async (page, what, size) => {
    const marked = await page.$$eval(size === "desktop" ? ".tree li button" : ".tree option", (all) => all.filter((e) => e.textContent.includes("conflict")).map((e) => e.textContent.trim().split(/[ ·]|conflict/)[0]));
    check("AC32", marked.join() === "deploy", `${what}: deploy is marked as a conflict (${marked})`);
    const lists = await page.$$eval(".tree ul, .tree select", (all) => all.filter((e) => e.checkVisibility()).length);
    check("AC2", lists === 1, `${what}: the files are listed once`);
  };
  return [
    add("hub", { ready: ".ed [data-dtech-editor]:not([hidden])", inView: [["main .btn-primary", "AC4"]], primaries: 1, more: conflict }),
    add("standard", { open: tab("standard"), primaries: 0 }),
    add("repo", { open: tab("repo"), primaries: 0 }),
    add("agents", { open: async (page) => {
      await page.waitForSelector("#ext-tab-hub");
      await press(page, ".tree", "Agents 7");
    } }),
    add("conflict", { open: async (page, size) => {
      await page.waitForSelector("#ext-tab-hub");
      if (size === "desktop") await page.evaluate(() => [...document.querySelectorAll(".tree li button")].find((b) => b.textContent.startsWith("deploy")).click());
      else await page.evaluate(() => {
        const s = [...document.querySelectorAll(".tree select")].find((x) => x.checkVisibility());
        s.value = "deploy";
        s.dispatchEvent(new Event("change", { bubbles: true }));
      });
    }, ready: "main .callout.err li", limit: undefined }),
    add("wizard", { open: (page) => press(page, "main", "Expand wizard"), dialog: true, ready: `${DIALOG} .ed`, limit: undefined }),
  ];
}

/** The chosen repo stays while the layer and the file change, and an unsaved hub draft stays while the layer changes. */
async function layersKept(hub) {
  const page = await hub.page(1440, 900);
  await hub.open(page, "/board/extensions");
  await page.waitForSelector(".ed [data-dtech-editor]:not([hidden])");
  await page.evaluate(() => document.querySelector(".ed [data-dtech-editor]").shadowRoot.querySelector(".cm-content").focus());
  await page.keyboard.type("Draft one. ");
  const brief = () => textOf(page, ".brief");
  check("AC8", await until(async () => (await brief()).includes("Draft one.")), "Hub tab: the resolved brief follows the unsaved draft");
  await page.click("#ext-tab-repo");
  await page.select("#ext-repo", "web");
  check("AC8", await until(async () => (await brief()).includes("Which tables change.") && (await brief()).includes("Draft one.")), "Repo tab: the brief of the chosen repo, with the unsaved draft");
  await page.click("#ext-tab-standard");
  check("AC8", await until(async () => !(await brief()).includes("Which tables change.")), "Standard tab: the hub's brief");
  await page.click("#ext-tab-hub");
  check("AC8", await page.evaluate(() => document.querySelector(".ed [data-dtech-editor]").shadowRoot.querySelector(".cm-content").textContent.includes("Draft one.")), "the draft is still in the editor");
  await page.evaluate(() => [...document.querySelectorAll(".tree li button")].find((b) => b.textContent.startsWith("deploy")).click());
  await until(() => page.$eval("main .callout.err", (e) => e.checkVisibility()).catch(() => false));
  await page.click("#ext-tab-repo");
  check("AC8", (await page.$eval("#ext-repo", (s) => s.value)) === "web", "another file: the chosen repo stays");
  check("AC16", page.problems.length === 0, `extensions: no script error ${page.problems.join("; ")}`);
  await page.close();
}

const REPLY = `Three runs failed this week.

## Failed runs

| Intent | Stage | Ended | Reason | Session |
|---|---|---|---|---|
| export-the-orders-as-csv | build | 25 Dec, 09:12 | export test timed out after 30 s | 6f1c02aa |
| rename-orders | deploy | 23 Dec, 11:05 | push refused, no workflow permission | c03a5f7e |

\`\`\`bash
EXPORT_ROWS=10000 cargo test --test export -- --nocapture --test-threads=1 large_report_is_exported_in_time
\`\`\`

- The query reads all rows first.
- The limit is in \`api/tests/export.rs\`.`;

/**
 * The Assistant: a new chat, a long one, proposals in every state, a failed reply, a permission prompt, a message that
 * waits, the question before a session ends, memory with resources, Terminal view, and eight older chats in the list.
 */
function assistantScreens(hub) {
  const add = (name, ready, more = {}) => ({ name: `assistant-${name}`, route: "/assistant", limit: "assistant", ready, inView: [["#assistant-text"], ["#assistant-send"]], ...more });
  // By its title: the newest chat is not always the same one.
  const shows = (title) => (page) =>
    until(() => page.evaluate((title) => {
      const row = [...document.querySelectorAll(".chat-row")].find((r) => r.querySelector("span").textContent === title);
      if (row?.ariaCurrent !== "true") row?.click();
      return row?.ariaCurrent === "true";
    }, title), 1500);
  /** Changes what the hub says, until the next screen that does so. Only one card waits then, as in the approved screens. */
  const says = (edit, facts = false) => async (page) => {
    for (const stop of page.says ?? []) stop();
    page.says = [await page.change("/api/assistant", edit), await page.change("/api/assistant/memory", (v) => ({ ...v, entries: v.entries.filter((m) => facts || m.state === "saved") }))];
  };
  const talk = (v) => ({ ...v, proposals: [], messages: v.messages.slice(0, 2) });
  const memory = (button) => async (page) => {
    await page.click("#chat-details");
    await page.click(`#memory-${button}`);
  };
  hub.sql(`
for text in ("Release only when no session runs.", "The export has to stay fast with large reports."):
    c.execute("INSERT INTO assistant_memory(hub,state,text,at_ms) VALUES(?,'saved',?,1)", (args[0], text))`, hub.dir);
  const said = (role, text, state) => ({ role, text, state: state ?? "done" });
  for (let i = 8; i > 0; i--) hub.chat(`Older question ${i}`, { minutes: 1440 * i, messages: [said("person", `Older question ${i}`), said("assistant", "One gate waits.")] });
  hub.chat("Which runs failed?", { minutes: 5, messages: [said("person", "Which runs failed?"), said("assistant", REPLY), said("person", "And why?"), said("assistant", "The query is slow.")] });
  const task = { kind: "create_task", title: "Export times out on large reports", type: "bug", repo_hints: ["api"], description: "Export stops after 30 s." };
  hub.chat("Plan the work", {
    minutes: 4,
    messages: [said("person", "Plan the work")],
    proposals: [
      { state: "done", action: task, result: "t-0021" },
      { state: "dismissed", action: { kind: "edit_task", task: "t-0019", title: "Export in the background" } },
      { state: "expired", action: { kind: "pause", intent: "page-the-invoices" } },
      { state: "failed", action: { kind: "run", intent: "rename-orders" }, error: "the intent is already running" },
      { state: "claimed", action: { kind: "retry", intent: "export-the-orders-as-csv" } },
    ],
  });
  hub.chat("Look at the failed run", { minutes: 3, messages: [said("person", "Look at the failed run"), said("assistant", "I looked at the first run.\n\nThe AI call failed: 529 overloaded", "failed")] });
  const details = async (page) => {
    await page.click("#chat-details");
    // The pictures show no real machine.
    await until(() => page.evaluate(() => document.querySelector("#resources")?.textContent.includes("hub-host")));
  };
  return [
    add("proposals", '[id^="proposal-"]', { before: says((v) => v) }),
    add("fact", '[id^="fact-"]', { before: says((v) => ({ ...v, proposals: [] }), true) }),
    // Two replies and one code block have a copy button each; these grow with the chat.
    add("long", ".md-copy", { before: says((v) => v), open: shows("Which runs failed?"), extra: 3 }),
    add("decided", ".proposal.unknown", { open: shows("Plan the work") }),
    add("failed", ".msg-failed", { open: shows("Look at the failed run") }),
    add("details", ".memory-row", { open: async (page) => { await shows("Which runs failed?")(page); await details(page); }, before: (page) => page.change("/api/resources", (v) => ({ ...v, host: "hub-host" })) }),
    add("switch", "#chat-notice .callout", { before: says(talk), open: (page) => page.click("#chat-new") }),
    add("terminal", "#terminal-view[data-state=session] iframe", { inView: undefined, open: (page) => press(page, "main", "Terminal view") }),
    // Canned answers: one session cannot be in all these states.
    add("permission", '[id^="prompt-"]', { before: says((v) => ({ ...talk(v), busy: v.session, permission: PERMISSION })) }),
    add("queued", "#assistant-stop", { before: says((v) => ({ ...talk(v), busy: v.session, messages: [...talk(v).messages, WAITS] })) }),
    add("new", ".chat-prompt", { primaries: 1, before: says((v) => ({ ...v, messages: [], proposals: [] })) }),
    add("images", ".chat-form .img-thumb img", {
      before: says(talk),
      open: (page) => pick(page, "#assistant-images", hub.png("board.png"), hub.png("wide.png", 2400, 600), path.join(hub.tmp, "claude.mode")),
      more: async (page, what) => check("AC9", await until(() => page.$("#assistant-refused")), `${what}: the file that is no image is named`),
    }),
    add("memory", `${DIALOG} textarea`, { limit: undefined, inView: undefined, dialog: true, open: memory("add") }),
    add("clear", `${DIALOG} .btn-danger`, { limit: undefined, inView: undefined, dialog: true, open: memory("clear") }),
  ];
}

const PERMISSION = { id: "p", tool: "Bash", text: "find ~/app/logs -name '*.log' -mtime +30 -delete", folder: "~/.dtech-aidlc/assistant", marked: false, answerable: true, message: null, at_ms: Date.now() };
const WAITS = {
  id: 999, role: "person", state: "done", text: "And the invoices?", at_ms: Date.now(), images: [], delivery: "waiting", late_stop: false, image_opened: null, from_terminal: false,
  reason: { code: "waiting", message: "Waiting. Claude gets it when this reply is finished. Stop gives it back to you." },
};

/** The session of the Assistant's screens, with a task and a fact that wait for a person. */
async function assistantSession(hub) {
  const chat = await hub.live();
  for (const text of ["Make a task for it", "Remember this"]) {
    await hub.api("/api/assistant/messages", { text });
    const came = await until(async () => {
      const now = (await hub.api(`/api/assistant?chat=${chat}`)).body;
      return !now.busy && now.messages.at(-1)?.role === "assistant" && now.messages.at(-2).text === text;
    });
    if (!came) throw new Error(`no reply to "${text}"`);
  }
}

/** The nine sections of Settings, each opened by its link, and the forms that open on demand. */
function settingsScreens() {
  const add = (key, ready, more = {}) => ({
    name: `settings-${key}`, route: "/settings", anchor: key, limit: "settings", ready,
    more: async (page, what, size) => {
      const open = await page.$$eval("[role=tab][aria-selected=true]", (all) => all.map((t) => t.id).join());
      const inRow = await page.$eval("[role=tab][aria-selected=true]", (t) => {
        const r = t.getBoundingClientRect();
        return r.left >= 0 && r.right <= innerWidth;
      });
      check("AC14", open === `tab-${key}` && inRow, `${what}: the link opens the section`);
      await more.also?.(page, what, size);
    },
    ...more,
  });
  const form = (key, name, ready, more) => ({ ...add(key, ready, { limit: undefined, more: undefined, ...more }), name: `settings-${name}` });
  const dirty = async (page, what) => {
    const bar = () => page.$eval("#settings-panel", (p) => ["Unsaved changes", "Discard", "Save"].every((t) => p.textContent.includes(t)));
    check("AC32", await bar(), `${what}: Unsaved changes, Discard and Save`);
    await press(page, "#settings-panel", "Discard");
    check("AC32", await until(async () => !(await bar())), `${what}: Discard takes the change back`);
  };
  return [
    add("access", "#token-masked"),
    add("registry", "#registry tbody tr"),
    add("tools", "#hub-tools tbody tr", { also: longPaths }),
    add("general", "#settings-panel input"),
    add("repos", "#hub-repos tbody tr td"),
    add("workflow", "#policy-preview"),
    add("agents", "#hub-agents tbody tr"),
    add("github", "#hub-github select"),
    add("ai", "#hub-ai tbody tr"),
    form("workflow", "workflow-edited", "#settings-panel .btn-primary", { limit: "settings", more: dirty, open: async (page) => {
      await page.waitForSelector("#policy-preview");
      await page.click('[aria-label="build: a person approves"]');
    } }),
    form("repos", "repos-add", "#repo-name", { open: async (page) => {
      await page.waitForSelector("#repo-add");
      await page.click("#repo-add");
    } }),
    form("repos", "repos-menu", "#hub-repos [role=menu]:not([hidden])", { open: async (page) => {
      await page.waitForSelector('[aria-label="More for web"]');
      await page.click('[aria-label="More for web"]');
    } }),
    form("agents", "agents-menu", "#hub-agents [role=menu]:not([hidden])", { open: async (page) => {
      await page.waitForSelector("#hub-agents .more");
      await page.click("#hub-agents .more");
    } }),
    form("ai", "ai-dialog", `${DIALOG} select`, { dialog: true, open: async (page) => {
      await page.waitForSelector("#hub-ai tbody tr");
      await press(page, "#hub-ai", "Add profile…");
      await page.waitForSelector(`${DIALOG} select`);
      await page.select(`${DIALOG} select`, "endpoint");
    } }),
    form("ai", "ai-options", "#option-images select", { dialog: true, open: async (page) => {
      await page.waitForSelector("#hub-ai tbody tr");
      await page.click("#hub-ai .more");
      await press(page, "#hub-ai [role=menu]:not([hidden])", "Reasoning and images");
    } }),
  ];
}

/** On a phone a tool's name keeps to one line, and all of its path can be read: by touch and with the keyboard. */
async function longPaths(page, what, size) {
  if (size === "desktop") return;
  const wrapped = await page.$$eval("#hub-tools td:first-child > b", (all) => all.filter((b) => {
    const text = document.createRange();
    text.selectNodeContents(b);
    return text.getClientRects().length !== 1;
  }).map((b) => b.textContent));
  check("AC2", wrapped.length === 0, `${what}: each tool's name is on one line ${wrapped}`);

  const onPath = () => page.evaluate(() => {
    const e = document.activeElement;
    return e.matches("#hub-tools .tool-path") && e.scrollWidth > e.clientWidth;
  });
  await page.focus("#tab-tools");
  for (let i = 0; i < 15 && !(await onPath()); i++) await page.keyboard.press("Tab");
  const reached = await onPath();
  check("AC19", reached && (await page.evaluate(focusShows)), `${what}: Tab reaches a long path and shows it`);
  if (!reached) return;
  await page.keyboard.press("ArrowRight");
  check("AC19", await until(() => page.evaluate(() => document.activeElement.scrollLeft > 0), 3000), `${what}: ArrowRight scrolls the path`);

  // The position alone does not prove that a person sees the end.
  const box = await page.evaluateHandle(() => document.activeElement);
  await until(() => box.evaluate((e) => {
    e.scrollLeft = e.scrollWidth;
    return e.scrollLeft + e.clientWidth >= e.scrollWidth - 1;
  }));
  await page.screenshot({ path: path.join(out, `settings-tools-path-end-${what.split(" ").slice(0, 2).join("-")}.png`) });
  const painted = await box.screenshot();
  await box.evaluate((e) => (e.style.color = "transparent"));
  check("R5", !Buffer.from(painted).equals(Buffer.from(await box.screenshot())), `${what}: the end of the path is painted`);
}

/** The Board's other dialogs. */
function boardDialogs() {
  return [
    {
      name: "new-task",
      route: "/board",
      open: (page) => press(page, "main", "+ New task"),
      dialog: true,
      ready: `${DIALOG} .cm-content, ${DIALOG} .ed`,
    },
    { name: "palette", route: "/board", open: (page) => page.click("#palette-open"), dialog: "#palette-input", ready: "[role=option]" },
    { name: "shortcuts", route: "/board", open: (page) => page.keyboard.press("?"), dialog: true },
  ];
}

await main(async () => {
  // A part of a name picks the screens to look at, for work on one page.
  const [only] = process.argv.slice(3);
  for (const { screens, serving, after = [] } of HUBS) {
    const hub = new Hub();
    try {
      const all = screens(hub).filter((s) => !only || s.name.includes(only));
      if (!all.length) continue;
      await hub.serve();
      await serving?.(hub);
      for (const route of new Set(all.map((s) => s.route.split("#")[0]))) {
        const policy = (await fetch(hub.origin + route)).headers.get("content-security-policy");
        check("AC16", policy?.replace(/'nonce-[^']+'/, "'nonce-'") === POLICY, `${route}: the security policy did not change`);
      }
      for (const [size, width, height] of VIEWPORTS) {
        for (const theme of THEMES) {
          const page = await hub.page(width, height, theme);
          for (const screen of all) await look(hub, page, screen, size, theme);
          check("AC16", page.problems.length === 0, `${size} ${theme}: no script error or policy message ${page.problems.join("; ")}`);
          await page.close();
        }
      }
      if (!only) for (const run of after) await run(hub);
    } finally {
      await hub.close();
    }
  }
  if (!only) await emptyHub();
});

/** Opens a screen, saves its picture and runs every check that applies to it. */
async function look(hub, page, screen, size, theme) {
  const what = `${size} ${theme} ${screen.name}`;
  await screen.before?.(page);
  await hub.open(page, screen.route, screen.anchor);
  if (screen.open) await screen.open(page, size);
  if (screen.ready && !(await until(() => page.$(screen.ready), 10000))) throw new Error(`${what}: ${screen.ready} is not there`);
  if (screen.dialog && !(await until(() => page.$(DIALOG)))) throw new Error(`${what}: no dialog`);
  await page.evaluate(() => Promise.all(document.getAnimations().filter((a) => a.effect.getTiming().iterations !== Infinity).map((a) => a.finished)));
  await page.screenshot({ path: path.join(out, `${screen.name}-${size}-${theme}.png`) });
  const root = screen.dialog ? DIALOG : "#sidebar, main";
  const dim = await page.evaluate(contrast, root);
  check("AC18", dim.length === 0, `${what}: all text can be read ${dim.slice(0, 4).join("; ")}`);
  check("AC17", !(await scrollsSideways(page)), `${what}: no sideways scroll`);
  if (screen.dialog) {
    await dialog(page, screen, what);
    return screen.after?.();
  }
  const n = await page.evaluate(controls, "main");
  const limit = LIMITS[screen.limit];
  if (limit) {
    const tall = await page.evaluate(() => document.documentElement.scrollHeight / innerHeight);
    check("AC2", tall <= limit[size] + 0.005, `${what}: ${tall.toFixed(2)} screens, limit ${limit[size]}`);
    const most = (limit.controls ?? Infinity) + (screen.extra ?? 0);
    if (size === "desktop" && most < Infinity) check("AC2", n.length <= most, `${what}: ${n.length} controls, limit ${most}${n.length > most ? `: ${n.join(", ")}` : ""}`);
  }
  const twice = await page.evaluate(repeats, "main");
  check("AC6", twice.length === 0, `${what}: no action is offered twice ${twice.slice(0, 4).join("; ")}`);
  if (screen.primaries !== undefined) {
    const n = await page.$$eval("main .btn-primary", (all) => all.filter((b) => b.checkVisibility()).length);
    check("AC3", n === screen.primaries, `${what}: ${n} primary buttons, expected ${screen.primaries}`);
  }
  for (const [selector, ac = "AC3"] of size === "desktop" ? (screen.inView ?? []) : []) {
    check(ac, await page.evaluate(inView, selector), `${what}: ${selector} is in view`);
  }
  if (screen.tall) {
    const [selector, most] = screen.tall;
    const px = await page.$eval(selector, (e) => Math.round(e.getBoundingClientRect().height));
    check("AC2", px <= most[size], `${what}: ${selector} is ${px} px high, limit ${most[size]}`);
  }
  if (screen.more) await screen.more(page, what, size);
}

/** AC20: the frame of the open dialog. */
async function dialog(page, screen, what) {
  const f = await page.evaluate((d) => {
    const at = (e) => e?.getBoundingClientRect();
    const all = document.querySelectorAll(d);
    const el = [...all].at(-1);
    const [box, foot, body] = [at(el), at(el.querySelector(".modal-ft")), el.querySelector(".modal-bd")];
    const inside = (b) => b.top >= 0 && b.left >= 0 && b.bottom <= innerHeight && b.right <= innerWidth;
    return {
      fits: inside(box),
      height: Math.round(box.height),
      foot: foot ? inside(foot) && foot.bottom <= box.bottom + 1 : null,
      cut: body ? body.scrollHeight > body.clientHeight + 1 && getComputedStyle(body).overflowY !== "auto" : false,
    };
  }, DIALOG);
  check("AC20", f.fits, `${what}: the dialog fits the window, ${f.height} px`);
  if (screen.dialog === true) check("AC20", f.foot === true, `${what}: its buttons are visible`);
  check("AC20", !f.cut, `${what}: a long body scrolls`);
  const n = (await page.evaluate(controls, DIALOG)).length;
  check("AC20", n <= LIMITS.dialog.controls + (screen.extra ?? 0), `${what}: ${n} controls, limit ${LIMITS.dialog.controls + (screen.extra ?? 0)}`);
}

/** AC19: a form dialog with the keyboard only. */
async function dialogKeys(hub) {
  const page = await hub.page(1440, 900);
  await hub.open(page, "/board");
  const opener = await page.evaluateHandle(() => [...document.querySelectorAll("main button")].find((b) => b.textContent.includes("New task")));
  await opener.focus();
  await page.keyboard.press("Enter");
  const inside = () => page.evaluate((d) => !!document.activeElement.closest(d), DIALOG);
  check("AC19", await until(inside), "dialog: the focus moves into it");
  if (!(await until(() => page.$(`${DIALOG} [data-dtech-editor]:not([hidden])`)))) throw new Error("no editor");
  const n = (await page.evaluate(controls, DIALOG)).length;
  for (const [key, shift] of [["Tab", false], ["Shift+Tab", true]]) {
    let [stays, seen] = [true, true];
    if (shift) await page.keyboard.down("Shift");
    for (let i = 0; i < n + 6; i++) {
      await page.keyboard.press("Tab");
      stays &&= await inside();
      seen &&= await page.evaluate(focusShows);
    }
    if (shift) await page.keyboard.up("Shift");
    check("AC19", stays, `dialog: ${key} stays in it`);
    check("AC19", seen, `dialog: ${key} always shows where the focus is`);
  }
  await page.evaluate((d) => document.querySelector(`${d} [data-dtech-editor]`).shadowRoot.querySelector(".cm-content").focus(), DIALOG);
  await page.keyboard.type("Draft");
  await page.keyboard.press("Escape");
  check("AC19", await inside(), "dialog: Escape in the Markdown editor does not close it");
  await page.focus(`${DIALOG} input[maxlength="200"]`);
  await page.keyboard.press("n");
  check("AC15", (await page.$$(DIALOG)).length === 1, "dialog: N opens no second one");
  await page.keyboard.press("Escape");
  check("AC19", await until(() => page.$(DIALOG).then((d) => !d)), "dialog: Escape closes it");
  check("AC19", await until(() => opener.evaluate((b) => b === document.activeElement)), "dialog: the focus goes back to its button");
  await page.evaluate(() => document.activeElement.blur());
  await page.keyboard.press("n");
  check("AC15", await until(inside), "N opens the New task form");
  await page.close();
}

// ---- Runs in the page ----

/** Whether the focused element can be told from the others. */
function focusShows() {
  const el = document.activeElement;
  const box = el.closest(".ed") ?? el;
  const has = (e) => getComputedStyle(e).outlineStyle !== "none" || getComputedStyle(e).boxShadow.includes("0px 0px 0px 3px");
  return has(el) || has(box);
}

/** The names of what can be pressed or filled in below `root`. */
function controls(root) {
  const last = [...document.querySelectorAll(root)].at(-1);
  return [...last.querySelectorAll("button, a[href], input, select, textarea, summary")]
    .filter((e) => e.checkVisibility({ visibilityProperty: true }) && e.getBoundingClientRect().width > 1 && !e.closest(".sr-only"))
    .map((e) => (e.ariaLabel || e.textContent || e.placeholder || e.type).trim());
}

/** AC6: actions with the same name, or links to the same place of a page, twice on the same item. */
function repeats(root) {
  const seen = new Map();
  const found = [];
  for (const e of document.querySelector(root).querySelectorAll("button, a[href], summary")) {
    if (!e.checkVisibility({ visibilityProperty: true }) || e.closest(".sr-only")) continue;
    const item = e.closest("tr, li, article") ?? document;
    const keys = [`"${(e.ariaLabel || e.textContent).trim()}"`];
    if (e.href) keys.push(`link to ${e.href}`);
    for (const key of keys) {
      const items = seen.get(key) ?? new Set();
      if (items.has(item)) found.push(key);
      seen.set(key, items.add(item));
    }
  }
  return found;
}

/** Whether the whole box of the first match is inside the window. */
function inView(selector) {
  const e = document.querySelector(selector);
  const r = e?.getBoundingClientRect();
  return !!r && r.height > 0 && r.top >= 0 && r.left >= 0 && r.bottom <= innerHeight && r.right <= innerWidth;
}

/** AC18: the texts below `root` that have too little contrast, with their ratio. */
function contrast(root) {
  const canvas = Object.assign(document.createElement("canvas"), { width: 1, height: 1 }).getContext("2d", { willReadFrequently: true });
  const parsed = new Map();
  const rgba = (css) => {
    if (!parsed.has(css)) {
      canvas.clearRect(0, 0, 1, 1);
      canvas.fillStyle = css;
      canvas.fillRect(0, 0, 1, 1);
      const [r, g, b, a] = canvas.getImageData(0, 0, 1, 1).data;
      parsed.set(css, [r, g, b, a / 255]);
    }
    return parsed.get(css);
  };
  const over = ([r, g, b, a], [x, y, z]) => [r * a + x * (1 - a), g * a + y * (1 - a), b * a + z * (1 - a), 1];
  const lum = (c) => c.slice(0, 3).map((v) => ((v /= 255) <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4)).reduce((s, v, i) => s + v * [0.2126, 0.7152, 0.0722][i], 0);
  const ratio = (a, b) => {
    const [hi, lo] = [lum(a), lum(b)].sort((x, y) => y - x);
    return (hi + 0.05) / (lo + 0.05);
  };
  const stops = (image) => image.match(/(?:rgba?|color|oklab|oklch|lab|lch|hsla?)\([^()]*\)|transparent/g) ?? [];
  const parent = (e) => e.parentElement ?? e.getRootNode().host;
  /** What is behind the text of `e`: each possible colour, with the fading of its ancestors. */
  const behind = (e) => {
    const line = [];
    for (let x = e; x; x = parent(x)) line.unshift(x);
    let backs = [{ at: [255, 255, 255, 1], fades: [] }];
    for (const x of line) {
      const s = getComputedStyle(x);
      if (Number(s.opacity) < 1) backs = backs.map((b) => ({ at: b.at, fades: [...b.fades, [b.at, Number(s.opacity)]] }));
      backs = backs.map((b) => ({ ...b, at: over(rgba(s.backgroundColor), b.at) }));
      const image = stops(s.backgroundImage);
      if (image.length) backs = backs.flatMap((b) => image.map((c) => ({ ...b, at: over(rgba(c), b.at) })));
      // The darkest and the lightest are enough.
      if (backs.length > 2) backs = [backs.reduce((a, b) => (lum(a.at) < lum(b.at) ? a : b)), backs.reduce((a, b) => (lum(a.at) > lum(b.at) ? a : b))];
    }
    return backs;
  };
  const worst = (e, color) =>
    Math.min(...behind(e).map(({ at, fades }) => {
      let [text, back] = [over(rgba(color), at), at];
      for (const [under, o] of fades.toReversed()) [text, back] = [text, back].map((c) => over([...c.slice(0, 3), o], under));
      return ratio(text, back);
    }));
  const bad = new Set();
  const visit = (e) => {
    if (e.matches(":disabled, [inert], [aria-hidden='true'], .sr-only, svg, img, option, datalist") || e.closest(":disabled")) return;
    if (!e.checkVisibility({ visibilityProperty: true })) return;
    const s = getComputedStyle(e);
    const own = [...e.childNodes].some((n) => n.nodeType === 3 && n.data.trim());
    const field = e.matches("input:not([type=checkbox]):not([type=radio]), textarea");
    const text = field ? e.value || e.placeholder : e.matches("select") ? "select" : own && e.textContent;
    if (text) {
      const color = field && !e.value ? getComputedStyle(e, "::placeholder").color : s.color;
      const size = parseFloat(s.fontSize);
      const need = size >= 24 || (size >= 18.66 && Number(s.fontWeight) >= 700) ? 3 : 4.5;
      const r = worst(e, color);
      if (r < need) bad.add(`${text.trim().slice(0, 30)} <${e.tagName.toLowerCase()} ${e.className}> ${r.toFixed(2)}`);
    }
    if (!e.matches("select")) for (const c of [...e.children, ...(e.shadowRoot?.children ?? [])]) visit(c);
  };
  for (const e of document.querySelectorAll(root)) visit(e);
  return [...bad];
}

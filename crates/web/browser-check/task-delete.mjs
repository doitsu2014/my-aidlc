// Browser check: deleting a task with its worktrees (AC3, AC4, AC5, AC9, AC15, AC16, AC17, AC18, AC33), at 1440 and
// 375 px, each on its own throwaway hub. Usage: node task-delete.mjs <screenshot-dir>. See README.md.
import fs from "node:fs";
import path from "node:path";
import { check, focused, Hub, main, outDir, scrollsSideways, textOf, until, VIEWPORTS } from "./fixture.mjs";

const out = outDir();
const DIALOG = '[role="dialog"][aria-labelledby^="dialog-"]';
const CANCEL = "#task-delete-cancel";
// The menu that holds Delete. A closed dialog gives the focus back to it.
const MENU = "#task-more";

await main(async () => {
  for (const [name, width, height] of VIEWPORTS) await checks(name, width, height);
});

async function checks(name, width, height) {
  const hub = new Hub();
  try {
    const write = (id, repo, file, text = "not saved\n") => {
      const at = path.join(hub.worktree(id, repo), file);
      fs.mkdirSync(path.dirname(at), { recursive: true });
      fs.writeFileSync(at, text);
    };
    const taskWith = (title, repos, files) => {
      const task = hub.task(title);
      return { task, id: hub.intent(title, "build", { task, repos, files }) };
    };
    const clean = taskWith("Limit the public API", ["api", "web"], { api: [".env", "target/app"], web: ["node_modules/x"] });
    const docs = hub.intent("Document the limits", "done", { task: clean.task, repos: ["web"] });
    const other = taskWith("Add CSV export", ["web"]);
    const unsaved = taskWith("Fix the login loop", ["api", "web"]);
    write(unsaved.id, "api", "notes.txt");
    const wt = hub.worktree(unsaved.id, "api");
    hub.git(wt, "update-index", "--skip-worktree", "src/main.rs");
    write(unsaved.id, "api", "src/main.rs", "// Only here\n");
    const web = hub.worktree(unsaved.id, "web");
    hub.git(web, "checkout", "-q", "--detach");
    hub.git(web, "commit", "-q", "--allow-empty", "-m", "Try a shorter page");
    const growing = taskWith("Show invoices by date", ["api"]);
    const stuck = taskWith("Speed up the build", ["api", "web"], { web: ["target/deep/app"] });
    const unlisted = taskWith("Update the README", ["api", "web"]);
    write(unlisted.id, "api", "draft.md");
    hub.git(hub.base("api"), "worktree", "lock", "--reason", "backup running", hub.worktree(unlisted.id, "api"));
    fs.mkdirSync(path.join(hub.worktree(unlisted.id, "web"), "vendor/parser"), { recursive: true });
    hub.git(path.join(hub.worktree(unlisted.id, "web"), "vendor/parser"), "init", "-q");
    const lost = taskWith("Sort the settings", ["api"]);
    const paused = taskWith("Tidy the settings page", ["api"]);
    write(paused.id, "api", "notes.txt");
    const keyboard = taskWith("Rename orders to purchases", ["api"]);
    write(keyboard.id, "api", "notes.txt");
    const blocked = taskWith("Move the docs", ["web"]);
    await hub.serve();
    const page = await hub.page(width, height);

    const text = () => textOf(page, DIALOG);
    const shot = (what) => page.screenshot({ path: path.join(out, `delete-${what}-${name}.png`) });
    const deletions = () => page.sent.filter((s) => s.startsWith("POST ") && s.endsWith("/delete")).length;
    const onDisk = (id) => fs.existsSync(path.join(hub.aidlc, "worktrees", id));
    const isTask = (task) => JSON.parse(hub.cli(["task", "list", "--json"])).some((t) => t.id === task);
    const step = async (selector, what) => {
      if (!(await until(() => page.$(`${DIALOG} ${selector}`), 30000))) throw new Error(`${name}: no ${what}: ${await text()}`);
    };
    const visit = async (task) => {
      await hub.open(page, `/board/task/${task}`);
      if (!(await until(() => page.$(MENU)))) throw new Error(`no menu for ${task}`);
    };
    const openDialog = async () => {
      await page.click(MENU);
      await page.click("#delete-task");
    };
    const first = async () => {
      await openDialog();
      await step("#task-delete-confirm", "first step");
      await until(async () => `#${await focused(page)}` === CANCEL);
    };
    const second = async () => {
      await page.click("#task-delete-confirm");
      await step("#task-delete-ack", "second step");
      await until(async () => `#${await focused(page)}` === CANCEL);
    };
    const discard = async () => {
      await page.click("#task-delete-ack");
      await page.click("#task-delete-discard");
    };
    const closed = () => until(async () => !(await page.$(DIALOG)));
    const onBoard = (note) => until(async () => (await page.$("#view-board")) && (await textOf(page, "#view-board")).includes(note), 30000);
    const fits = async (what) => check("AC33", !(await scrollsSideways(page)) && (await page.$eval(DIALOG, (d) => d.parentElement.scrollWidth <= d.parentElement.clientWidth)), `${name}: ${what} does not scroll sideways`);

    // ---- The first step, and leaving it ----
    await visit(clean.task);
    const before = hub.everything();
    await first();
    const plan = await text();
    const named = [clean.id, docs, ...["api", "web"].map((r) => hub.worktree(clean.id, r)), hub.worktree(docs, "web"), ".env", "target/", "node_modules/", "Open at stage build: will be closed", "Already done."];
    check("AC3", named.every((t) => plan.includes(t)), `${name}: names each intent, worktree and ignored file (missing: ${named.filter((t) => !plan.includes(t))})`);
    check("AC3", /Kept: .*branches, pull requests and telemetry\..*leave the Monitor list/.test(plan), `${name}: says what is kept`);
    check("AC3", (await focused(page)) === "task-delete-cancel", `${name}: the focus is on Cancel`);
    check("AC5", !(await page.$("#task-delete-hint")), `${name}: no word about unsaved work when there is none`);
    await fits("the first step");
    await page.click(CANCEL);
    await closed();
    check("AC4", await until(async () => (await focused(page)) === "task-more"), `${name}: after Cancel the focus is on the menu again`);
    await first();
    await page.keyboard.press("Escape");
    await closed();
    check("AC4", deletions() === 0 && hub.everything() === before, `${name}: Cancel and Escape send nothing and change nothing`);

    // ---- No unsaved work ----
    await first();
    await page.click("#task-delete-confirm");
    check("AC5", await onBoard(`Deleted ${clean.task} and its worktrees.`), `${name}: one step is enough, and the Board says what was deleted`);
    check("AC5", deletions() === 1 && !isTask(clean.task) && !onDisk(clean.id) && !onDisk(docs), `${name}: the task and all its worktrees are gone`);
    check("AC5", onDisk(other.id) && isTask(other.task) && ["api", "web"].every((r) => hub.git(hub.base(r), "branch", "--list", `aidlc/${clean.id}`)), `${name}: the branches and another task stay`);

    // ---- Unsaved work ----
    await visit(unsaved.task);
    const kept = hub.everything();
    await first();
    check("AC9", (await textOf(page, "#task-delete-hint")).includes("Unsaved work was found."), `${name}: the first step says that there is unsaved work`);
    await shot("first");
    await second();
    const losses = await text();
    const lines = [unsaved.id, "api", "web", "notes.txt", "src/main.rs (skip-worktree)", "Try a shorter page"];
    check("AC9", lines.every((t) => losses.includes(t)), `${name}: names intent, repo, files and commits (missing: ${lines.filter((t) => !losses.includes(t))})`);
    const isDisabled = () => page.$eval("#task-delete-discard", (b) => b.disabled);
    check("AC9", (await isDisabled()) && (await focused(page)) === "task-delete-cancel", `${name}: its button is off and the focus is on "Keep the task"`);
    await fits("the second step");
    await shot("second");
    await page.click("#task-delete-ack");
    check("AC9", !(await isDisabled()), `${name}: the checkbox turns the button on`);
    await page.click(CANCEL);
    await closed();
    check("AC9", (await until(async () => (await textOf(page, "#view-task")).includes("Nothing was deleted."))) && hub.everything() === kept, `${name}: "Keep the task" changes nothing and says so`);
    check("AC9", await until(async () => (await focused(page)) === "task-more"), `${name}: the focus is on the menu again`);

    // ---- Work that appears after the list was shown ----
    await first();
    await second();
    write(unsaved.id, "web", "new-idea.txt");
    await discard();
    await step("#task-delete-changed", "changed list");
    check("AC16", (await text()).includes("new-idea.txt") && (await isDisabled()) && onDisk(unsaved.id), `${name}: a new file is shown and must be confirmed again`);
    await fits("the changed list");
    await shot("changed");
    await discard();
    check("AC16", (await onBoard(`Deleted ${unsaved.task} and its worktrees.`)) && !onDisk(unsaved.id) && !isTask(unsaved.task), `${name}: the confirmed work is deleted with the task`);

    // ---- An intent that is added after the plan was shown ----
    await visit(growing.task);
    await first();
    const late = hub.intent("Late idea", "build", { task: growing.task, repos: ["web"] });
    await page.click("#task-delete-confirm");
    await step("#task-delete-plan-changed", "changed plan");
    check("AC17", (await text()).includes(late) && onDisk(late) && onDisk(growing.id), `${name}: the new plan names the new intent, and nothing was deleted`);
    await page.click("#task-delete-confirm");
    check("AC17", (await onBoard(`Deleted ${growing.task} and its worktrees.`)) && !onDisk(late), `${name}: the new plan can be confirmed`);

    // ---- One repo fails, then a second try ----
    const deep = path.join("target", "deep");
    fs.chmodSync(path.join(hub.worktree(stuck.id, "web"), deep), 0o555);
    await visit(stuck.task);
    await first();
    await page.click("#task-delete-confirm");
    await step("#task-delete-result", "partial result");
    const trash = path.join(hub.aidlc, "worktrees/.trash", stuck.id);
    const failure = await text();
    check("AC18", ["Some worktrees could not be deleted", stuck.id, "web: could not delete", trash, `Deleted: api of ${stuck.id}`].every((t) => failure.includes(t)), `${name}: the message names the repo and the folder, and what is gone`);
    check("AC18", isTask(stuck.task), `${name}: the task stays`);
    await fits("the partial result");
    await shot("partial");
    fs.chmodSync(path.join(trash, fs.readdirSync(trash).find((f) => f.startsWith("delete-")), "web", deep), 0o755);
    await page.click("#task-delete-retry");
    await step("#task-delete-confirm", "plan of the second try");
    check("AC18", (await text()).includes("An earlier deletion did not finish."), `${name}: Try again shows a fresh plan`);
    await page.click("#task-delete-confirm");
    check("AC18", (await onBoard(`Deleted ${stuck.task}`)) && !fs.existsSync(trash) && !isTask(stuck.task), `${name}: the second try finishes it`);

    // ---- A loss that cannot be listed ----
    await visit(unlisted.task);
    await first();
    await second();
    const unknown = await text();
    const reasons = ["Locked in git (backup running)", "draft.md", "Another git repository is inside, at vendor/parser"];
    check("AC11", reasons.every((t) => unknown.includes(t)), `${name}: says why the loss is not complete (missing: ${reasons.filter((t) => !unknown.includes(t))})`);
    await fits("the incomplete list");
    await shot("unlistable");
    await discard();
    check("AC11", (await onBoard(`Deleted ${unlisted.task} and its worktrees.`)) && !hub.worktreeList("api").includes(unlisted.id), `${name}: the second confirmation deletes the locked worktree too`);

    // ---- No answer: the request is aborted here, so it never reaches the hub ----
    await visit(lost.task);
    await first();
    await answerDeletion(page, (request) => request.abort(), () => page.click("#task-delete-confirm"), "#task-delete-no-answer");
    check("AC18", (await text()).includes("may still be running") && !(await page.$(`${DIALOG} [role="alert"]`)), `${name}: no answer is not shown as a failure`);
    await page.click("#task-delete-retry");
    await step("#task-delete-confirm", "plan after no answer");
    check("AC18", onDisk(lost.id), `${name}: Check again shows what is left`);
    await answerDeletion(page, (request) => request.abort(), () => page.click("#task-delete-confirm"), "#task-delete-no-answer");
    const { plan: code } = JSON.parse(hub.cli(["task", "delete", lost.task, "--json"]));
    hub.cli(["task", "delete", lost.task, "--confirm", code]);
    await page.click("#task-delete-retry");
    check("AC18", await onBoard(`Deleted ${lost.task}.`), `${name}: Check again finds the finished deletion`);

    // ---- A stopped session: canned, because no session runs here ----
    await visit(paused.task);
    await first();
    const real = await page.evaluate(async (task) => {
      const token = new URLSearchParams(location.hash.slice(1)).get("token");
      return (await fetch(`/api/tasks/${task}/deletion`, { headers: { Authorization: `Bearer ${token}` } })).json();
    }, paused.task);
    const canned = { error: "unsaved_work", message: "Canned.", changed: false, plan: real, losses_code: "canned", paused: [paused.id] };
    await answerDeletion(page, (request) => request.respond({ status: 409, contentType: "application/json", body: JSON.stringify(canned) }), () => page.click("#task-delete-confirm"), "#task-delete-paused");
    const stopped = `The session of ${paused.id} was stopped and stays paused; Resume continues it.`;
    check("AC15", (await text()).includes(stopped), `${name}: the second step says that the session was stopped (canned answer)`);
    await page.click(CANCEL);
    check("AC15", await until(async () => (await textOf(page, "#view-task")).includes(`Nothing was deleted. ${stopped}`)), `${name}: "Keep the task" says so too (canned answer)`);

    // ---- The keyboard alone ----
    await visit(keyboard.task);
    const at = (id) => until(async () => (await focused(page)) === id);
    const openByKeys = async () => {
      await page.keyboard.press("Enter");
      await page.keyboard.press("End");
      await at("delete-task");
      await page.keyboard.press("Enter");
      await step("#task-delete-confirm", "first step");
    };
    await page.focus(MENU);
    await openByKeys();
    await at("task-delete-cancel");
    await page.keyboard.press("Enter");
    check("AC33", (await closed()) && (await at("task-more")) && onDisk(keyboard.id), `${name}: Enter on Cancel cancels`);
    await openByKeys();
    await at("task-delete-cancel");
    const stops = [];
    for (let i = 0; i < 3; i++) {
      await page.keyboard.press("Tab");
      stops.push(await focused(page));
    }
    check("AC33", stops.join() === "task-delete-confirm,task-delete-cancel,task-delete-confirm", `${name}: Tab stays in the dialog (${stops})`);
    await page.keyboard.press("Enter");
    await step("#task-delete-ack", "second step");
    await at("task-delete-cancel");
    await page.keyboard.down("Shift");
    await page.keyboard.press("Tab");
    await page.keyboard.up("Shift");
    check("AC33", (await focused(page)) === "task-delete-ack", `${name}: Shift and Tab go back to the checkbox`);
    await page.keyboard.press("Space");
    await page.keyboard.press("Tab");
    await page.keyboard.press("Tab");
    check("AC33", (await focused(page)) === "task-delete-discard", `${name}: Tab reaches the enabled button`);
    await page.keyboard.press("Enter");
    check("AC33", (await onBoard(`Deleted ${keyboard.task} and its worktrees.`)) && !onDisk(keyboard.id), `${name}: the task is deleted by keyboard`);

    // ---- A base clone inside a worktree ----
    const inside = path.join(hub.worktree(blocked.id, "web"), "clones/docs");
    fs.mkdirSync(path.dirname(inside), { recursive: true });
    hub.git(path.dirname(inside), "clone", "-q", hub.base("api"), inside);
    const registry = path.join(hub.aidlc, "repos.json");
    const { repos } = JSON.parse(fs.readFileSync(registry, "utf8"));
    fs.writeFileSync(registry, JSON.stringify({ repos: [...repos, { name: "docs", github: "acme/docs", description: "docs", path: inside }] }));
    await visit(blocked.task);
    await openDialog();
    await step("#task-delete-refused", "refusal");
    const why = await text();
    check("AC20", why.includes("clones/docs") && why.includes("Nothing was deleted.") && !(await page.$("#task-delete-confirm")) && onDisk(blocked.id), `${name}: a base clone inside a worktree is refused`);
    await fits("the refusal");
    await shot("refused");
    check("AC33", page.problems.length === 0, `${name}: no script error or policy message ${page.problems.join("; ")}`);
  } finally {
    await hub.close();
  }
}

/** Answers the next deletion request with `answer` while `act` runs, until the dialog shows `selector`. */
async function answerDeletion(page, answer, act, selector) {
  const listener = (request) => (request.method() === "POST" && request.url().endsWith("/delete") ? answer(request) : request.continue());
  page.on("request", listener);
  await page.setRequestInterception(true);
  await act();
  if (!(await until(() => page.$(selector)))) throw new Error(`no ${selector}`);
  // The listener first: it may not answer a request once interception is off.
  page.off("request", listener);
  await page.setRequestInterception(false);
}

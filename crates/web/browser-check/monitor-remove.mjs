// Browser check: removing finished intents on Monitor (AC1, AC2, AC3, AC4, AC6, AC9, AC13, AC16, AC27, AC45, and AC23
// of the task deletion), at 1440
// and 375 px, each on its own throwaway hub. Usage: node monitor-remove.mjs <screenshot-dir>. See README.md.
import fs from "node:fs";
import path from "node:path";
import { check, focused, Hub, main, outDir, scrollsSideways, textOf, until, VIEWPORTS } from "./fixture.mjs";

const out = outDir();
const DIALOG = '[role="dialog"][aria-labelledby^="dialog-"]';

await main(async () => {
  for (const [name, width, height] of VIEWPORTS) await checks(name, width, height);
});

async function checks(name, width, height) {
  const hub = new Hub();
  try {
    const open = hub.intent("Add CSV export", "build", { repos: ["web"] });
    const caches = Array.from({ length: 25 }, (_, i) => `cache-${String(i).padStart(2, "0")}/x`);
    const login = hub.intent("Fix the login loop", "done", { repos: ["api", "web"], files: { api: ["target/app"], web: [".env", "conf/.env", ...caches] } });
    const rename = hub.intent("Rename orders to purchases", "closed", { repos: ["api"], files: { api: ["target/app"] } });
    const readme = hub.intent("Update the README", "done");
    const dirty = hub.intent("Try the new parser", "done", { repos: ["api", "web"] });
    fs.writeFileSync(path.join(hub.worktree(dirty, "web"), "notes.txt"), "not saved\n");
    const stuck = hub.intent("Speed up the build", "done", { repos: ["api", "web"], files: { web: ["target/deep/app"] } });
    const unanswered = ["Sort the invoices by date", "Tidy the settings page"].map((title) => hub.intent(title, "done", { repos: ["api"] }));
    // An edit that `git status` does not show.
    const hidden = [["Pin the build image", "--skip-worktree"], ["Shorten the timeout", "--assume-unchanged"]].map(([title, flag]) => {
      const id = hub.intent(title, "done", { repos: ["api"] });
      const wt = hub.worktree(id, "api");
      hub.git(wt, "update-index", flag, "src/main.rs");
      fs.writeFileSync(path.join(wt, "src/main.rs"), "// Only here\n");
      if (hub.git(wt, "status", "--porcelain")) throw new Error("git status shows the hidden edit");
      return { id, wt, mark: flag.slice(2) };
    });
    await hub.serve();
    const page = await hub.page(width, height);
    // Newer than the rest, so the intents to remove are on two pages.
    for (let i = 1; i <= 6; i++) hub.intent(`Open question ${i}`, "plan");
    const openTable = async () => {
      await page.waitForSelector("#pick-start, #pick-all");
      await page.click("#tab-intents");
      if (await page.$("#pick-start")) await page.click("#pick-start");
      await until(() => page.$("#pick-all"));
    };
    await hub.open(page, "/monitor");
    check("AC1", !(await page.$("#pick-all, #remove-intents")), `${name}: no checkbox before "Select to remove"`);
    await openTable();

    const box = (id) => `#intents input[aria-label="Select ${id}"]`;
    /** Turns to the page of the table that lists `id`; false when no page does. */
    const inTable = async (id) => {
      const here = () => page.$$eval("#intents tbody tr", (rows, i) => rows.some((r) => r.textContent.includes(i)), id);
      const turn = async (button) => {
        const from = await textOf(page, "#intents-status");
        // Not a mouse click: some checks look behind an open dialog.
        await page.$eval(button, (b) => b.click());
        await until(async () => (await textOf(page, "#intents-status")) !== from);
      };
      while (await page.$eval("#intents-prev", (b) => !b.disabled)) await turn("#intents-prev");
      for (;;) {
        if (await here()) return true;
        if (await page.$eval("#intents-next", (b) => b.disabled)) return false;
        await turn("#intents-next");
      }
    };
    const gone = async (id) => !(await inTable(id));
    const removals = () => page.sent.filter((s) => s.startsWith("POST ") && s.endsWith("/remove")).length;
    const shot = (what) => page.screenshot({ path: path.join(out, `monitor-remove-${name}-${what}.png`) });
    const pick = async (...ids) => {
      for (const id of ids) {
        if (!(await inTable(id))) throw new Error(`no row of ${id}`);
        await page.click(box(id));
      }
    };
    const openDialog = async () => {
      await page.click("#remove-intents");
      if (!(await until(() => page.$(`${DIALOG} #remove-confirm, ${DIALOG} #remove-refused`)))) throw new Error("no plan in the dialog");
      await until(async () => (await focused(page)) === "remove-cancel");
    };
    const closed = () => until(async () => !(await page.$(DIALOG)));
    const label = () => textOf(page, "#remove-intents");

    await until(() => inTable(login));
    check("AC1", (await textOf(page, "#intents-status")).endsWith("Page 2 of 2"), `${name}: the intents are on two pages`);
    await until(() => inTable(open));
    check("AC1", (await page.$eval(`#intents input[aria-label^="${open}: still open"]`, (e) => e.disabled)) && !(await page.$(box(open))), `${name}: the open intent cannot be picked`);
    check("AC1", (await label()) === "Remove…" && (await page.$eval("#remove-intents", (b) => b.disabled)), `${name}: nothing is picked at first`);
    // Below the bar that stays at the top.
    await page.$eval("#intents", (t) => scrollTo(0, scrollY + t.closest("section").getBoundingClientRect().top - 180));
    await shot("1-nothing-selected");

    // ---- The confirmation, and leaving it ----
    await pick(login, rename);
    check("AC2", (await label()) === "Remove 2 intents…", `${name}: two are picked`);
    check("AC2", (await page.$eval("#trace", (s) => s.value)) === "", `${name}: picking does not filter the events`);
    await shot("2-two-selected");
    const before = hub.worktreeState();
    await openDialog();
    const text = await textOf(page, DIALOG);
    const named = [login, rename, hub.worktree(login, "api"), hub.worktree(login, "web"), hub.worktree(rename, "api"), "target/", ".env", "conf/.env", "and 5 more folders"];
    check("AC3", named.every((t) => text.includes(t)), `${name}: names each intent, worktree and ignored file (missing: ${named.filter((t) => !text.includes(t))})`);
    check("AC3", /Kept: .*branches.*pull requests and telemetry/.test(text), `${name}: says what is kept`);
    check("AC3", (await focused(page)) === "remove-cancel", `${name}: the focus is on Cancel`);
    check("AC3", !(await scrollsSideways(page)), `${name}: the page does not scroll sideways`);
    await shot("3-confirm");
    const stops = [];
    for (let i = 0; i < 3; i++) {
      await page.keyboard.press("Tab");
      stops.push(await focused(page));
    }
    check("AC3", stops.join() === "remove-confirm,remove-cancel,remove-confirm", `${name}: Tab stays in the dialog`);

    await page.click("#remove-cancel");
    await closed();
    check("AC4", await until(async () => (await focused(page)) === "remove-intents"), `${name}: after Cancel the focus is on the button again`);
    await openDialog();
    await page.keyboard.press("Escape");
    await closed();
    check("AC4", !(await page.$(DIALOG)) && removals() === 0, `${name}: Cancel and Escape send no remove request`);
    check("AC4", hub.worktreeState() === before, `${name}: files on disk and git worktree list are the same`);
    check("AC4", (await inTable(login)) && (await inTable(rename)) && (await label()) === "Remove 2 intents…", `${name}: the rows and the selection are the same`);

    // ---- Two at once ----
    await openDialog();
    await page.click("#remove-confirm");
    await closed();
    check("AC2", await until(async () => (await gone(login)) && (await gone(rename))), `${name}: both rows leave the table`);
    check("AC2", !fs.existsSync(path.dirname(hub.worktree(login, "api"))) && !hub.worktreeList("api").includes(`worktrees/${login}/`), `${name}: the worktrees are gone from disk and git`);
    check("AC2", (await textOf(page, "#remove-status")) === "Removed 2 intents" && removals() === 2, `${name}: says so, after one request per intent`);
    check("AC27", (await textOf(page, "#removed-note")).startsWith("2 removed intents are not listed."), `${name}: the line under the table counts them`);
    await shot("4-removed");
    const polls = () => page.sent.filter((s) => s === "GET /api/events").length;
    const polled = polls();
    // Live asks every 5 s, so two more answers are more than 5 s.
    check("AC2", (await until(() => polls() >= polled + 2, 20000)) && (await gone(login)) && (await gone(rename)), `${name}: they stay gone after a Live refresh`);
    await page.reload({ waitUntil: "networkidle0" });
    await openTable();
    await until(() => inTable(readme));
    check("AC2", (await gone(login)) && (await gone(rename)), `${name}: they stay gone after a reload`);
    check("AC27", (await page.$$eval("#trace option", (o, i) => o.some((x) => x.value.endsWith(`/${i}`)), login)), `${name}: Events still knows a removed intent`);

    // ---- One ----
    await pick(readme);
    await openDialog();
    check("AC2", (await textOf(page, DIALOG)).includes("No worktree on disk: only hides the row"), `${name}: an intent without worktrees only hides`);
    await page.click("#remove-confirm");
    await closed();
    check("AC2", await until(() => gone(readme)), `${name}: one intent leaves too`);

    // ---- Refused ----
    await pick(dirty);
    await openDialog();
    const refused = await textOf(page, "#remove-refused");
    check("AC9", refused.includes("web") && refused.includes("notes.txt"), `${name}: the reason names the repo and the file`);
    check("AC9", !(await page.$("#remove-confirm")) && fs.existsSync(hub.worktree(dirty, "api")) && fs.existsSync(hub.worktree(dirty, "web")), `${name}: no Remove button, and both worktrees remain`);
    await shot("5-refused");
    await page.click("#remove-cancel");
    await closed();
    await pick(dirty);

    // ---- Refused: an edit that git status hides ----
    for (const { id, wt, mark } of hidden) {
      await pick(id);
      await openDialog();
      const why = await textOf(page, "#remove-refused");
      check("AC23", [id, "api", "src/main.rs", mark].every((t) => why.includes(t)), `${name}: ${mark}: the reason names the intent, repo, file and mark`);
      check("AC23", !(await page.$("#remove-confirm")) && fs.readFileSync(path.join(wt, "src/main.rs"), "utf8") === "// Only here\n", `${name}: ${mark}: no Remove button, and the worktree remains`);
      await page.screenshot({ path: path.join(out, `remove-hidden-${name}.png`) });
      await page.click("#remove-cancel");
      await closed();
      await pick(id);
    }

    // ---- One repo fails, then a second try ----
    const locked = path.join("target", "deep");
    fs.chmodSync(path.join(hub.worktree(stuck, "web"), locked), 0o555);
    await pick(stuck);
    await openDialog();
    await page.click("#remove-confirm");
    await until(() => page.$("#remove-result"));
    const trash = path.join(hub.aidlc, "worktrees/.trash", stuck);
    const failure = await textOf(page, DIALOG);
    check("AC13", failure.includes("Some worktrees could not be deleted") && failure.includes("web: could not delete") && failure.includes(trash), `${name}: the message names the repo and the folder`);
    check("AC13", !(await gone(stuck)), `${name}: the row stays`);
    await shot("6-one-repo-failed");
    await page.click("#remove-cancel");
    await closed();
    await openDialog();
    check("AC16", (await textOf(page, DIALOG)).includes("An earlier removal did not finish."), `${name}: the next try says the last one did not finish`);
    await shot("7-unfinished");
    const deleting = fs.readdirSync(trash).find((f) => f.startsWith("delete-"));
    fs.chmodSync(path.join(trash, deleting, "web", locked), 0o755);
    await page.click("#remove-confirm");
    await closed();
    check("AC13", (await until(() => gone(stuck))) && !fs.existsSync(trash), `${name}: a second try finishes it`);

    // ---- No answer to the first of two requests ----
    await pick(...unanswered);
    await openDialog();
    const sentBefore = removals();
    let lost = null;
    const loseFirstRemoval = (request) => {
      const id = new URL(request.url()).pathname.match(/^\/api\/intents\/([^/]+)\/remove$/)?.[1];
      if (lost || !id || request.method() !== "POST") return request.continue();
      lost = id;
      return request.abort();
    };
    page.on("request", loseFirstRemoval);
    await page.setRequestInterception(true);
    await page.click("#remove-confirm");
    await until(() => page.$("#remove-result"));
    // The listener first: it may not answer a request once interception is off.
    page.off("request", loseFirstRemoval);
    await page.setRequestInterception(false);
    const answered = unanswered.find((id) => id !== lost);
    const onDisk = (id) => fs.existsSync(path.dirname(hub.worktree(id, "api")));
    check("AC45", removals() === sentBefore + 2, `${name}: the next intent is still sent after a lost answer`);
    const noAnswer = await textOf(page, "#remove-result");
    check("AC45", unanswered.includes(lost) && noAnswer.includes(lost) && noAnswer.includes("No answer from the hub. It may still be deleting."), `${name}: the result says the hub may still be deleting`);
    check("AC45", !(await page.$(`${DIALOG} .callout.err, ${DIALOG} [role="alert"]`)), `${name}: it is not shown as an error`);
    check("AC45", (await until(() => gone(answered))) && !onDisk(answered), `${name}: the other intent is removed`);
    check("AC45", (await inTable(lost)) && onDisk(lost), `${name}: the one without an answer stays listed`);
    await shot("9-no-answer");
    await page.click("#remove-cancel");
    await closed();
    await openDialog();
    await page.click("#remove-confirm");
    await closed();
    check("AC45", (await until(() => gone(lost))) && !onDisk(lost), `${name}: a second try removes it`);

    // ---- Leaving the selection ----
    await inTable(open);
    if (await page.$eval("#pick-all", (b) => !b.disabled)) await page.click("#pick-all");
    const some = await label();
    await page.click("#pick-cancel");
    check("AC4", some !== "Remove…" && (await until(async () => (await focused(page)) === "pick-start")) && !(await page.$("#pick-all")), `${name}: Cancel ends the selection (${some})`);
    await page.click("#pick-start");
    await until(() => page.$("#pick-all"));
    check("AC4", (await label()) === "Remove…", `${name}: and nothing is picked the next time`);

    // ---- The page of a removed intent ----
    await hub.open(page, `/board/intent/${login}`);
    await until(() => page.$("#removal"));
    check("AC6", /^Removed from Monitor by sam on \d{4}-\d\d-\d\d\. Its worktrees were deleted\.$/.test(await textOf(page, "#removal")), `${name}: the page says who removed it and when`);
    check("AC6", await until(async () => (await textOf(page, "#view-intent")).includes("Fix the login loop") && (await page.$eval("#view-intent", (m) => /1 commit/.test(m.textContent)))), `${name}: the page still has its commits`);
    await shot("8-intent-page");
    check("AC2", page.problems.length === 0, `${name}: no script error or policy message ${page.problems.join("; ")}`);
  } finally {
    await hub.close();
  }
}

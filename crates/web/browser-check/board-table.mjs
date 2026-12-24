// Browser check: the Board's task table (AC29, AC30, AC31, AC32, AC33) with 57 tasks, at 1440 and 375 px, each on its
// own throwaway hub. Usage: node board-table.mjs <screenshot-dir>. See README.md.
import path from "node:path";
import { check, focused, Hub, main, outDir, scrollsSideways, textOf, until, VIEWPORTS } from "./fixture.mjs";

const out = outDir();
const TITLES = ["Limit the public API", "Fix the login loop", "Add CSV export", "Rename orders to purchases", "Update the README", "Show invoices by date", "Speed up the build"];
const TYPES = ["feature", "bug", "story"];
const HINTS = [["api"], ["web"], ["api", "web"], []];

await main(async () => {
  for (const [name, width, height] of VIEWPORTS) await checks(name, width, height);
});

/** 57 tasks, oldest first: every fourth is Active, every fifth of the others is Done, the rest is New. */
function seed(hub) {
  return Array.from({ length: 57 }, (_, i) => {
    const [title, type, hints] = [`${TITLES[i % 7]} ${i + 1}`, TYPES[i % 3], HINTS[i % 4]];
    const description = i === 4 ? "Mentions the Sandbox once" : undefined;
    const id = hub.task(title, { type, hints, description });
    const intents = i % 4 === 0 ? [hub.intent(`Work ${i + 1}`, "build", { task: id })] : [];
    const isDone = !intents.length && i % 5 === 0;
    if (isDone) hub.cli(["task", "done", id]);
    return { id, title, type, hints, status: intents.length ? "Active" : isDone ? "Done" : "New", intents: intents.length };
  });
}

async function checks(name, width, height) {
  const hub = new Hub();
  try {
    const tasks = seed(hub);
    const newest = [...tasks].reverse();
    await hub.serve();
    const page = await hub.page(width, height);
    await hub.open(page, "/board");

    const status = () => textOf(page, "#table-status");
    const says = (want) => until(async () => (await status()) === want);
    const rows = () => page.$$eval("#task-table tbody tr", (trs) => trs.map((tr) => [...tr.cells].map((c) => c.textContent.trim())));
    const ids = async () => (await rows()).map((r) => r[0]);
    const shot = (what) => page.screenshot({ path: path.join(out, `${what}-${name}.png`) });
    const type = async (text) => {
      await page.click("#filter-text", { count: 3 });
      await page.keyboard.type(text);
    };
    const isOff = (id) => page.$eval(id, (b) => b.disabled);
    const readAll = async () => {
      const pages = [];
      for (;;) {
        pages.push(await ids());
        if (await isOff("#page-next")) return pages;
        const before = await status();
        await page.click("#page-next");
        await until(async () => (await status()) !== before);
      }
    };
    const fits = async (what) => check("AC33", !(await scrollsSideways(page)) && (await page.$eval("#task-table", (t) => t.scrollWidth <= t.clientWidth)), `${name}: ${what} does not scroll sideways`);
    const count = (n, matching = "") => `${n} tasks${matching}`;

    // ---- The switch and the rows ----
    await until(() => page.$(".kanban"));
    check("AC29", !(await page.$("#task-table")), `${name}: the Board opens with columns`);
    await page.click("#view-table");
    check("AC29", (await until(() => page.$("#task-table tbody tr"))) && !(await page.$(".kanban")), `${name}: Table shows the table`);
    check("AC32", await says(`${count(57)} · Showing 1–25 · Page 1 of 3`), `${name}: says how many tasks and which page (${await status()})`);
    const label = { feature: "Feature", bug: "Bug", story: "Story" };
    const expected = newest.slice(0, 25).map((t) => [t.id, t.title, label[t.type], t.status, t.hints.join("") || "none", String(t.intents)]);
    check("AC29", JSON.stringify(await rows()) === JSON.stringify(expected), `${name}: each row shows id, title, type, status, all repo hints and the intent count`);
    await fits("the table");
    await shot("table");
    const labels = await page.$$eval("#task-table tbody tr:first-child td", (tds) => tds.map((td) => getComputedStyle(td, "::before").content));
    const isLabelled = name === "desktop" ? (await page.$eval("#task-table thead", (t) => getComputedStyle(t).display !== "none")) : labels.every((l) => /[A-Za-z]/.test(l) && l !== "none");
    check("AC33", isLabelled, `${name}: every value has a label (${labels})`);
    if (name === "narrow") {
      check("AC33", !(await page.$eval("#filter-status", (s) => s.checkVisibility())), `${name}: the selects are folded`);
      await page.click("#filter-more");
      const low = await page.$$eval("#task-table :is(button, input, select), #view-columns, #view-table", (els) => els.filter((e) => e.getBoundingClientRect().height < 44).map((e) => e.id));
      check("AC33", low.length === 0, `${name}: controls are at least 44 px high (too low: ${low})`);
    }

    // ---- Every page ----
    check("AC32", (await isOff("#page-prev")) && !(await isOff("#page-next")), `${name}: Previous is off on the first page`);
    const all = await readAll();
    check("AC30", all.every((p) => p.length <= 25) && JSON.stringify(all.flat()) === JSON.stringify(newest.map((t) => t.id)), `${name}: ${all.length} pages show each of 57 tasks once, newest first`);
    check("AC33", (await isOff("#page-next")) && (await until(async () => (await focused(page)) === "page-prev")), `${name}: on the last page the focus moves to Previous`);

    // ---- Filters ----
    await page.select("#filter-type", "bug");
    const bugs = newest.filter((t) => t.type === "bug");
    check("AC32", (await says(`${count(bugs.length, " match")} · Showing 1–${bugs.length} · Page 1 of 1`)), `${name}: a filter on page 3 shows page 1 (${await status()})`);
    await page.select("#filter-type", "");
    await page.select("#filter-hint", "api");
    const api = newest.filter((t) => t.hints.includes("api"));
    await until(async () => (await status()).startsWith(count(api.length)));
    const found = await readAll();
    check("AC30", JSON.stringify(found.flat()) === JSON.stringify(api.map((t) => t.id)), `${name}: a filtered list shows each match once over ${found.length} pages`);
    await shot("table-filtered");

    // Back from a task: the same view, filter and page.
    const [where, first] = [await status(), (await ids())[0]];
    await page.click("#task-table tbody a");
    check("AC29", await until(async () => (await textOf(page, "#page-title")).startsWith(first)), `${name}: the title opens the task`);
    await page.goBack();
    check("AC29", (await until(() => page.$("#task-table tbody tr"))) && (await status()) === where && (await page.$eval("#filter-hint", (s) => s.value)) === "api", `${name}: going back shows the same filter and page (${await status()})`);

    await page.select("#filter-status", "Active");
    await page.select("#filter-type", "story");
    await type("PUBLIC");
    const both = newest.filter((t) => t.hints.includes("api") && t.status === "Active" && t.type === "story" && t.title.includes("public"));
    await until(async () => (await ids()).length === both.length);
    check("AC31", both.length > 0 && JSON.stringify(await ids()) === JSON.stringify(both.map((t) => t.id)), `${name}: all four filters combine (${both.length} found)`);
    await page.click("#filter-clear");
    check("AC32", (await says(`${count(57)} · Showing 1–25 · Page 1 of 3`)) && (await focused(page)) === "filter-text", `${name}: Clear filters brings all back`);
    check("AC32", await page.$$eval("#task-table select", (s) => s.every((x) => x.value === "")), `${name}: every filter shows All again`);
    for (const [text, id] of [["T-0003", "t-0003"], [" rename orders to purchases 11 ", "t-0011"], ["the sandbox", "t-0005"]]) {
      await type(text);
      check("AC31", await until(async () => (await ids()).join() === id), `${name}: "${text}" finds ${id}`);
    }
    await type("no such task");
    check("AC32", await until(async () => (await textOf(page, "#table-empty")).includes("No task matches these filters")), `${name}: no match says so`);
    await fits("the empty table");
    await shot("table-empty");
    await page.click("#filter-clear");

    // ---- The keyboard alone ----
    await says(`${count(57)} · Showing 1–25 · Page 1 of 3`);
    const tabTo = async (id, limit = 80) => {
      for (let i = 0; i < limit; i++) {
        if ((await focused(page)) === id) return true;
        await page.keyboard.press("Tab");
      }
      return false;
    };
    await page.focus("#view-columns");
    await page.keyboard.press("Enter");
    await until(() => page.$(".kanban"));
    const switched = (await tabTo("view-table")) && (await page.keyboard.press("Enter"), await until(() => page.$("#task-table")));
    check("AC33", switched, `${name}: the keyboard switches the view`);
    check("AC33", (await tabTo("filter-text")) && (await page.keyboard.type("the"), await until(async () => (await status()).includes("match"))), `${name}: the keyboard filters`);
    check("AC33", (await tabTo("page-next")) && (await page.keyboard.press("Enter"), await until(async () => (await status()).includes("Page 2 of"))), `${name}: the keyboard changes the page`);
    // Page 2 is the last page here, so Next is disabled and the page moves the focus a moment later.
    // Without this wait the page could take back the focus that is set below.
    check("AC33", await until(async () => (await focused(page)) === "page-prev"), `${name}: on the last filtered page the focus moves to Previous`);
    const id = (await ids())[0];
    await page.focus("#filter-clear");
    await page.keyboard.press("Tab");
    await page.keyboard.press("Enter");
    check("AC33", await until(async () => (await textOf(page, "#page-title")).startsWith(id)), `${name}: the keyboard opens a task`);

    // ---- A reload ----
    await hub.open(page, "/board");
    check("AC29", (await until(() => page.$(".kanban"))) && !(await page.$("#task-table")), `${name}: a reload shows the columns again`);
    check("AC33", page.problems.length === 0, `${name}: no script error or policy message ${page.problems.join("; ")}`);
  } finally {
    await hub.close();
  }
}

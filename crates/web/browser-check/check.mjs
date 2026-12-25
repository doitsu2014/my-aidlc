// Browser check: the sidebar's version badge and the paged Events table on an intent's Telemetry tab, at 1440x900 and
// 375x812, with intents of 120 and 12 events.
// Usage: node check.mjs <screenshot-dir>. See README.md.
import path from "node:path";
import { check, Hub, main, outDir, scrollsSideways, textOf, until, VIEWPORTS } from "./fixture.mjs";

const out = outDir();
const PAGER = '#telemetry nav[aria-label="Events pages"]';
const ROWS = "#telemetry tbody tr";

await main(async () => {
  const hub = new Hub();
  // Only the seeded events count.
  hub.env.DTECH_AIDLC_TELEMETRY = "off";
  try {
    const version = hub.cli(["--version"]).replace(/^dtech-aidlc\s+/, "");
    const [big, small] = [hub.intent("Many events", "build"), hub.intent("Few events", "build")];
    await hub.serve();
    const two = (n) => String(n).padStart(2, "0");
    const seed = (id, n) => Array.from({ length: n }, (_, i) => ({ event: `seed.${String(i + 1).padStart(3, "0")}`, trace_id: id, stage: "build", outcome: i % 17 ? "ok" : "error", ms: i * 10, ts: `2026-01-01T00:${two(Math.floor(i / 60))}:${two(i % 60)}Z` }));
    hub.events([...seed(big, 120), ...seed(small, 12)]);
    for (const [name, width, height] of VIEWPORTS) await run(hub, name, await hub.page(width, height), { version, big, small });
  } finally {
    await hub.close();
  }
});

/** Settings -> Workflow: the auto-compact threshold is refused with its range, saved, and set back. */
async function threshold(hub, page, name, shot) {
  await hub.open(page, "/settings", "workflow");
  await until(() => page.$("#runner-limits summary"));
  await page.click("#runner-limits summary");
  await page.select("#compact-mode", "number");
  const panel = () => textOf(page, "#settings-panel");
  const save = () => page.$$eval("#settings-panel button", (bs) => bs.find((b) => b.textContent === "Save").click());
  await until(() => page.$("#compact-at"));
  await page.type("#compact-at", "99999");
  await save();
  check("SC-AC6", await until(async () => (await panel()).includes("100000 to 1000000")), `${name}: 99999 is refused with the range`);
  await shot("threshold-refused");
  await page.$eval("#compact-at", (i) => i.select());
  await page.type("#compact-at", "150000");
  await save();
  check("SC-AC6", await until(async () => (await panel()).includes("Saved.")), `${name}: 150000 is saved`);
  await shot("threshold-saved");
  await hub.open(page, "/settings", "workflow");
  check("SC-AC6", await until(() => page.$eval("#compact-at", (i) => i.value === "150000").catch(() => false)), `${name}: it is there after a reload`);
  check("SC-AC6", (await textOf(page, "#runner-limits summary")).includes("auto-compact at 150000 tokens"), `${name}: the closed fold says it`);
  await page.click("#runner-limits summary");
  await page.select("#compact-mode", "auto");
  await save();
  check("SC-AC6", await until(async () => (await panel()).includes("Saved.")), `${name}: Claude's default is saved`);
}

async function run(hub, name, page, { version, big, small }) {
  const shot = (what) => page.screenshot({ path: path.join(out, `${name}-${what}.png`) });
  const rows = () => page.$$eval(ROWS, (r) => r.length);
  const shows = (n) => until(async () => (await textOf(page, `${PAGER} span`)).includes(`Page ${n} of 3`));
  const disabled = (label) => page.$$eval(`${PAGER} button`, (bs, l) => bs.find((b) => b.textContent === l).disabled, label);
  const press = (label) => page.$$eval(`${PAGER} button`, (bs, l) => bs.find((b) => b.textContent === l).click(), label);
  const first = () => textOf(page, `${ROWS} td:nth-child(2)`);
  const telemetry = async (id) => {
    await hub.open(page, `/board/intent/${id}`);
    await until(() => page.$("#tab-telemetry"));
    await page.click("#tab-telemetry");
    await until(() => page.$(ROWS));
  };

  await hub.open(page, "/board");
  if (name === "phone") {
    await page.click("#drawer-toggle");
    await until(() => page.$eval("#app-version", (e) => e.checkVisibility({ visibilityProperty: true })));
  }
  check("AC12", (await textOf(page, "#app-version")) === `v${version}`, `${name}: #app-version is v${version}`);
  await shot("version-badge");

  await telemetry(big);
  check("AC12", (await rows()) === 50 && !!(await shows(1)), `${name}: page 1 of 3 has 50 rows`);
  check("AC12", (await disabled("Previous")) && !(await disabled("Next")), `${name}: Previous disabled, Next enabled`);
  await shot("events-page-1");
  const before = await first();
  await press("Next");
  check("AC12", (await shows(2)) && (await rows()) === 50 && (await first()) !== before, `${name}: Next shows page 2 (${before} -> ${await first()})`);
  check("AC12", (await page.$eval("#telemetry div.overflow-auto", (e) => e.scrollTop)) === 0, `${name}: the table is scrolled to its top`);
  await shot("events-page-2");
  await press("Next");
  check("AC12", (await shows(3)) && (await rows()) === 20, `${name}: the last page has 20 rows`);
  check("AC12", (await disabled("Next")) && !(await disabled("Previous")), `${name}: Next disabled, Previous enabled`);
  await shot("events-page-3");
  await press("Previous");
  check("AC12", await shows(2), `${name}: Previous goes back to page 2`);
  check("AC17", !(await scrollsSideways(page)), `${name}: no sideways scroll`);

  await telemetry(small);
  check("AC12", (await rows()) === 12 && !(await page.$(PAGER)), `${name}: 12 events have no pager`);
  await shot("events-no-pager");
  await threshold(hub, page, name, shot);
  check("AC16", page.problems.length === 0, `${name}: no script error or policy message ${page.problems.join("; ")}`);
  await page.close();
}

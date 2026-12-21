// Browser check for the paged Events table and the sidebar version badge (intent implememt-t0009, AC12).
// Usage: node check.mjs <screenshot-dir>
// Builds a throwaway hub (temp dir), seeds events for two intents (120 and 12), serves it with the debug
// build in target/debug and drives it with headless Chrome at 1280x900 and 390x844. Run `cargo build`
// first. Env: CHROME (default /usr/bin/google-chrome), BIN_DIR (default ../../../target/debug).
// Seeding writes the events table with python3's sqlite3 module (same columns as core's store.rs).
// Exits non-zero if an assertion fails. Nothing here is a test fixture; run it by hand.
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import puppeteer from "puppeteer-core";

const here = path.dirname(fileURLToPath(import.meta.url));
const out = path.resolve(process.argv[2] || "");
if (!process.argv[2]) throw new Error("usage: node check.mjs <screenshot-dir>");
fs.mkdirSync(out, { recursive: true });
const CHROME = process.env.CHROME || "/usr/bin/google-chrome";
const bin = path.resolve(process.env.BIN_DIR || path.join(here, "../../../target/debug"));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "aidlc-browser-check-"));
const home = path.join(tmp, "home");
const hub = path.join(tmp, "hub");
fs.mkdirSync(hub, { recursive: true });
const env = { ...process.env, DTECH_AIDLC_HOME: home, DTECH_AIDLC_ACTOR: "tester", DTECH_AIDLC_TELEMETRY: "off" };
delete env.DTECH_AIDLC_ROOT;
const cli = (args) => {
  const r = spawnSync(path.join(bin, "dtech-aidlc"), args, { cwd: hub, env, encoding: "utf8" });
  if (r.status !== 0) throw new Error(`dtech-aidlc ${args.join(" ")}: ${r.stderr}`);
  return r.stdout;
};

cli(["init", "--hub", hub]);
const version = cli(["--version"]).replace(/^dtech-aidlc\s+/, "").trim();
const big = JSON.parse(cli(["start", "Many events", "--json"]) || "{}").id;
const small = JSON.parse(cli(["start", "Few events", "--json"]) || "{}").id;
if (!big || !small) throw new Error("could not start the two intents");

const seed = `
import sqlite3, sys, json, os
db, root, rows = sys.argv[1], sys.argv[2], json.loads(sys.argv[3])
c = sqlite3.connect(db)
for trace, n in rows:
    for i in range(1, n + 1):
        ev = {"v": 1, "ts": "2026-01-01T00:%02d:%02dZ" % (i // 60, i % 60), "event": "seed.%03d" % i, "trace_id": trace,
              "stage": "build", "outcome": "error" if i % 17 == 0 else "ok", "ms": i * 10}
        c.execute("INSERT INTO events(root,ts,event,trace_id,stage,outcome,ms,json) VALUES(?,?,?,?,?,?,?,?)",
                  (root, ev["ts"], ev["event"], trace, "build", ev["outcome"], ev["ms"], json.dumps(ev)))
c.commit()
`;
const dbFile = fs.readdirSync(home).find((f) => f.endsWith(".db") || f.endsWith(".sqlite"));
if (!dbFile) throw new Error(`no database in ${home}: ${fs.readdirSync(home)}`);
const seeded = spawnSync("python3", ["-I", "-c", seed, path.join(home, dbFile), fs.realpathSync(hub), JSON.stringify([[big, 120], [small, 12]])], { encoding: "utf8" });
if (seeded.status !== 0) throw new Error(`seeding failed: ${seeded.stderr}`);

const port = 20000 + Math.floor(Math.random() * 20000);
const server = spawn(path.join(bin, "dtech-aidlc-web"), ["--port", String(port), "--hub", path.basename(hub)], { cwd: home, env, stdio: ["ignore", "ignore", "pipe"] });
const url = await new Promise((resolve, reject) => {
  const t = setTimeout(() => reject(new Error("no startup line")), 15000);
  let buf = "";
  server.stderr.on("data", (d) => {
    buf += d;
    const m = buf.match(/http:\/\/127\.0\.0\.1:\d+\/board#token=\S+/);
    if (m) { clearTimeout(t); resolve(m[0]); }
  });
});
const base = `http://127.0.0.1:${port}`;
const fragment = url.slice(url.indexOf("#"));

const failures = [];
const check = (ok, what) => { console.log(`${ok ? "ok  " : "FAIL"} ${what}`); if (!ok) failures.push(what); };

const browser = await puppeteer.launch({ executablePath: CHROME, headless: true, args: ["--no-first-run", "--no-sandbox", `--user-data-dir=${path.join(tmp, "profile")}`] });
const rows = (page) => page.$$eval("tbody tr", (r) => r.length);
const status = (page) => page.$eval('nav[aria-label="Events pages"] span', (s) => s.textContent).catch(() => null);
const disabled = (page, label) => page.$$eval('nav[aria-label="Events pages"] button', (bs, l) => bs.find((b) => b.textContent === l)?.disabled, label);
const click = async (page, label) => {
  await page.$$eval('nav[aria-label="Events pages"] button', (bs, l) => bs.find((b) => b.textContent === l).click(), label);
  await sleep(300);
};
const telemetryTab = async (page, id) => {
  await page.goto(`${base}/board/intent/${id}${fragment}`, { waitUntil: "networkidle0" });
  await page.$$eval("button", (bs) => bs.find((b) => b.textContent === "Telemetry").click());
  await page.waitForSelector("tbody tr, .err", { timeout: 10000 });
};

try {
  for (const [name, width, height] of [["desktop", 1280, 900], ["mobile", 390, 844]]) {
    const page = await browser.newPage();
    await page.setViewport({ width, height });
    const errors = [];
    page.on("pageerror", (e) => errors.push(String(e)));
    await page.goto(url.replace(/^http:\/\/127\.0\.0\.1:\d+/, base), { waitUntil: "networkidle0" });
    if (width < 1024) {
      await page.$$eval("button", (bs) => bs.find((b) => /navigation/i.test(b.textContent) && !/Close/.test(b.textContent))?.click());
      await sleep(300);
    }
    const badge = await page.$eval("#app-version", (e) => e.textContent).catch(() => null);
    check(badge === `v${version}`, `${name}: #app-version is v${version} (got ${badge})`);
    await page.screenshot({ path: path.join(out, `${name}-version-badge.png`) });

    await telemetryTab(page, big);
    check((await rows(page)) === 50, `${name}: first page has 50 rows`);
    check(/Page 1 of 3/.test(await status(page)), `${name}: "Page 1 of 3" (${await status(page)})`);
    check((await disabled(page, "Previous")) === true && (await disabled(page, "Next")) === false, `${name}: Previous disabled, Next enabled`);
    await page.screenshot({ path: path.join(out, `${name}-events-page-1.png`) });
    const first1 = await page.$eval("tbody tr td:nth-child(2)", (e) => e.textContent);
    await click(page, "Next");
    const first2 = await page.$eval("tbody tr td:nth-child(2)", (e) => e.textContent);
    check((await rows(page)) === 50 && /Page 2 of 3/.test(await status(page)) && first2 !== first1, `${name}: Next shows page 2 (${first1} -> ${first2})`);
    check((await page.$eval("div.overflow-auto", (e) => e.scrollTop)) === 0, `${name}: table scrolled to top`);
    await page.screenshot({ path: path.join(out, `${name}-events-page-2.png`) });
    await click(page, "Next");
    check((await rows(page)) === 20 && /Page 3 of 3/.test(await status(page)), `${name}: last page has 20 rows`);
    check((await disabled(page, "Next")) === true && (await disabled(page, "Previous")) === false, `${name}: Next disabled, Previous enabled`);
    await page.screenshot({ path: path.join(out, `${name}-events-page-3.png`) });
    await click(page, "Previous");
    check(/Page 2 of 3/.test(await status(page)), `${name}: Previous goes back to page 2`);

    await telemetryTab(page, small);
    check((await rows(page)) === 12, `${name}: small intent shows all 12 rows`);
    check((await page.$('nav[aria-label="Events pages"]')) === null, `${name}: small intent has no pager`);
    await page.screenshot({ path: path.join(out, `${name}-events-no-pager.png`) });
    check(errors.length === 0, `${name}: no page errors ${errors.join("; ")}`);
    await page.close();
  }
} finally {
  await browser.close();
  server.kill();
  fs.rmSync(tmp, { recursive: true, force: true });
}
if (failures.length) { console.error(`${failures.length} check(s) failed`); process.exit(1); }
console.log(`all checks passed; screenshots in ${out}`);

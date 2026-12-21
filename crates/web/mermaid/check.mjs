// Headless Chromium evidence for rendered Markdown and Mermaid in the real app (spec AC12).
// Usage: node check.mjs '<hub first-open URL with #token=...>' <task-id> <intent-id>
// The hub needs: task <task-id> whose description is `fixtures.task` below, and intent <intent-id> (of that task)
// whose spec.md is `fixtures.spec`. See the header of vendor.sh's neighbour README in the build report for how
// to make them: `dtech-aidlc init --hub`, `task new --description`, `start --task`, then write spec.md.
// Chromium is /usr/bin/chromium unless CHROME says otherwise. Prints JSON (the token is redacted) and exits
// non-zero if a check fails. Nothing here is a test fixture: run it by hand against a throwaway hub.
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import puppeteer from "puppeteer-core";

const CHROME = process.env.CHROME || "/usr/bin/chromium";
const first = new URL(process.argv[2] || "");
const [taskId, intentId] = [process.argv[3], process.argv[4]];
const fragment = first.hash; // carries the token; never printed
const redact = (s) => String(s).split(fragment).join("#<redacted>").replace(/token=[^&\s"']+/g, "token=<redacted>");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const profile = fs.mkdtempSync(path.join(os.tmpdir(), "mermaid-check-"));

const browser = await puppeteer.launch({
  executablePath: CHROME,
  headless: true,
  args: ["--no-first-run", "--no-sandbox", `--user-data-dir=${profile}`],
});
const violations = [];
const pageErrors = [];
const requests = [];

async function open(name, width = 1280) {
  const page = await browser.newPage();
  await page.setViewport({ width, height: 900 });
  await page.exposeFunction("__violation", (v) => violations.push(`${name}: ${v}`));
  await page.evaluateOnNewDocument(() => {
    document.addEventListener("securitypolicyviolation", (e) =>
      window.__violation(`${e.violatedDirective} ${e.blockedURI} ${e.sample}`));
  });
  page.on("pageerror", (e) => pageErrors.push(`${name}: ${e.message}`));
  page.on("request", (r) => requests.push({ page: name, path: new URL(r.url()).pathname }));
  return page;
}
const go = (page, p) => page.goto(`${first.origin}${p}${fragment}`, { waitUntil: "networkidle0" });
const diagrams = (page, scope) => page.evaluate((scope) =>
  [...document.querySelectorAll(`${scope} .md-mermaid`)].map((f) => {
    const img = f.querySelector("img");
    return { state: f.dataset.state, src: img?.src || "", width: img?.naturalWidth || 0, alt: img?.alt || "",
      error: f.querySelector(".callout.err[role=alert]")?.textContent || "", source: f.querySelector("code")?.textContent || "" };
  }), scope);
// Waits until no diagram of `scope` is pending.
async function settled(page, scope) {
  for (let i = 0; i < 60; i++) {
    const d = await diagrams(page, scope);
    if (d.length && d.every((x) => x.state !== "pending")) return d;
    await sleep(250);
  }
  return diagrams(page, scope);
}
const checks = {};
const rendered = (d) => d.filter((x) => x.state === "rendered" && x.src.startsWith("blob:") && x.width > 0);

const task = await open("task");
await go(task, `/board/task/${taskId}`);
const taskDiagrams = await settled(task, ".task-content");
checks.task_diagram_rendered = rendered(taskDiagrams).length >= 1;
checks.invalid_block_shows_error_and_source = taskDiagrams.some((d) => d.state === "error" && d.error && d.source.includes("this is not mermaid"));
checks.text_after_invalid_block_renders = await task.evaluate(() => document.querySelector(".task-content")?.textContent.includes("Final paragraph") === true);
checks.script_text_is_inert = await task.evaluate(() => window.pwned === undefined && !document.querySelector(".task-content script"));
checks.narrow_390 = await (async () => {
  await task.setViewport({ width: 390, height: 900 });
  await sleep(300);
  return task.evaluate(() => document.documentElement.scrollWidth <= 390);
})();
await task.setViewport({ width: 1280, height: 900 });
const before = rendered(await diagrams(task, ".task-content")).map((d) => d.src);
await task.click("#theme-light");
let after = [];
for (let i = 0; i < 40; i++) {
  await sleep(250);
  after = rendered(await diagrams(task, ".task-content")).map((d) => d.src);
  if (after.length && after.every((s) => !before.includes(s))) break;
}
checks.theme_switch_rerenders = after.length === before.length && after.length > 0 && after.every((s) => !before.includes(s));

const intent = await open("intent");
await go(intent, `/board/intent/${intentId}`);
await intent.waitForSelector("#artifact-panel", { timeout: 15000 });
const specTab = await intent.$("#art-tab-design");
if (specTab) await specTab.click();
const specDiagrams = await settled(intent, "#artifact-panel");
checks.artifact_diagram_rendered = rendered(specDiagrams).length >= 1;

const plain = await open("settings");
await go(plain, "/settings");
await sleep(1000);
checks.no_frame_request_without_mermaid = !requests.some((r) => r.page === "settings" && r.path === "/mermaid-frame");
checks.no_csp_violations = violations.length === 0;
checks.no_page_errors = pageErrors.length === 0;

await browser.close();
fs.rmSync(profile, { recursive: true, force: true });
const ok = Object.values(checks).every(Boolean);
console.log(redact(JSON.stringify({ checks, violations, pageErrors, diagrams: { task: taskDiagrams.length, artifact: specDiagrams.length }, ok }, null, 2)));
process.exit(ok ? 0 : 1);

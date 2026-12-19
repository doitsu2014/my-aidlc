// Headless Chrome evidence for the editor in the real app (spec R1, plan step 2).
// Usage: node check.mjs '<first-open URL with #token=…>' (a hub's /board URL as dtech-aidlc-web prints it).
// Prints JSON (the token is redacted) and exits non-zero if a check fails. Nothing here is a test fixture:
// run it by hand against a throwaway server.
import puppeteer from "puppeteer-core";

const CHROME = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const PROFILE = "/private/tmp/claude-501/p6-loop/chrome";
const first = new URL(process.argv[2] || "");
const fragment = first.hash; // carries the token; never printed
const redact = (s) => String(s).split(fragment).join("#<redacted>").replace(/token=[^&\s"']+/g, "token=<redacted>");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const browser = await puppeteer.launch({
  executablePath: CHROME,
  headless: true,
  args: ["--no-first-run", `--user-data-dir=${PROFILE}`],
});
const violations = [];
const consoleLines = [];
const pageErrors = [];
const requests = [];
const responses = [];

async function open() {
  const page = await browser.newPage();
  await page.setViewport({ width: 1440, height: 900 });
  await page.exposeFunction("__dtechViolation", (v) => violations.push(v));
  await page.evaluateOnNewDocument(() => {
    document.addEventListener("securitypolicyviolation", (e) =>
      window.__dtechViolation({ directive: e.violatedDirective, blocked: e.blockedURI, source: e.sourceFile, line: e.lineNumber, sample: e.sample }));
  });
  page.on("console", (m) => consoleLines.push(`${m.type()}: ${m.text()}`));
  page.on("pageerror", (e) => pageErrors.push(e.message));
  page.on("response", (r) => {
    const u = new URL(r.url());
    if (r.status() >= 400) responses.push(`${page.__name} ${r.request().method()} ${u.pathname} ${r.status()}`);
  });
  page.on("request", (r) => {
    const u = new URL(r.url());
    requests.push({ page: page.__name, method: r.method(), path: u.pathname, body: r.postData() || "" });
  });
  return page;
}

const out = {};
const shadow = "document.querySelector('[data-dtech-editor]')";

// 1. Hub /board/extensions: the editor mounts, `:w` saves through the Rust on_write.
const ext = await open();
ext.__name = "extensions";
await ext.goto(`${first.origin}/board/extensions${fragment}`, { waitUntil: "networkidle0" });
await ext.waitForSelector("[data-dtech-editor]:not([hidden])", { timeout: 15000 }).catch(() => null);
out.mounted = await ext.evaluate(`(() => { const h = ${shadow}; return !!h && !h.hidden && !!h.shadowRoot?.querySelector('.cm-editor'); })()`);
out.editorRequest = requests.filter((r) => r.path === "/editor.min.js").map((r) => `${r.method} ${r.path}`);
out.shadow = await ext.evaluate(`(() => { const h = ${shadow}; const r = h?.shadowRoot; return r && {
  mode: r.mode, delegatesFocus: r.delegatesFocus, adoptedStyleSheets: r.adoptedStyleSheets.length,
  documentStyleElements: document.querySelectorAll('style').length, hostHasId: h.hasAttribute('id'),
  textareaLeft: !!h.parentElement.querySelector('textarea') }; })()`);
// delegatesFocus: focusing the host puts focus on CodeMirror's content inside the shadow root.
await ext.evaluate(`${shadow}.focus()`);
await sleep(100);
out.focus = await ext.evaluate(`(() => { const h = ${shadow}; const a = h.shadowRoot.activeElement;
  const probe = document.body.appendChild(document.createElement('i'));
  probe.style.color = 'var(--color-accent-ring)';
  const ring = getComputedStyle(probe).color;
  probe.remove();
  const shadowCss = getComputedStyle(h.shadowRoot.querySelector('.cm-editor')).boxShadow;
  return { activeIsHost: document.activeElement === h, deepActive: a && a.className, ringColor: ring, boxShadow: shadowCss,
    ringShown: shadowCss.includes(ring) }; })()`);
const gutter = () => ext.evaluate(`[...${shadow}.shadowRoot.querySelectorAll('.cm-lineNumbers .cm-gutterElement')]
  .filter((e) => e.style.visibility !== 'hidden' && e.textContent).map((e) => e.textContent)`);
// Valid for an agent and for a template (a template layer must start with a ## heading).
const text = "## Fixture notes\nPrefer short answers.\nLine three.";
await ext.keyboard.press("i");
await ext.keyboard.type(text);
await ext.keyboard.press("Escape");
await sleep(150);
out.gutterAtLine3 = await gutter();
await ext.keyboard.press("k");
await sleep(150);
out.gutterAtLine2 = await gutter();
out.relativeLineNumbers = JSON.stringify(out.gutterAtLine3) === '["2","1","3"]' && JSON.stringify(out.gutterAtLine2) === '["1","2","1"]';
await sleep(600); // let the 300 ms dry run go out first, so it is not confused with the save
const before = requests.length;
await ext.keyboard.type(":w");
await ext.keyboard.press("Enter");
await ext.waitForFunction(() => /Saved · rev/.test(document.body.innerText), { timeout: 5000 }).catch(() => null);
await sleep(500);
const puts = requests.slice(before).filter((r) => r.method === "PUT" && r.path.startsWith("/api/extensions/hub/"));
out.hubPuts = puts.map((r) => ({ path: r.path, dry_run: JSON.parse(r.body).dry_run, content: JSON.parse(r.body).content }));
out.savedStatus = await ext.evaluate(() => [...document.querySelectorAll('[role="status"]')].map((e) => e.textContent).find((t) => /Saved/.test(t)) || "");
await ext.waitForSelector("[data-dtech-editor]:not([hidden])", { timeout: 5000 }).catch(() => null);
out.remountedWithSavedText = await ext.evaluate(`${shadow}?.shadowRoot?.querySelector('.cm-content')?.innerText.trim() === ${JSON.stringify(text)}`);

// 2. A full load of /monitor never asks for the bundle.
const mon = await open();
mon.__name = "monitor";
const monStart = requests.length;
await mon.goto(`${first.origin}/monitor${fragment}`, { waitUntil: "networkidle0" });
await sleep(1000);
out.monitorRequestedEditor = requests.slice(monStart).some((r) => r.page === "monitor" && r.path === "/editor.min.js");

out.violations = violations;
out.cspConsole = consoleLines.filter((l) => /Trusted Type|Content Security Policy/i.test(l));
out.pageErrors = pageErrors;
out.console = consoleLines;
out.failedResponses = responses;
const checks = {
  mounted: out.mounted === true,
  delegatesFocus: out.shadow?.delegatesFocus === true && out.focus.activeIsHost && /cm-content/.test(out.focus.deepActive || ""),
  focusRing: out.focus.ringShown,
  relativeLineNumbers: out.relativeLineNumbers,
  oneHubPut: out.hubPuts.length === 1 && out.hubPuts[0].dry_run === false,
  savedByRust: /Saved · rev/.test(out.savedStatus) && out.remountedWithSavedText === true,
  noViolations: out.violations.length === 0 && out.cspConsole.length === 0 && out.pageErrors.length === 0,
  monitorSkipsEditor: out.monitorRequestedEditor === false,
};
out.checks = checks;
out.ok = Object.values(checks).every(Boolean);
console.log(redact(JSON.stringify(out, null, 1)));
await browser.close();
process.exit(out.ok ? 0 : 1);

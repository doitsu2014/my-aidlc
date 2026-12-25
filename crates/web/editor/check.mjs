// Headless Chrome evidence for the editor and the P6 pages in the real app (spec AC1, AC3-AC10, AC13, AC16).
// Usage: node check.mjs '<first-open URL with #token=…>' as dtech-aidlc-web prints it. A hub URL (/board…) runs
// the hub checks; any other URL (Mode 1) runs the read-only checks. The hub needs one intent waiting at a human
// gate (for the gate reason editor). Prints JSON (the token is redacted) and exits non-zero if a check fails.
// Nothing here is a test fixture: run it by hand against a throwaway server. It saves nothing on the server
// except one hub-layer `:w` and one New task `:wq`; the Settings save is answered in the browser.
import fs from "node:fs";
import puppeteer from "puppeteer-core";

const CHROME = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const PROFILE = "/private/tmp/claude-501/p6-loop/chrome";
const first = new URL(process.argv[2] || "");
const fragment = first.hash; // carries the token; never printed
const hub = first.pathname.startsWith("/board");
const redact = (s) => String(s).split(fragment).join("#<redacted>").replace(/token=[^&\s"']+/g, "token=<redacted>");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// A fresh profile, so the Vim switch starts off and storage holds only what this run writes.
fs.rmSync(PROFILE, { recursive: true, force: true });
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
const dialogs = [];

// `bundle(req)` may answer the /editor.min.js request itself (return true) instead of letting it through.
async function open(name, bundle) {
  const page = await browser.newPage();
  page.__name = name;
  await page.setViewport({ width: 1440, height: 900 });
  await page.exposeFunction("__dtechViolation", (v) => violations.push(v));
  await page.evaluateOnNewDocument(() => {
    document.addEventListener("securitypolicyviolation", (e) =>
      window.__dtechViolation({ directive: e.violatedDirective, blocked: e.blockedURI, source: e.sourceFile, line: e.lineNumber, sample: e.sample }));
  });
  page.on("console", (m) => consoleLines.push(`${name} ${m.type()}: ${m.text()}`));
  page.on("pageerror", (e) => pageErrors.push(`${name}: ${e.message}`));
  page.on("dialog", async (d) => {
    dialogs.push(`${name}: ${d.type()} ${d.message()}`);
    await d.dismiss();
  });
  page.on("response", (r) => {
    const u = new URL(r.url());
    if (r.status() >= 400 && !page.__expect404) responses.push(`${name} ${r.request().method()} ${u.pathname} ${r.status()}`);
  });
  page.on("request", (r) => {
    const u = new URL(r.url());
    requests.push({ page: name, method: r.method(), path: u.pathname, body: r.postData() || "" });
  });
  if (bundle) {
    await page.setRequestInterception(true);
    page.on("request", (r) => {
      if (new URL(r.url()).pathname === "/editor.min.js" && bundle(r)) return;
      r.continue();
    });
  }
  return page;
}
const go = (page, path, extra = "", waitUntil = "networkidle0") => page.goto(`${first.origin}${path}${fragment}${extra}`, { waitUntil });
const since = (n, f) => requests.slice(n).filter(f);
const writes = (n) => since(n, (r) => r.method !== "GET" && !(r.method === "PUT" && /"dry_run":true/.test(r.body)))
  .map((r) => `${r.method} ${r.path}`);

// The editor inside `root` (a CSS selector; the first editor on the page by default).
const ED = (root = "body") => ({
  state: (p) => p.evaluate((root) => {
    const ed = document.querySelector(root)?.querySelector(".ed");
    const h = ed?.querySelector("[data-dtech-editor]");
    const sw = ed?.querySelector("[role=switch]");
    const st = ed?.querySelector(".ed-status");
    const c = h?.shadowRoot?.querySelector(".cm-content");
    const value = c && [...c.querySelectorAll(".cm-line")].map((l) => [...l.childNodes]
      .filter((n) => !(n.nodeType === 1 && n.classList.contains("cm-placeholder"))).map((n) => n.textContent).join("")).join("\n");
    return {
      mounted: !!h && !h.hidden && !!c, hostId: h?.id || null, textarea: !!ed?.querySelector("textarea"),
      switchChecked: sw?.getAttribute("aria-checked"), switchDisabled: !!sw?.disabled, ex: ed?.dataset.ex,
      pill: st?.firstElementChild?.textContent, lineCol: st?.lastElementChild?.textContent,
      error: st?.querySelector(".text-err")?.textContent || "", value,
      placeholder: c?.querySelector(".cm-placeholder")?.textContent || null,
      focused: document.activeElement === h,
      gutter: h?.shadowRoot && [...h.shadowRoot.querySelectorAll(".cm-lineNumbers .cm-gutterElement")]
        .filter((e) => e.style.visibility !== "hidden" && e.textContent).map((e) => e.textContent),
    };
  }, root),
  focus: (p) => p.evaluate((root) => document.querySelector(root).querySelector(".ed [data-dtech-editor]").focus(), root),
  mounted: (p, timeout = 15000) => p.waitForFunction((root) => {
    const h = document.querySelector(root)?.querySelector(".ed [data-dtech-editor]");
    return h && !h.hidden && h.shadowRoot?.querySelector(".cm-content");
  }, { timeout }, root).then(() => true, () => false),
});
const ed = ED();
const typeKeys = async (p, keys) => {
  await p.keyboard.type(keys);
  await sleep(60);
};
const ex = async (p, cmd) => {
  await p.keyboard.press("Escape");
  await typeKeys(p, cmd);
  await p.keyboard.press("Enter");
  await sleep(400);
};
const withKey = async (p, mod, key) => {
  await p.keyboard.down(mod);
  await p.keyboard.press(key);
  await p.keyboard.up(mod);
};
const overlays = (p) => p.evaluate(() => document.querySelectorAll('[aria-modal="true"]').length);
// The resolved --color-accent-ring, and whether the element's box-shadow or outline carries it.
const ring = (p, selector) => p.evaluate((selector) => {
  const probe = document.body.appendChild(document.createElement("i"));
  probe.style.color = "var(--color-accent-ring)";
  const color = getComputedStyle(probe).color;
  probe.remove();
  const el = document.querySelector(selector);
  const cs = el && getComputedStyle(el);
  return { selector, color, boxShadow: cs?.boxShadow, outlineColor: cs?.outlineColor,
    shown: !!cs && (cs.boxShadow.includes(color) || cs.outlineColor === color) };
}, selector);
// Presses each page shortcut with focus in the editor: nothing may open and nothing may be sent.
async function shortcutsStayInEditor(p) {
  const n = requests.length;
  const before = await overlays(p);
  await ed.focus(p);
  for (const k of ["A", "R", "N", "?"]) await typeKeys(p, k);
  await withKey(p, "Control", "k");
  await withKey(p, "Meta", "k");
  await sleep(400);
  const st = await ed.state(p);
  return { overlaysBefore: before, overlaysAfter: await overlays(p), writes: writes(n), stillFocused: st.focused, value: st.value };
}

const out = { mode: hub ? "hub" : "mode1" };
const checks = {};

if (hub) {
  // AC4: a bundle that fails to load leaves the styled textarea and a disabled switch.
  const fb = await open("fallback", (r) => {
    r.respond({ status: 404, contentType: "text/plain", body: "not found" });
    return true;
  });
  fb.__expect404 = true;
  await go(fb, "/board/extensions");
  await sleep(2500);
  out.fallback = await ed.state(fb);
  checks.fallbackKeepsTextarea = out.fallback.textarea && !out.fallback.mounted && out.fallback.switchDisabled;
  await fb.close();

  // AC4: the caret and focus survive the swap from the textarea to the editor.
  let held;
  const cp = await open("caret", (r) => {
    held = r;
    return true;
  });
  await go(cp, "/board/extensions", "", "domcontentloaded"); // the held bundle keeps the network busy
  await cp.waitForSelector(".ed textarea", { timeout: 15000 });
  await sleep(1500); // hydrated; the bundle request is held
  await cp.focus(".ed textarea");
  await cp.evaluate(() => document.querySelector(".ed textarea").select());
  await typeKeys(cp, "abcdef");
  await cp.evaluate(() => document.querySelector(".ed textarea").setSelectionRange(3, 3));
  out.caretHeld = !!held;
  held?.continue();
  await ed.mounted(cp);
  await sleep(300);
  out.caret = await ed.state(cp);
  checks.caretAndFocusSurvive = out.caret.mounted && !out.caret.textarea && out.caret.focused && out.caret.lineCol === "1:4" && out.caret.value === "abcdef";
  await cp.close();

  // AC1, AC4, AC6, AC8, AC9, AC16 on the Extensions hub editor.
  const ext = await open("extensions");
  await go(ext, "/board/extensions");
  out.mounted = await ed.mounted(ext);
  out.editorRequest = since(0, (r) => r.page === "extensions" && r.path === "/editor.min.js").map((r) => `${r.method} ${r.path}`);
  out.shadow = await ext.evaluate(() => {
    const h = document.querySelector(".ed [data-dtech-editor]");
    const r = h?.shadowRoot;
    return r && { mode: r.mode, delegatesFocus: r.delegatesFocus, adoptedStyleSheets: r.adoptedStyleSheets.length,
      documentStyleElements: document.querySelectorAll("style").length };
  });
  out.extInitial = await ed.state(ext);
  // Vim off (AC9): plain typing, Tab leaves, Esc does nothing; absolute line numbers.
  await ed.focus(ext);
  await sleep(100);
  out.delegatedFocus = await ext.evaluate(() => {
    const h = document.querySelector(".ed [data-dtech-editor]");
    return { activeIsHost: document.activeElement === h, deepActive: h.shadowRoot.activeElement?.className || "" };
  });
  out.editorRing = await ring(ext, ".ed");
  await withKey(ext, "Meta", "a");
  await ext.keyboard.press("Backspace");
  await typeKeys(ext, "one\ntwo\nthree");
  // Typing over a multi-line selection must not let the browser write a style attribute.
  await withKey(ext, "Meta", "a");
  await typeKeys(ext, "one\ntwo\ni:j");
  const typed = await ed.state(ext);
  await ext.keyboard.press("Escape");
  await sleep(100);
  const afterEsc = await ed.state(ext);
  await ext.keyboard.press("Tab");
  await sleep(100);
  const afterTab = await ed.state(ext);
  out.vimOff = { typed: typed.value, pill: typed.pill, gutter: typed.gutter, escKeeps: afterEsc.value === typed.value && afterEsc.focused,
    tabLeaves: !afterTab.focused && afterTab.value === typed.value };
  checks.vimOffIsPlain = out.extInitial.switchChecked === "false" && typed.pill === "Plain" && typed.value.endsWith("i:j")
    && out.vimOff.escKeeps && out.vimOff.tabLeaves && JSON.stringify(typed.gutter) === '["1","2","3"]';
  out.shortcutsInExtEditor = await shortcutsStayInEditor(ext);
  // Vim on: the switch writes only the vim key; relative numbers; :w saves through the Save closure.
  await ext.click(".ed [role=switch]");
  await sleep(300);
  out.storage = await ext.evaluate(() => ({ keys: Object.keys(localStorage).sort(), vim: localStorage.getItem("dtech-aidlc.vim") }));
  checks.switchWritesOnlyVimKey = out.storage.vim === "true" && out.storage.keys.every((k) => k === "dtech-aidlc.theme" || k === "dtech-aidlc.vim");
  await ed.focus(ext);
  await typeKeys(ext, "ggdG");
  const text = "## Fixture notes\nPrefer short answers.\nLine three.";
  await typeKeys(ext, "i");
  await typeKeys(ext, text);
  await ext.keyboard.press("Escape");
  await sleep(150);
  const atLine3 = await ed.state(ext);
  await typeKeys(ext, "k");
  await sleep(150);
  const atLine2 = await ed.state(ext);
  out.vimOn = { pill: atLine3.pill, gutterAtLine3: atLine3.gutter, gutterAtLine2: atLine2.gutter };
  checks.relativeLineNumbers = atLine3.pill === "NORMAL" && JSON.stringify(atLine3.gutter) === '["2","1","3"]' && JSON.stringify(atLine2.gutter) === '["1","2","1"]';
  await sleep(600); // the 300 ms dry run goes out first, so it is not confused with the save
  let n = requests.length;
  await ex(ext, ":w");
  await ext.waitForFunction(() => /Saved · rev/.test(document.body.innerText), { timeout: 5000 }).catch(() => null);
  await sleep(500);
  const puts = since(n, (r) => r.method === "PUT" && r.path.startsWith("/api/extensions/hub/"));
  out.hubPuts = puts.map((r) => ({ path: r.path, dry_run: JSON.parse(r.body).dry_run }));
  out.saved = await ext.evaluate(() => /Saved · rev/.test(document.body.innerText));
  checks.validWriteSavesOnce = out.hubPuts.length === 1 && out.hubPuts[0].dry_run === false && out.saved;
  // An invalid draft: no save, and the status line names the error.
  await ed.mounted(ext, 5000);
  await ed.focus(ext);
  await typeKeys(ext, "ggdG");
  await typeKeys(ext, "i");
  await typeKeys(ext, "---\nmodel: opus\n---\n## Notes\nx");
  await ext.keyboard.press("Escape");
  await sleep(900);
  n = requests.length;
  await ex(ext, ":w");
  await sleep(300);
  const bad = await ed.state(ext);
  out.invalidWrite = { error: bad.error, savePuts: since(n, (r) => r.method === "PUT" && /"dry_run":false/.test(r.body)).length };
  checks.invalidWriteSavesNothing = out.invalidWrite.savePuts === 0 && bad.error.startsWith("E: ");
  // The switch survives a reload.
  await ext.reload({ waitUntil: "networkidle0" });
  await ed.mounted(ext);
  await sleep(300);
  const reloaded = await ed.state(ext);
  out.reload = { switchChecked: reloaded.switchChecked, pill: reloaded.pill };
  checks.switchSurvivesReload = reloaded.switchChecked === "true" && reloaded.pill === "NORMAL";
  await ext.close();

  // AC7, AC8, AC4 id: the gate reason editor (Vim on) on an intent that waits at a human gate.
  const gate = await open("gate");
  await go(gate, "/board");
  let intent = await gate.evaluate(() => document.querySelector('a[href*="/board/intent/"]')?.getAttribute("href"));
  const tasks = await gate.evaluate(() => [...new Set([...document.querySelectorAll('a[href*="/board/task/"]')].map((a) => a.getAttribute("href")))]);
  for (const task of intent ? [] : tasks) {
    await go(gate, new URL(task, first.origin).pathname);
    intent = await gate.evaluate(() => document.querySelector('a[href*="/board/intent/"]')?.getAttribute("href"));
    if (intent) break;
  }
  out.gateIntent = intent ? new URL(intent, first.origin).pathname : null;
  if (out.gateIntent) {
    await go(gate, out.gateIntent);
    await ed.mounted(gate);
    await sleep(300);
    out.gateEditor = await ed.state(gate);
    checks.gateHostTakesId = out.gateEditor.hostId === "gate-reason" && !out.gateEditor.textarea && out.gateEditor.ex === "";
    await gate.evaluate(() => document.activeElement?.blur());
    await typeKeys(gate, "r");
    await sleep(200);
    out.gateR = await gate.evaluate(() => document.activeElement?.id || "");
    checks.rFocusesReason = out.gateR === "gate-reason";
    out.shortcutsInGateEditor = await shortcutsStayInEditor(gate);
    n = requests.length;
    await ed.focus(gate);
    for (const c of [":w", ":wq", ":x"]) await ex(gate, c);
    out.gateExWrites = writes(n);
    checks.gateExSendsNothing = out.gateExWrites.length === 0;
  } else {
    checks.gateFixtureFound = false;
  }
  await gate.close();
  for (const [k, s] of [["shortcutsInExtEditor", out.shortcutsInExtEditor], ["shortcutsInGateEditor", out.shortcutsInGateEditor]]) {
    checks[k] = !!s && s.overlaysAfter === s.overlaysBefore && s.writes.length === 0 && s.stillFocused;
  }

  // AC5, AC10 and the placeholder: the New task description (Vim on) in its modal.
  const board = await open("board");
  await go(board, "/board");
  const openNewTask = async () => {
    await board.evaluate(() => [...document.querySelectorAll("button")].find((b) => /New task/.test(b.textContent))?.click());
    return ed.mounted(board);
  };
  out.newTaskMounted = await openNewTask();
  await sleep(300);
  const fresh = await ed.state(board);
  out.newTaskPlaceholder = fresh.placeholder;
  checks.placeholderShown = fresh.placeholder === "What should change, and why?";
  await ed.focus(board);
  await typeKeys(board, "i");
  await typeKeys(board, "desc");
  await board.keyboard.press("Escape");
  await sleep(150);
  const esc1 = { pill: (await ed.state(board)).pill, modal: (await overlays(board)) > 0 };
  await board.keyboard.press("Escape");
  await sleep(150);
  const esc2 = { modal: (await overlays(board)) > 0 };
  const d0 = dialogs.length;
  await ex(board, ":q");
  out.newTaskQuit = { esc1, esc2, dialogs: dialogs.slice(d0), openAfterDismiss: (await overlays(board)) > 0 };
  n = requests.length;
  const e0 = pageErrors.length;
  await ex(board, ":q!");
  out.newTaskForceQuit = { closed: (await overlays(board)) === 0, writes: writes(n), pageErrors: pageErrors.slice(e0) };
  checks.modalEscAndQuit = esc1.pill === "NORMAL" && esc1.modal && esc2.modal && out.newTaskQuit.dialogs.length === 1
    && /confirm/.test(out.newTaskQuit.dialogs[0]) && out.newTaskQuit.openAfterDismiss
    && out.newTaskForceQuit.closed && out.newTaskForceQuit.writes.length === 0 && out.newTaskForceQuit.pageErrors.length === 0;
  await openNewTask();
  await sleep(300);
  await board.focus('[aria-modal="true"] input[maxlength="200"]');
  await typeKeys(board, "Check task");
  await ed.focus(board);
  await typeKeys(board, "i");
  await typeKeys(board, "Created by :wq.");
  n = requests.length;
  await ex(board, ":wq");
  await board.waitForFunction(() => location.pathname.startsWith("/board/task/"), { timeout: 5000 }).catch(() => null);
  out.newTaskWq = { posts: since(n, (r) => r.method === "POST").map((r) => r.path), path: await board.evaluate(() => location.pathname) };
  checks.wqCreatesTask = out.newTaskWq.posts.length === 1 && out.newTaskWq.posts[0] === "/api/tasks" && out.newTaskWq.path.startsWith("/board/task/");
  await board.close();

  // AC13, AC16: Settings → Workflow. The save is answered here, so the hub's policy never changes.
  const set = await open("settings");
  await set.setRequestInterception(true);
  let workflowBody = null;
  set.on("request", (r) => {
    if (r.method() === "PUT" && new URL(r.url()).pathname === "/api/settings/workflow") {
      workflowBody = JSON.parse(r.postData() || "{}");
      r.respond({ status: 200, contentType: "application/json", body: "{}" });
    } else r.continue();
  });
  await go(set, "/settings", "&workflow");
  await set.waitForSelector("#policy-preview", { timeout: 10000 }).catch(() => null);
  const wf = () => set.evaluate(() => ({
    preview: document.querySelector("#policy-preview")?.textContent,
    callout: document.querySelector("#policy-preview")?.parentElement?.textContent,
    unsaved: /Unsaved changes/.test(document.body.innerText),
    plan: document.querySelector('[aria-label="plan gate"] [aria-pressed="true"]')?.textContent,
    groups: document.querySelectorAll('.policy [role="group"]').length,
  }));
  const loaded = await wf();
  await set.click('[aria-label="plan gate"] button:nth-child(2)');
  const toggled = await wf();
  await set.evaluate(() => [...document.querySelectorAll("button")].find((b) => b.textContent === "Discard")?.click());
  const discarded = await wf();
  await set.click('[aria-label="plan gate"] button:nth-child(2)');
  await set.evaluate(() => [...document.querySelectorAll("button")].find((b) => b.textContent === "Save")?.click());
  await sleep(500);
  const saved = await wf();
  out.workflow = { loaded, toggled, discarded, saved, bodyKeys: workflowBody && Object.keys(workflowBody).sort() };
  checks.policyPreviewDefault = loaded.groups === 6 && !loaded.unsaved
    && loaded.preview === "Runs go Plan → Test unattended, then wait for you at Deploy and Maintain"
    && loaded.callout.endsWith("2 human gates per intent (default).");
  checks.saveBar = toggled.unsaved && toggled.plan === "human" && toggled.preview === "Runs wait for you at Plan, Deploy and Maintain"
    && !discarded.unsaved && discarded.plan === loaded.plan && discarded.preview === loaded.preview
    && JSON.stringify(out.workflow.bodyKeys) === '["auto_compact","gates","max_parallel","stage_timeout"]' && !saved.unsaved;
  // Keyboard focus: a section tab (moved with ArrowDown) and a segment show the accent ring.
  await set.focus("#tab-workflow");
  await set.keyboard.press("ArrowDown");
  await sleep(200);
  out.tabRing = await ring(set, "#tab-agents");
  await set.keyboard.press("ArrowUp");
  await sleep(300);
  await set.waitForSelector('[aria-label="design gate"] button', { timeout: 5000 }).catch(() => null);
  await set.keyboard.press("Shift");
  await set.evaluate(() => document.querySelector('[aria-label="design gate"] button').focus());
  out.segmentRing = await ring(set, '[aria-label="design gate"] button');
  checks.focusRings = out.editorRing.shown && out.tabRing.shown && out.segmentRing.shown;
  await set.close();
} else {
  // Mode 1: Extensions is read-only, with no editor and no bundle request; Settings has Machine only.
  const ext = await open("extensions");
  await go(ext, "/extensions");
  await sleep(800);
  out.mode1Extensions = await ext.evaluate(() => ({
    readOnly: /read-only in Mode 1/.test(document.body.innerText),
    copyPath: !!document.querySelector('button[aria-label^="Copy path"]'),
    editors: document.querySelectorAll("[data-dtech-editor]").length,
    save: /Save hub layer/.test(document.body.innerText),
  }));
  out.mode1EditorRequested = since(0, (r) => r.path === "/editor.min.js").length > 0;
  checks.mode1ReadOnly = out.mode1Extensions.readOnly && out.mode1Extensions.copyPath && out.mode1Extensions.editors === 0
    && !out.mode1Extensions.save && !out.mode1EditorRequested;
  await go(ext, "/settings");
  out.mode1SettingsTabs = await ext.evaluate(() => document.querySelectorAll('[role="tab"]').length);
  checks.mode1SettingsMachineOnly = out.mode1SettingsTabs === 2;
  await ext.close();
}

// AC3: a full load of /monitor never asks for the bundle.
const mon = await open("monitor");
const monStart = requests.length;
await go(mon, "/monitor");
await sleep(1000);
out.monitorRequestedEditor = since(monStart, (r) => r.page === "monitor" && r.path === "/editor.min.js").length > 0;
checks.monitorSkipsEditor = out.monitorRequestedEditor === false;

out.violations = violations;
out.cspConsole = consoleLines.filter((l) => /Trusted Type|Content Security Policy/i.test(l));
out.pageErrors = pageErrors;
out.dialogs = dialogs;
out.console = consoleLines;
out.failedResponses = responses;
if (hub) {
  checks.mounted = out.mounted === true;
  checks.delegatesFocus = out.shadow?.delegatesFocus === true && out.delegatedFocus.activeIsHost && /cm-content/.test(out.delegatedFocus.deepActive);
}
checks.noViolations = out.violations.length === 0 && out.cspConsole.length === 0 && out.pageErrors.length === 0;
out.checks = checks;
out.ok = Object.values(checks).every(Boolean);
console.log(redact(JSON.stringify(out, null, 1)));
await browser.close();
process.exit(out.ok ? 0 : 1);

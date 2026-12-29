// Headless Chrome check of Markdown and Mermaid in the real app: diagrams draw, recover from a renderer failure,
// and say why one is not drawn (intent do-t-0013).
// Usage: node check.mjs
// Builds a throwaway hub (temp dir) with synthetic documents, serves it with the debug build (`--no-run`: no agent
// session ever starts) and drives it with headless Chrome. Faults are made in the browser, by answering
// `/mermaid-frame` in its place; the server is not changed. First run, at the repo root:
//   cargo leptos build --release --frontend-only
//   touch crates/web/build.rs && cargo build --locked -p dtech-aidlc -p dtech-aidlc-web
// Env: CHROME (default /usr/bin/google-chrome), BIN_DIR (default ../../../target/debug), SHOTS=<dir> (optional PNGs).
// Prints one `ok <name>` or `FAIL <name>` line per check, never the token, and exits non-zero on a failure.
// A `note request_failed <path> <reason> after <n> ms` line says why a page file did not load; it changes no result.
// CI runs it in the `site` job. Needs Node 22.12 or newer (puppeteer-core); takes about 4 minutes.
// Waits are measured with the monotonic `performance.now()`: a wall clock that jumps would shift them.
//
// Expected on a build without the fix (BIN_DIR=<old build>/target/debug); with the fix all 26 print `ok`:
//   FAIL (14): first_load_503, first_load_reset, next_document_after_failure, slow_load_12s, late_load_35s,
//     first_load_hangs, slow_queue_over_10s, one_stuck_diagram, renderer_message, try_again_keyboard, limit_too_many,
//     limit_source, limit_picture, no_page_errors_after_switching.
//   ok (12): all_task_diagrams, all_intent_diagrams, all_spec_diagrams, theme_switch_rerenders,
//     invalid_block_shows_error_and_source, text_after_invalid_block_renders, script_text_is_inert,
//     no_frame_request_without_mermaid, no_csp_violations, no_page_errors, narrow_390_drawn, narrow_390.
// `no_page_errors` covers only fault-free pages where no diagram is removed. `narrow_390` guards the layout of the new
// message; the old, shorter one fits too, so it does not prove a fix.
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import puppeteer from "puppeteer-core";

const here = path.dirname(fileURLToPath(import.meta.url));
const CHROME = process.env.CHROME || "/usr/bin/google-chrome";
const bin = path.resolve(process.env.BIN_DIR || path.join(here, "../../../target/debug"));
const shots = process.env.SHOTS && path.resolve(process.env.SHOTS);
if (shots) fs.mkdirSync(shots, { recursive: true });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// Resolved: the macOS temp folder is a symlink.
const tmp = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "mermaid-check-")));
const home = path.join(tmp, "home");
const hub = path.join(tmp, "hub");
const env = { ...process.env, DTECH_AIDLC_HOME: home, DTECH_AIDLC_ACTOR: "tester", DTECH_AIDLC_TELEMETRY: "off", DTECH_AIDLC_CLAUDE: "/usr/bin/false" };
delete env.DTECH_AIDLC_ROOT;

let fragment = ""; // `#token=...` of the server under test
const redact = (s) => (fragment ? String(s).split(fragment).join("#<redacted>") : String(s)).replace(/token=[^&\s"']+/g, "token=<redacted>");
const cli = (...args) => {
  const r = spawnSync(path.join(bin, "dtech-aidlc"), args, { cwd: hub, env, encoding: "utf8" });
  if (r.status !== 0) throw new Error(`dtech-aidlc ${args[0]}: ${r.error ?? r.stderr}`);
  return r.stdout.trim();
};

// ---- Synthetic documents ----

const MAX_DIAGRAMS = 20;
const MAX_SOURCE_CHARS = 50_000;
const MAX_SVG_BYTES = 2 * 1024 * 1024;
const VALID = [
  "flowchart LR\n  A[Read spec] --> B{Decide gate}\n  B -->|yes| C[Build]\n  B -->|no| A",
  "sequenceDiagram\n  participant P as Person\n  participant H as Hub\n  P->>H: Open the task\n  H-->>P: Show the diagram",
  "stateDiagram-v2\n  [*] --> Pending\n  Pending --> Rendered: picture\n  Rendered --> [*]",
  "classDiagram\n  class Task {\n    +String title\n    +open()\n  }\n  Task --> Intent",
  "erDiagram\n  TASK ||--o{ INTENT : has\n  INTENT ||--|{ STAGE : runs",
];
const INVALID = "this is not mermaid\n  A --> ";
const block = (source) => `\`\`\`mermaid\n${source}\n\`\`\``;
const doc = (title, sources) => [`# ${title}`, ...sources.map((s, i) => `Part ${i + 1}.\n\n${block(s)}`), "Final paragraph."].join("\n\n");
const numbered = (n) => Array.from({ length: n }, (_, i) => `flowchart LR\n  A${i}[Step ${i + 1}] --> B${i}[Done]`);
/** A valid source whose text in the page (with its last line end) is one character over the limit. */
const tooLong = () => {
  const start = "flowchart LR\n  A[Start] --> B[End]\n%% ";
  return start + "x".repeat(MAX_SOURCE_CHARS - start.length);
};

function seed() {
  fs.mkdirSync(hub, { recursive: true });
  cli("init", "--hub", hub);
  const task = (title, description) => {
    const made = JSON.parse(cli("task", "new", title, "--description", description, "--json"));
    return `/board/task/${made.id}`;
  };
  const intent = (title, stage, documents) => {
    const { id } = JSON.parse(cli("start", title, "--json"));
    const dir = path.join(hub, ".dtech-aidlc/intents", id);
    const file = path.join(dir, "state.json");
    const state = JSON.parse(fs.readFileSync(file, "utf8"));
    state.stage = stage;
    for (const [name, artifact, text] of documents) {
      fs.writeFileSync(path.join(dir, artifact), text);
      state.stages[name] = { ...state.stages[name], status: "approved", at: new Date().toISOString() };
    }
    fs.writeFileSync(file, JSON.stringify(state, null, 2));
    return `/board/intent/${id}`;
  };
  const planned = ["plan", "intent.md", doc("Sample intent", VALID.slice(0, 3))];
  return {
    mixed: task("Mixed diagrams", `${doc("Mixed", VALID)}\n\n<script>window.pwned = 1</script>\n\n${block(INVALID)}\n\nText after the invalid block.`),
    five: task("Five diagrams", doc("Five", VALID)),
    six: task("Six diagrams", doc("Six", numbered(6))),
    many: task("Many diagrams", doc("Many", numbered(MAX_DIAGRAMS + 2))),
    long: task("Long diagram", doc("Long", [tooLong()])),
    single: task("One diagram", doc("One", VALID.slice(0, 1))),
    // Each intent page opens its newest report, so no diagram is removed from these pages.
    intent: intent("Sample with an intent", "design", [planned]),
    spec: intent("Sample with a spec", "build", [planned, ["design", "spec.md", doc("Sample spec", VALID)]]),
  };
}

// ---- The server under test ----

let server;
async function serve() {
  const port = 20000 + Math.floor(Math.random() * 20000);
  server = spawn(path.join(bin, "dtech-aidlc-web"), ["--no-run", "--port", String(port), "--hub", path.basename(hub)], { cwd: home, env, stdio: ["ignore", "ignore", "pipe"] });
  const url = await new Promise((resolve, reject) => {
    let log = "";
    const timer = setTimeout(() => reject(new Error(`no startup line: ${log}`)), 30000);
    server.once("error", reject);
    server.stderr.on("data", (d) => {
      log += d;
      const found = log.match(/http:\/\/127\.0\.0\.1:\d+\/board#token=\S+/);
      if (found) { clearTimeout(timer); resolve(new URL(found[0])); }
    });
  });
  fragment = url.hash;
  return url.origin;
}
const stop = () => new Promise((r) => {
  if (!server || server.exitCode !== null || server.signalCode !== null) return r();
  server.once("exit", r);
  server.kill();
});

// ---- Checks ----

const reported = new Map();
function report(name, failure) {
  if (reported.has(name)) return;
  reported.set(name, !failure);
  console.log(redact(failure ? `FAIL ${name}: ${failure}` : `ok ${name}`));
}
const expect = (ok, message) => { if (!ok) throw new Error(message); };
const reason = (e) => String(e?.message ?? e).split("\n")[0].slice(0, 400);
/** Runs one check; a thrown error is its failure and never stops the others. */
async function check(name, body) {
  try { await body(); report(name); } catch (e) { report(name, reason(e)); }
}
/** Several checks on one page: the ones it never reached fail too. */
async function group(names, body) {
  let failure = "not reached";
  try { await body(); } catch (e) { failure = reason(e); }
  for (const name of names) report(name, failure);
}

// ---- Faults: what the browser gets for `/mermaid-frame` ----

const unavailable = (request) => request.respond({ status: 503, contentType: "text/plain", body: "busy" });
const reset = (request) => request.abort("connectionreset");
const real = (request) => request.continue();
const unanswered = () => {};
const held = (ms) => async (request) => { await sleep(ms); await request.continue(); };
/** A frame that says `ready`, then handles each request with `script` (`job`, `reply` in scope). */
const stub = (script) => (request) => request.respond({
  status: 200,
  contentType: "text/html",
  body: `<!DOCTYPE html><script>
    const reply = (m) => parent.postMessage(m, "*");
    const svg = (extra) => '<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40" viewBox="0 0 80 40"><rect width="80" height="40" fill="gray"/>' + extra + '</svg>';
    let last = Promise.resolve();
    addEventListener("message", (e) => { const job = e.data; if (job.kind === "render") { ${script} } });
    reply({ kind: "ready" });
  </script>`,
});
const silent = stub("");
const drawsIn = (ms) => stub(`last = last.then(() => new Promise((r) => setTimeout(r, ${ms}))).then(() => reply({ kind: "svg", id: job.id, svg: svg("") }));`);
const drawsHuge = stub(`reply({ kind: "svg", id: job.id, svg: svg("<!--" + "x".repeat(${MAX_SVG_BYTES}) + "-->") });`);
/** `first` for the first request, the real frame for every later one. */
const onlyFirst = (first) => (request, n) => (n === 1 ? first(request) : real(request));

// ---- Pages ----

let browser, origin;
const violations = [];

/** Opens `address`, runs `body(page, seen)` within `limit`, and always closes the page (Chrome slows background tabs). */
async function withPage(address, { frame = real, limit = 60000 } = {}, body) {
  const page = await browser.newPage();
  const seen = { frames: 0, errors: [], frame };
  let timer;
  try {
    await page.setViewport({ width: 1280, height: 900 });
    page.on("pageerror", (e) => seen.errors.push(reason(e)));
    // Information only: why a page file did not load. `/mermaid-frame` is left out: its faults are made on purpose.
    const asked = new Map();
    const note = (request, why) => {
      const { pathname } = new URL(request.url());
      if (pathname === "/mermaid-frame" || why === "net::ERR_ABORTED") return;
      console.log(redact(`note request_failed ${pathname} ${why} after ${Math.round(performance.now() - asked.get(request))} ms`));
    };
    page.on("request", (request) => asked.set(request, performance.now()));
    page.on("requestfailed", (request) => note(request, request.failure()?.errorText));
    page.on("response", (response) => { if (response.status() >= 400) note(response.request(), `status ${response.status()}`); });
    await page.exposeFunction("__violation", (v) => violations.push(`${address}: ${v}`));
    await page.evaluateOnNewDocument(() => {
      document.addEventListener("securitypolicyviolation", (e) => window.__violation(`${e.violatedDirective} ${e.blockedURI} ${e.sample}`));
      // Every state a diagram passes through, so a message that shows only briefly is caught too.
      window.__states = [];
      const note = (f) => window.__states.push({ state: f.dataset.state, reason: f.dataset.reason ?? "", at: performance.now() });
      new MutationObserver((changes) => {
        for (const c of changes) {
          if (c.type === "attributes") note(c.target);
          for (const n of c.addedNodes) if (n.nodeType === 1) [n, ...n.querySelectorAll("*")].filter((e) => e.matches(".md-mermaid")).forEach(note);
        }
      }).observe(document, { subtree: true, childList: true, attributes: true, attributeFilter: ["data-state", "data-reason"] });
    });
    await page.setRequestInterception(true);
    page.on("request", (request) => {
      const isFrame = new URL(request.url()).pathname === "/mermaid-frame";
      if (isFrame) seen.frames += 1;
      // The page may close while an answer is held back.
      Promise.resolve(isFrame ? seen.frame(request, seen.frames) : request.continue()).catch(() => {});
    });
    const work = (async () => {
      await page.goto(`${origin}${address}${fragment}`, { waitUntil: "domcontentloaded" });
      await page.evaluate(() => { window.__sameDocument = true; });
      await body(page, seen);
    })();
    const late = new Promise((_, reject) => { timer = setTimeout(() => reject(new Error(`not finished in ${limit / 1000} s`)), limit); });
    await Promise.race([work, late]);
  } finally {
    clearTimeout(timer);
    await page.close();
  }
  return seen;
}

const diagrams = (page) => page.evaluate(() => [...document.querySelectorAll(".md-mermaid")].map((f) => {
  const img = f.querySelector("img");
  return {
    state: f.dataset.state, reason: f.dataset.reason ?? "", src: img?.src ?? "", width: img?.naturalWidth ?? 0,
    warning: f.querySelector(".callout.warn")?.innerText ?? "", error: f.querySelector(".callout.err[role=alert]")?.textContent ?? "",
    button: !!f.querySelector("button"), source: f.querySelector("code")?.textContent ?? "",
  };
}));
const isDrawn = (d) => d.state === "rendered" && d.src.startsWith("blob:") && d.width > 0;
const states = (all) => `${all.length} diagrams: ${all.map((d) => d.reason || d.state).join(" ")}`;
/** Polls until `done(diagrams)`; the last seen list goes into the failure. */
async function until(page, what, done, ms = 15000) {
  const end = performance.now() + ms;
  for (;;) {
    const all = await diagrams(page);
    if (all.length && done(all)) return all;
    expect(performance.now() < end, `${what} not seen in ${ms / 1000} s (${states(all)})`);
    await sleep(100);
  }
}
const allDrawn = (page, count, ms) => until(page, `${count} drawn diagrams`, (all) => all.length === count && all.every(isDrawn), ms);
const allFailed = (page, ms = 20000) => until(page, "renderer message", (all) => all.every((d) => d.state === "unavailable"), ms);
const everUnavailable = (page) => page.evaluate(() => window.__states.some((s) => s.state === "unavailable"));
/** The renderer message shows when the 30 s round limit ends, counted in the page from the first waiting diagram. */
async function expectMessageAtRoundLimit(page) {
  await allFailed(page, 40000);
  const after = await page.evaluate(() => {
    const first = (state) => window.__states.find((s) => s.state === state).at;
    return (first("unavailable") - first("pending")) / 1000;
  });
  expect(after >= 29 && after <= 33, `the message showed after ${after.toFixed(1)} s`);
  expectMessage((await diagrams(page))[0], "renderer", "Diagram preview unavailable", RENDERER_TEXT, true);
}
const sameDocument = async (page) => expect(await page.evaluate(() => window.__sameDocument === true), "the page was reloaded");
const noErrors = (seen) => expect(seen.errors.length === 0, `${seen.errors.length} uncaught errors: ${seen.errors[0]}`);
const fits = async (page, width) => {
  await page.setViewport({ width, height: 900 });
  await sleep(300);
  const wide = await page.evaluate(() => document.documentElement.scrollWidth);
  expect(wide <= width, `the page is ${wide} px wide at ${width} px`);
};
async function shot(page, name, index = 0) {
  if (!shots) return;
  await page.evaluate((i) => document.querySelectorAll(".md-mermaid")[i]?.scrollIntoView({ block: "center" }), index);
  await sleep(200);
  await page.screenshot({ path: path.join(shots, `${name}.png`) });
}
const RENDERER_TEXT = "The diagram renderer did not load. The diagram itself may be fine.";
/** The message of a diagram that is not drawn: its reason, wording, button and visible source. */
function expectMessage(d, slug, title, text, button) {
  expect(d.state === "unavailable" && d.reason === slug, `expected ${slug}, got ${d.state} "${d.reason}"`);
  expect(d.warning.includes(title) && d.warning.includes(text), `wrong text "${d.warning}"`);
  expect(d.button === button, button ? "no Try again button" : "a Try again button that cannot help");
  expect(d.source.length > 0, "the source is not visible");
}
const click = (page, selector) => page.$eval(selector, (e) => e.click());
const press = (page, label) => page.evaluate((label) => [...document.querySelectorAll("[aria-label='Markdown view'] button")].find((b) => b.textContent === label).click(), label);

async function run(pages) {
  // ---- No fault: what already worked ----
  const keptErrors = [];
  const kept = async (address, body) => {
    const seen = await withPage(address, {}, body);
    keptErrors.push(...seen.errors);
    return seen;
  };
  await group(["all_task_diagrams", "invalid_block_shows_error_and_source", "text_after_invalid_block_renders", "script_text_is_inert", "narrow_390_drawn", "theme_switch_rerenders"], () => kept(pages.mixed, async (page) => {
    const valid = (all) => all.filter((d) => !d.source.startsWith("this is not mermaid"));
    const settled = (all) => all.every((d) => d.state !== "pending" && (d.state !== "rendered" || d.width > 0));
    let all = [];
    await check("all_task_diagrams", async () => {
      all = await until(page, "settled diagrams", settled);
      expect(valid(all).length === VALID.length && valid(all).every(isDrawn), states(all));
    });
    await check("invalid_block_shows_error_and_source", async () => {
      const bad = all.filter((d) => d.source.startsWith("this is not mermaid"));
      expect(bad.length === 1 && bad[0].state === "error" && bad[0].error.startsWith("Diagram error"), JSON.stringify(bad));
      await shot(page, "diagram-error", VALID.length);
    });
    await check("text_after_invalid_block_renders", async () =>
      expect(await page.evaluate(() => document.querySelector(".task-content").textContent.includes("Text after the invalid block.")), "text missing"));
    await check("script_text_is_inert", async () =>
      expect(await page.evaluate(() => window.pwned === undefined && !document.querySelector(".task-content script")), "a script from the text is live"));
    await check("narrow_390_drawn", () => fits(page, 390));
    await page.setViewport({ width: 1280, height: 900 });
    await check("theme_switch_rerenders", async () => {
      const before = valid(await diagrams(page)).map((d) => d.src);
      await click(page, "#theme-light");
      await until(page, "new pictures", (now) => valid(now).length === before.length && valid(now).every((d) => isDrawn(d) && !before.includes(d.src)));
    });
    // The choice is stored for the whole browser: without this, every later page would be light too.
    await page.evaluate(() => localStorage.removeItem("dtech-aidlc.theme"));
  }));
  await check("all_intent_diagrams", () => kept(pages.intent, (page) => allDrawn(page, 3)));
  await check("all_spec_diagrams", () => kept(pages.spec, (page) => allDrawn(page, VALID.length)));
  await check("no_frame_request_without_mermaid", async () => {
    const seen = await kept("/settings", async (page) => {
      await page.waitForSelector("#page-title");
      await sleep(1500);
    });
    expect(seen.frames === 0, `${seen.frames} frame requests`);
  });
  await check("no_page_errors", () => noErrors({ errors: keptErrors }));

  // ---- The renderer fails or is slow ----
  for (const [name, fault] of [["first_load_503", unavailable], ["first_load_reset", reset]]) {
    await check(name, async () => {
      const seen = await withPage(pages.five, { frame: onlyFirst(fault) }, async (page) => {
        await allDrawn(page, VALID.length, 15000);
        await sameDocument(page);
      });
      expect(seen.frames === 2, `${seen.frames} frame requests, expected 2`);
      noErrors(seen);
    });
  }
  await check("next_document_after_failure", async () => noErrors(await withPage(pages.spec, { frame: unavailable }, async (page, seen) => {
    await allFailed(page);
    seen.frame = real;
    await click(page, "#stage-tab-plan");
    await until(page, "the other document", (all) => all.length === 3, 5000);
    await allDrawn(page, 3);
    await sameDocument(page);
  })));
  await check("slow_load_12s", async () => noErrors(await withPage(pages.five, { frame: held(12000) }, async (page) => {
    await allDrawn(page, VALID.length, 30000);
    expect(!(await everUnavailable(page)), "a diagram showed as unavailable");
  })));
  await check("late_load_35s", async () => {
    const seen = await withPage(pages.five, { frame: held(35000), limit: 80000 }, async (page) => {
      await expectMessageAtRoundLimit(page);
      await allDrawn(page, VALID.length, 25000);
    });
    expect(seen.frames === 1, `${seen.frames} frame requests, expected 1`);
    noErrors(seen);
  });
  await check("first_load_hangs", async () => {
    const seen = await withPage(pages.five, { frame: onlyFirst(unanswered), limit: 80000 }, async (page) => {
      await expectMessageAtRoundLimit(page);
      await click(page, ".md-mermaid button");
      await allDrawn(page, VALID.length);
      await sameDocument(page);
    });
    expect(seen.frames === 2, `${seen.frames} frame requests, expected 2`);
    noErrors(seen);
  });
  await check("slow_queue_over_10s", async () => noErrors(await withPage(pages.six, { frame: drawsIn(2500) }, async (page) => {
    await allDrawn(page, 6, 30000);
    expect(!(await everUnavailable(page)), "a diagram showed as unavailable");
  })));
  await check("one_stuck_diagram", async () => {
    const seen = await withPage(pages.five, { frame: onlyFirst(silent) }, async (page) => {
      const all = await until(page, "one timeout, four drawn", (all) => all.filter(isDrawn).length === VALID.length - 1 && all.some((d) => d.state === "unavailable"), 25000);
      expectMessage(all.find((d) => d.state === "unavailable"), "timeout", "Diagram preview unavailable", "Drawing took longer than 10 seconds.", true);
      await shot(page, "draw-timeout", all.findIndex((d) => d.state === "unavailable"));
      await click(page, ".md-mermaid button");
      const again = await allDrawn(page, VALID.length);
      expect(all.filter(isDrawn).every((d) => again.some((a) => a.src === d.src)), "Try again drew the other diagrams again");
    });
    expect(seen.frames === 2, `${seen.frames} frame requests, expected 2`);
    noErrors(seen);
  });
  await group(["renderer_message", "narrow_390", "try_again_keyboard"], () => withPage(pages.five, { frame: unavailable }, async (page, seen) => {
    await check("renderer_message", async () => {
      for (const d of await allFailed(page)) expectMessage(d, "renderer", "Diagram preview unavailable", RENDERER_TEXT, true);
      expect(seen.frames === 3, `${seen.frames} frame requests, expected 3`);
      await shot(page, "renderer-message");
      if (shots) {
        await page.evaluate(() => document.documentElement.setAttribute("data-theme", "light"));
        await shot(page, "renderer-message-light");
        await page.evaluate(() => document.documentElement.removeAttribute("data-theme"));
      }
    });
    await check("narrow_390", async () => {
      expect((await diagrams(page)).every((d) => d.state === "unavailable"), "the message is not shown");
      await fits(page, 390);
      await shot(page, "narrow-390");
    });
    await page.setViewport({ width: 1280, height: 900 });
    await check("try_again_keyboard", async () => {
      seen.frame = real;
      const onButton = () => page.evaluate(() => { const a = document.activeElement; return a.tagName === "BUTTON" && a.closest(".md-mermaid") === document.querySelectorAll(".md-mermaid")[1]; });
      for (let i = 0; i < 100 && !(await onButton()); i++) await page.keyboard.press("Tab");
      expect(await onButton(), "Tab never reached the second diagram's button");
      await page.keyboard.press("Enter");
      const onFigure = () => page.evaluate(() => document.activeElement === document.querySelectorAll(".md-mermaid")[1]);
      expect(await onFigure(), "the focus is not on the figure after Enter");
      await allDrawn(page, VALID.length);
      expect(await onFigure(), "the focus left the figure when it was drawn");
      await shot(page, "after-try-again", 1);
      noErrors(seen);
    });
  }));

  // ---- Limits ----
  await check("limit_too_many", async () => noErrors(await withPage(pages.many, {}, async (page) => {
    const all = await until(page, "20 drawn diagrams", (all) => all.length === MAX_DIAGRAMS + 2 && all.filter(isDrawn).length === MAX_DIAGRAMS, 30000);
    for (const d of all.slice(MAX_DIAGRAMS)) expectMessage(d, "too-many", "Diagram not drawn", "A page draws at most 20 diagrams. This one is over that limit.", false);
    await shot(page, "limit-too-many", MAX_DIAGRAMS);
  })));
  await check("limit_source", async () => noErrors(await withPage(pages.long, {}, async (page) => {
    const [d] = await until(page, "the limit", (all) => all.every((d) => d.state !== "pending"));
    expect(d.source.length === MAX_SOURCE_CHARS + 1, `the source has ${d.source.length} characters`);
    expectMessage(d, "source-too-long", "Diagram not drawn", "The diagram source is longer than 50,000 characters.", false);
    await shot(page, "limit-source");
  })));
  await check("limit_picture", async () => noErrors(await withPage(pages.single, { frame: drawsHuge }, async (page) => {
    const [d] = await until(page, "the limit", (all) => all.every((d) => d.state !== "pending"));
    expectMessage(d, "picture-too-large", "Diagram not drawn", "The finished picture is larger than 2 MiB.", false);
    await shot(page, "limit-picture");
  })));

  // ---- Diagrams leave the page ----
  await check("no_page_errors_after_switching", async () => noErrors(await withPage(pages.spec, {}, async (page) => {
    await allDrawn(page, VALID.length);
    for (let i = 0; i < 3; i++) {
      await click(page, "#stage-tab-plan");
      await sleep(400);
      await press(page, "Source");
      await sleep(200);
      await press(page, "Preview");
      await sleep(400);
      await click(page, "#stage-tab-design");
      await sleep(400);
    }
    await sleep(15000);
    await allDrawn(page, VALID.length);
  })));
  await check("no_csp_violations", () => expect(violations.length === 0, `${violations.length} violations: ${violations[0]}`));
}

try {
  const pages = seed();
  origin = await serve();
  browser = await puppeteer.launch({ executablePath: CHROME, headless: true, args: ["--no-first-run", "--no-sandbox", `--user-data-dir=${path.join(tmp, "profile")}`] });
  console.log(`node ${process.version}, ${await browser.version()}, ${cli("--version")}`);
  await run(pages);
} catch (e) {
  report("setup", reason(e));
} finally {
  await browser?.close();
  await stop();
  fs.rmSync(tmp, { recursive: true, force: true, maxRetries: 5 });
}
const failed = [...reported.values()].filter((ok) => !ok).length;
console.log(failed ? `${failed} of ${reported.size} checks failed` : `all ${reported.size} checks passed`);
process.exit(failed ? 1 : 0);

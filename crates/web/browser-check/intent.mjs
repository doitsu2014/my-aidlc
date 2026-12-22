// Browser check for the intent page: status panel, stage cards, changes, screenshots, Markdown switches, and
// the description limit (intent hub-intent-overhaul-gh-workflow-scope-co, AC10, AC18, AC21, AC22, AC25, AC26, AC30).
// Usage: node intent.mjs <screenshot-dir>
// Builds a throwaway hub (temp dir) with two git repos, worktrees and a fake `gh`, serves it with the debug build
// (`--no-run`: no agent session ever starts) and drives it with headless Chrome at 1440x900 and 390x844. Run
// `cargo build` first. Env: CHROME (default /usr/bin/google-chrome), BIN_DIR (default ../../../target/debug).
// Exits non-zero if an assertion fails. All names and pictures are synthetic; run it by hand.
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import puppeteer from "puppeteer-core";

const here = path.dirname(fileURLToPath(import.meta.url));
if (!process.argv[2]) throw new Error("usage: node intent.mjs <screenshot-dir>");
const out = path.resolve(process.argv[2]);
fs.mkdirSync(out, { recursive: true });
const CHROME = process.env.CHROME || "/usr/bin/google-chrome";
const bin = path.resolve(process.env.BIN_DIR || path.join(here, "../../../target/debug"));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "aidlc-browser-check-"));
const home = path.join(tmp, "home");
const hub = path.join(tmp, "hub");
fs.mkdirSync(hub, { recursive: true });
const gh = path.join(tmp, "gh");
fs.writeFileSync(gh, fs.readFileSync(path.join(here, "../../../tests/fixtures/fake-gh.sh"), "utf8").replaceAll("__DIR__", tmp), { mode: 0o755 });
const env = { ...process.env, DTECH_AIDLC_HOME: home, DTECH_AIDLC_ACTOR: "tester", DTECH_AIDLC_TELEMETRY: "off", DTECH_AIDLC_GH: gh, DTECH_AIDLC_CLAUDE: "/usr/bin/false" };
delete env.DTECH_AIDLC_ROOT;
const run = (cmd, args, cwd) => {
  const r = spawnSync(cmd, args, { cwd, env, encoding: "utf8" });
  if (r.status !== 0) throw new Error(`${cmd} ${args.join(" ")}: ${r.stderr}`);
  return r.stdout.trim();
};
const cli = (args) => run(path.join(bin, "dtech-aidlc"), args, hub);
const git = (cwd, ...args) => run("git", ["-c", "user.name=tester", "-c", "user.email=tester@example.invalid", "-c", "commit.gpgsign=false", ...args], cwd);

// ---- Synthetic data ----

cli(["init", "--hub", hub]);
const aidlc = path.join(hub, ".dtech-aidlc");
const REPOS = ["api", "web"];
fs.writeFileSync(path.join(aidlc, "repos.json"), JSON.stringify({ repos: REPOS.map((name) => ({ name, github: `acme/${name}`, description: name })) }));
const base = {};
for (const name of REPOS) {
  const clone = path.join(aidlc, "repos", name);
  fs.mkdirSync(path.join(clone, "src"), { recursive: true });
  git(clone, "init", "-q", "-b", "main");
  fs.writeFileSync(path.join(clone, "src/login.rs"), "pub fn login() -> bool {\n    false\n}\n");
  git(clone, "add", "-A");
  git(clone, "commit", "-q", "-m", "Start");
  git(clone, "remote", "add", "origin", "/nowhere");
  git(clone, "update-ref", "refs/remotes/origin/main", "HEAD");
  git(clone, "symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main");
  base[name] = git(clone, "rev-parse", "HEAD");
}
const at = (minutesAgo) => new Date(Date.now() - minutesAgo * 60000).toISOString();
const STAGES = ["plan", "design", "build", "test", "deploy", "maintain"];
const FILES = { plan: "intent.md", design: "spec.md", build: "plan.md", test: "test-report.md", deploy: "review.md" };
const REPORT = `# Test report: Sample

UI tested: yes

## Results

- **All suites pass**

## Acceptance criteria check

- AC1 — pass — ran the login test
- AC2 — pass — looked at the page
- AC3 — not checked — needs a real account
`;

const REVIEW = `# Review: Sample

## PR

One draft PR per repo. Human review required: yes.

## Findings

- **none**

## CI status

See the card above.

## Release decision

ready — small change
`;

/** An intent at `stage`, with earlier stages approved, both repos frozen, and two commits per repo. */
function intent(title, stage, runner) {
  const { id } = JSON.parse(cli(["start", title, "--json"]));
  const dir = path.join(aidlc, "intents", id);
  const file = path.join(dir, "state.json");
  const st = JSON.parse(fs.readFileSync(file, "utf8"));
  const passed = STAGES.slice(0, STAGES.indexOf(stage));
  st.stage = stage;
  st.stages.deploy.policy = "human";
  passed.forEach((s, i) => {
    st.stages[s] = { ...st.stages[s], status: "approved", at: at(90 - i * 15) };
    st.history.push({ at: at(90 - i * 15), action: "approve", stage: s, by: "tester", via: "agent-review" });
  });
  for (const s of [...passed, stage]) {
    if (FILES[s]) fs.writeFileSync(path.join(dir, FILES[s]), ({ test: REPORT, deploy: REVIEW })[s] ?? `# ${title}\n\n## Summary\n\n- **Goal**: a person can sign in\n- One screen, two repos\n`);
  }
  st.repos = REPOS.map((name, i) => ({ name, why: "The sign-in needs it", deploy_order: i + 1, base: base[name] }));
  const wt = (name) => path.join(aidlc, "worktrees", id, name);
  for (const name of REPOS) {
    git(path.join(aidlc, "repos", name), "worktree", "add", "-q", "-b", `aidlc/${id}`, wt(name));
    for (const [s, subject, text] of [["build", "Add the sign-in check", "pub fn login() -> bool {\n    true\n}\n"], ["test", "Test the sign-in", "pub fn login() -> bool {\n    true\n}\n\n#[test]\nfn login_works() {\n    assert!(login());\n}\n"]]) {
      fs.writeFileSync(path.join(wt(name), "src/login.rs"), text);
      git(wt(name), "commit", "-qam", `${subject}\n\nDtech-Aidlc-Intent: ${id}\nDtech-Aidlc-Stage: ${s}`);
    }
  }
  if (runner) {
    const row = { stage, queued_at: Date.now() - 900000, started_at: Date.now() - 800000, spawns: 1, retries: 0, log: `runs/${stage}-1.log`, ...runner };
    const db = path.join(home, fs.readdirSync(home).find((f) => f.endsWith(".db")));
    run("python3", ["-I", "-c", "import sqlite3,sys; c=sqlite3.connect(sys.argv[1]); c.execute('INSERT OR REPLACE INTO runner(hub,intent,json) VALUES(?,?,?)', sys.argv[2:5]); c.commit()", db, fs.realpathSync(hub), id, JSON.stringify(row)], hub);
    fs.mkdirSync(path.join(dir, "runs"), { recursive: true });
    fs.writeFileSync(path.join(dir, `runs/${stage}-1.log`), "Reading plan.md\nRunning the tests\nI stopped before the report.\n");
  }
  fs.writeFileSync(file, JSON.stringify(st, null, 2));
  return { id, dir, wt };
}

const ended = intent("Session ended early", "build", { state: "blocked", reason: "session exited 0 without reporting or asking" });
fs.writeFileSync(path.join(ended.dir, "answers.md"), "# Answers from a person\n\n## build · 2026-01-01 10:00\n\n- **Which database?** PostgreSQL\n");
const push = intent("Push refused", "deploy", {
  state: "blocked",
  reason: "push refused, the GitHub login has no workflow permission: api: refusing to allow an OAuth App to create or update workflow `.github/workflows/ci.yml` without `workflow` scope",
});
const failed = intent("CI fails on the PR", "deploy", { state: "awaiting_approval", reason: null });
for (const name of REPOS) git(failed.wt(name), "update-ref", `refs/remotes/origin/aidlc/${failed.id}`, "HEAD");
cli(["report", failed.id, "deploy"]);
const pr = (name, number, conclusion) =>
  fs.writeFileSync(path.join(tmp, `gh.pr.acme-${name}`), JSON.stringify([{
    number, url: `https://github.com/acme/${name}/pull/${number}`, state: "OPEN", headRefOid: git(failed.wt(name), "rev-parse", "HEAD"),
    statusCheckRollup: [{ name: "test (ubuntu)", status: "COMPLETED", conclusion, detailsUrl: `https://github.com/acme/${name}/actions/runs/1/job/2` }],
  }]));
pr("api", 12, "FAILURE");
pr("web", 7, "SUCCESS");
fs.writeFileSync(path.join(tmp, "gh.runlog"), "test\trun\tassertion failed: login()\n");

// ---- The server under test ----

let server, url, origin;
async function serve() {
  const port = 20000 + Math.floor(Math.random() * 20000);
  server = spawn(path.join(bin, "dtech-aidlc-web"), ["--no-run", "--port", String(port), "--hub", path.basename(hub)], { cwd: home, env, stdio: ["ignore", "ignore", "pipe"] });
  url = await new Promise((resolve, reject) => {
    const t = setTimeout(() => reject(new Error(`no startup line: ${buf}`)), 15000);
    let buf = "";
    server.stderr.on("data", (d) => {
      buf += d;
      const m = buf.match(/http:\/\/127\.0\.0\.1:\d+\/board#token=\S+/);
      if (m) { clearTimeout(t); resolve(m[0]); }
    });
  });
  origin = `http://127.0.0.1:${port}`;
}
const stop = () => new Promise((r) => { server.once("exit", r); server.kill(); });

const failures = [];
const check = (ok, what) => { console.log(`${ok ? "ok  " : "FAIL"} ${what}`); if (!ok) failures.push(what); };

await serve();
const browser = await puppeteer.launch({ executablePath: CHROME, headless: true, args: ["--no-first-run", "--no-sandbox", `--user-data-dir=${path.join(tmp, "profile")}`] });
const shot = (page, name) => page.screenshot({ path: path.join(out, `${name}.png`) });
const open = async (page, id, anchor = "") => {
  await page.goto("about:blank");
  await page.goto(`${origin}/board/intent/${id}${url.slice(url.indexOf("#"))}${anchor}`, { waitUntil: "networkidle0" });
  await page.waitForSelector("#status", { timeout: 10000 });
  await sleep(300);
};
/** Clicks the first visible button, link or summary in `root` with this text. */
const press = async (page, root, label) => {
  const h = await page.evaluateHandle((root, label) => [...document.querySelectorAll(`${root} button, ${root} summary, ${root} a`)].find((b) => b.textContent.trim().startsWith(label) && b.offsetParent), root, label);
  const el = h.asElement();
  if (!el) throw new Error(`no "${label}" in ${root}`);
  await el.scrollIntoView();
  await el.click();
  await sleep(400);
};
const text = (page, sel) => page.$eval(sel, (e) => e.innerText).catch(() => "");
const inView = (page, sel) => page.$eval(sel, (e) => { const r = e.getBoundingClientRect(); return r.height > 0 && r.top >= 0 && r.bottom <= innerHeight && r.left >= 0 && r.right <= innerWidth; }).catch(() => false);

try {
  // A synthetic picture for the Test stage, taken by the same browser.
  const maker = await browser.newPage();
  await maker.setViewport({ width: 800, height: 450 });
  await maker.setContent('<body style="font:32px sans-serif;background:#eef;display:grid;place-items:center;height:100vh;margin:0">Sample sign-in screen</body>');
  const proof = path.join(failed.dir, "proof/test");
  fs.mkdirSync(proof, { recursive: true });
  await maker.screenshot({ path: path.join(proof, "sign-in.png") });
  await maker.close();

  const page = await browser.newPage();
  // The Markdown editor's text: CodeMirror in a shadow root, or the plain textarea before it mounts.
  await page.evaluateOnNewDocument(() => {
    window.editor = (root) => {
      const hosts = [...document.querySelectorAll(`${root} .ed *`)].filter((e) => e.shadowRoot);
      return hosts[0]?.shadowRoot.querySelector(".cm-content") ?? document.querySelector(`${root} textarea`);
    };
  });
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));

  // AC21: the status and its button come first at both sizes.
  for (const [size, width, height] of [["desktop", 1440, 900], ["mobile", 390, 844]]) {
    await page.setViewport({ width, height });
    for (const [kind, it, label, action] of [["session_ended", ended, "Blocked", "Retry"], ["push_refused_workflow", push, "Push refused", "Retry push"], ["ci_failed", failed, "CI failed", "Back to Build with the CI failure"]]) {
      await open(page, it.id);
      const heading = await text(page, "#status h2");
      const buttons = await page.$$eval("#status .btn-primary", (bs) => bs.map((b) => b.textContent));
      check(heading === label, `AC21 ${size} ${kind}: heading "${heading}"`);
      check(buttons.length === 1 && buttons[0] === action, `AC21 ${size} ${kind}: one primary button (${buttons})`);
      if (size === "desktop") {
        check(await inView(page, "#status [role=status]") && await inView(page, "#status .btn-primary"), `AC21 desktop ${kind}: status and primary button are in the first screen`);
      } else {
        const first = await page.evaluate(() => { const top = (e) => e.getBoundingClientRect().top; const s = top(document.querySelector("#status")); return [...document.querySelectorAll("section, #report")].filter((e) => !e.closest("#status")).every((e) => top(e) > s); });
        check(first, `AC21 mobile ${kind}: the status panel is above every other panel`);
      }
      const wide = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
      check(wide <= 0, `${size} ${kind}: the page does not scroll sideways (${wide})`);
      await shot(page, `${size}-${kind}`);
      await page.screenshot({ path: path.join(out, `${size}-${kind}-full.png`), fullPage: true });
    }
  }
  await page.setViewport({ width: 1440, height: 900 });

  // AC18: repo, commit and file, by mouse and by keyboard.
  await open(page, failed.id);
  const diffs = () => page.$$eval("#changes pre.diff", (ps) => ps.filter((p) => p.offsetParent).map((p) => p.innerText));
  const summaries = "#changes details details > summary";
  const nth = async (sel, i) => (await page.$$(sel))[i];
  await (await nth(summaries, 0)).click();
  await sleep(200);
  await (await nth("#changes details details details > summary", 0)).click();
  await page.waitForSelector("#changes pre.diff", { timeout: 5000 });
  check((await diffs()).join("").includes("+fn login_works()"), "AC18 mouse: the newest commit's file shows its diff");
  await (await nth("#changes", 0)).scrollIntoView();
  await shot(page, "changes-mouse");
  await open(page, failed.id);
  await (await nth(summaries, 0)).focus();
  await page.keyboard.press("Enter");
  await sleep(200);
  await page.keyboard.press("Tab");
  await page.keyboard.press("Enter");
  await page.waitForSelector("#changes pre.diff", { timeout: 5000 });
  check((await diffs()).join("").includes("+fn login_works()"), "AC18 keyboard: Enter, Tab, Enter shows the diff");
  await shot(page, "changes-keyboard");

  // AC25: the cards by click and by arrow keys; AC26: the picture of the Test stage.
  await open(page, failed.id);
  await page.click("#stage-tab-design");
  await sleep(500);
  check((await text(page, "#report")).includes("spec.md"), "AC25 click: the Design card opens spec.md");
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("ArrowRight");
  await sleep(500);
  check((await text(page, "#report")).includes("test-report.md"), "AC25 arrows: two steps right open test-report.md");
  check(await page.evaluate(() => document.activeElement.id === "stage-tab-test"), "AC25 arrows: the focus follows");
  const image = () => page.waitForFunction(() => { const i = document.querySelector("#report img"); return i && i.complete && i.naturalWidth === 800; }, { timeout: 5000 }).then(() => true, () => false);
  check(await image(), "AC26 the Test card shows the screenshot");
  await (await page.$("#report")).scrollIntoView();
  await shot(page, "stage-card-test");
  await page.$eval("#report", (e) => { e.scrollTop = e.scrollHeight; });
  await shot(page, "stage-card-test-picture");

  // AC30: the switch in a report, then in past answers.
  const source = (sel) => page.$eval(sel, (e) => ({ raw: e.innerText.includes("**"), bold: !!e.querySelector("strong") })).catch(() => ({}));
  await page.$eval("#report", (e) => { e.scrollTop = 0; });
  let v = await source("#report");
  check(!v.raw && v.bold, "AC30 report: opens in Preview");
  await press(page, "#report", "Source");
  v = await source("#report");
  check(v.raw && !v.bold, "AC30 report: Source shows the raw text");
  await shot(page, "report-source");
  await press(page, "#report", "Preview");
  v = await source("#report");
  check(!v.raw && v.bold, "AC30 report: back to Preview");
  await open(page, ended.id);
  await press(page, "#status", "Reply to the session");
  await press(page, "#answer", "Answers given so far");
  v = await source("#answer details");
  check(!v.raw && v.bold, "AC30 answers: opens in Preview");
  await shot(page, "answers-preview");
  await press(page, "#answer details", "Source");
  v = await source("#answer details");
  check(v.raw && !v.bold, "AC30 answers: Source shows the raw text");
  await shot(page, "answers-source");
  await press(page, "#answer details", "Preview");

  // The CI failure goes into the reason of the way back.
  await open(page, failed.id);
  await press(page, "#status", "Back to Build with the CI failure");
  await page.waitForFunction(() => /The CI failure is in the reason/.test(document.querySelector("#decision").innerText), { timeout: 8000 }).catch(() => {});
  const reason = await page.evaluate(() => editor("#decision").innerText);
  check(/test \(ubuntu\)/.test(reason), `the CI failure is in the reason (${reason.slice(0, 60)})`);

  // AC22: Reload CI reads GitHub again.
  await open(page, failed.id);
  pr("api", 12, "SUCCESS");
  await press(page, "#status", "Reload CI");
  await page.waitForFunction(() => document.querySelector("#status h2")?.textContent === "Needs approval", { timeout: 8000 }).catch(() => {});
  check((await text(page, "#status h2")) === "Needs approval", "AC22 Reload CI: the status changes to Needs approval");
  check(/Checked \d{4}-/.test(await text(page, "#status")), "AC22 the page says when CI was read");
  await shot(page, "ci-reloaded");

  // AC10: a description over the limit stays in the form.
  await page.goto("about:blank");
  await page.goto(url, { waitUntil: "networkidle0" });
  await shot(page, "board");
  await press(page, "main", "+ New task");
  await page.waitForSelector("[role=dialog] .ed");
  await sleep(800);
  await page.type("[role=dialog] input[maxlength='200']", "Too long");
  await page.keyboard.press("Tab");
  await page.evaluate(() => editor("[role=dialog]").focus());
  await page.keyboard.sendCharacter(`${"x".repeat(99)}\n`.repeat(655) + "x".repeat(37));
  await sleep(500);
  const typed = await text(page, "[role=dialog] .ed");
  check(/65,?537 chars/.test(typed), `AC10 the editor holds 65,537 characters (${typed.match(/[\d,]+ chars/)})`);
  await press(page, "[role=dialog]", "Create task");
  const dialog = await text(page, "[role=dialog]");
  check(dialog.includes("the limit is 65,536 bytes"), "AC10 the form names the limit");
  check(/65,?537 chars/.test(dialog), "AC10 the form stays open and keeps the text");
  await page.$$eval("[role=dialog] [role=alert]", (a) => a.at(-1)?.scrollIntoView());
  await shot(page, "description-over-limit");
  check(JSON.parse(cli(["task", "list", "--json"])).length === 0, "AC10 no task was created");

  // AC26: the picture stays after the worktrees are gone and the hub restarts.
  for (const name of REPOS) git(path.join(aidlc, "repos", name), "worktree", "remove", "--force", failed.wt(name));
  await stop();
  await serve();
  await open(page, failed.id);
  await page.click("#stage-tab-test");
  check(await image(), "AC26 the screenshot still shows after a restart without the worktree");
  await page.$eval("#report", (e) => { e.scrollTop = e.scrollHeight; });
  await (await page.$("#report")).scrollIntoView();
  await shot(page, "picture-after-restart");
  check((await page.$$("#changes details")).length > 2, "the changes still show without the worktree");
  check(errors.length === 0, `no page errors ${errors.join("; ")}`);
} finally {
  await browser.close();
  await stop();
  fs.rmSync(tmp, { recursive: true, force: true });
}
if (failures.length) { console.error(`${failures.length} check(s) failed`); process.exit(1); }
console.log(`all checks passed; screenshots in ${out}`);

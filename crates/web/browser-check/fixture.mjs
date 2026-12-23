// Shared by every script that ci.yml runs: a throwaway hub with two git repos, a fake `claude` and
// a fake `gh`, the real web binary on it, and headless Chrome. All names, accounts and keys are synthetic, and no
// real `claude`, `gh` or keychain is reached. Env: CHROME (default /usr/bin/google-chrome), BIN_DIR (default
// ../../../target/debug).
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import puppeteer from "puppeteer-core";

const here = path.dirname(fileURLToPath(import.meta.url));
const CHROME = process.env.CHROME || "/usr/bin/google-chrome";
const BIN = path.resolve(process.env.BIN_DIR || path.join(here, "../../../target/debug"));
const REPOS = ["api", "web"];
const STAGES = ["plan", "design", "build", "test", "deploy", "maintain"];

export const VIEWPORTS = [["desktop", 1440, 900], ["narrow", 375, 812]];

// Each call is one line of claude.calls; claude.mode says how it ends. The question on stdin is read first.
const FAKE_CLAUDE = `#!/bin/sh
cat > /dev/null
echo call >> "__DIR__/claude.calls"
title='{"is_error":false,"result":"Hide cancelled orders and page the list"}'
case "$(cat "__DIR__/claude.mode")" in
  title) printf '%s' "$title" ;;
  slow) sleep 3; printf '%s' "$title" ;;
  junk) printf '%s' '{"is_error":false,"result":"Sure! Here is a title:\\nHide orders"}' ;;
  hang) exec sleep 120 ;;
  *) echo "API Error: 401 authentication_error" >&2; exit 1 ;;
esac
`;

/** The screenshot folder of the command line, created. */
export function outDir() {
  if (!process.argv[2]) throw new Error(`usage: node ${path.basename(process.argv[1])} <screenshot-dir>`);
  const out = path.resolve(process.argv[2]);
  fs.mkdirSync(out, { recursive: true });
  return out;
}

const results = { ok: 0, failed: 0 };

/** Prints one result line: `ok <AC> <what>` or `FAIL <AC> <what>`. */
export function check(ac, ok, what) {
  results[ok ? "ok" : "failed"] += 1;
  console.log(`${ok ? "ok" : "FAIL"} ${ac} ${what}`);
}

/** Runs the script's checks, prints the count and sets the exit code. An error counts as a failure. */
export async function main(checks) {
  try {
    await checks();
  } catch (e) {
    check("error", false, e.stack);
  }
  console.log(`${results.ok} ok, ${results.failed} failed`);
  process.exitCode = results.failed ? 1 : 0;
}

/** Waits until `probe` answers something truthy and returns it; null after `limit` ms. */
export async function until(probe, limit = 15000) {
  // Not Date.now(): a clock that is set back would make this wait longer.
  const end = performance.now() + limit;
  for (;;) {
    const value = await probe();
    if (value) return value;
    if (performance.now() > end) return null;
    await new Promise((r) => setTimeout(r, 50));
  }
}

export class Hub {
  constructor() {
    // The real path: macOS links its temp folder.
    this.tmp = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "aidlc-browser-check-")));
    this.home = path.join(this.tmp, "home");
    this.dir = path.join(this.tmp, "sample-hub");
    this.aidlc = path.join(this.dir, ".dtech-aidlc");
    fs.mkdirSync(this.dir, { recursive: true });
    this.script("claude", FAKE_CLAUDE);
    this.script("gh", fs.readFileSync(path.join(here, "../../../tests/fixtures/fake-gh.sh"), "utf8"));
    this.claude("title");
    this.env = {
      ...process.env,
      DTECH_AIDLC_HOME: this.home,
      DTECH_AIDLC_ACTOR: "sam",
      DTECH_AIDLC_CLAUDE: path.join(this.tmp, "claude"),
      DTECH_AIDLC_GH: path.join(this.tmp, "gh"),
      DTECH_AIDLC_FAKE_KEYCHAIN: path.join(this.tmp, "keychain"),
    };
    // An agent may run these scripts: its session must not look like the hub's. Monitor needs telemetry.
    for (const name of ["CLAUDECODE", "DTECH_AIDLC_INTENT", "DTECH_AIDLC_ROOT", "DTECH_AIDLC_TELEMETRY"]) delete this.env[name];
    this.cli(["init", "--hub", this.dir, "--name", "Sample hub"]);
    fs.writeFileSync(path.join(this.aidlc, "repos.json"), JSON.stringify({ repos: REPOS.map((name) => ({ name, github: `acme/${name}`, description: name })) }));
    for (const name of REPOS) this.clone(name);
  }

  script(name, text) {
    fs.writeFileSync(path.join(this.tmp, name), text.replaceAll("__DIR__", this.tmp), { mode: 0o755 });
  }

  /** How the next `claude` calls end: title, slow, junk, hang or fail. */
  claude(mode) {
    fs.writeFileSync(path.join(this.tmp, "claude.mode"), mode);
  }

  claudeCalls() {
    const log = path.join(this.tmp, "claude.calls");
    return fs.existsSync(log) ? fs.readFileSync(log, "utf8").trim().split("\n").length : 0;
  }

  run(cmd, args, cwd, input) {
    const r = spawnSync(cmd, args, { cwd, env: this.env, encoding: "utf8", input });
    if (r.status !== 0) throw new Error(`${cmd} ${args.join(" ")}: ${r.error ?? r.stderr}`);
    return r.stdout.trim();
  }

  cli(args, input) {
    return this.run(path.join(BIN, "dtech-aidlc"), args, this.dir, input);
  }

  git(cwd, ...args) {
    return this.run("git", ["-c", "user.name=sam", "-c", "user.email=sam@example.invalid", "-c", "commit.gpgsign=false", ...args], cwd);
  }

  base(repo) {
    return path.join(this.aidlc, "repos", repo);
  }

  worktree(id, repo) {
    return path.join(this.aidlc, "worktrees", id, repo);
  }

  clone(name) {
    const dir = this.base(name);
    fs.mkdirSync(path.join(dir, "src"), { recursive: true });
    this.git(dir, "init", "-q", "-b", "main");
    fs.writeFileSync(path.join(dir, ".gitignore"), "target/\nnode_modules/\ncache-*/\n.env\n");
    fs.writeFileSync(path.join(dir, "src/main.rs"), "fn main() {}\n");
    this.git(dir, "add", "-A");
    this.git(dir, "commit", "-q", "-m", "Start");
    this.git(dir, "remote", "add", "origin", "/nowhere");
    this.git(dir, "update-ref", "refs/remotes/origin/main", "HEAD");
    this.git(dir, "symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main");
  }

  /**
   * An intent at `end` (a stage, "done" or "closed") with one commit in a worktree of each of `repos`. `files` are
   * written there afterwards, as `{repo: [paths]}`. `task` is the id of its task. Returns its id.
   */
  intent(title, end, { repos = [], files = {}, task } = {}) {
    const { id } = JSON.parse(this.cli(["start", title, "--json", ...(task ? ["--task", task] : [])]));
    const dir = path.join(this.aidlc, "intents", id);
    const file = path.join(dir, "state.json");
    const st = JSON.parse(fs.readFileSync(file, "utf8"));
    const at = new Date().toISOString();
    const stage = end === "closed" ? "build" : end;
    for (const s of STAGES.slice(0, end === "done" ? STAGES.length : STAGES.indexOf(stage))) {
      st.stages[s] = { ...st.stages[s], status: "approved", at };
      st.history.push({ at, action: "approve", stage: s, by: "sam", via: "cli" });
    }
    st.stage = stage;
    fs.writeFileSync(path.join(dir, "intent.md"), `# ${title}\n\n## Summary\n\nSample text.\n`);
    if (repos.length) st.repos = repos.map((name, i) => ({ name, why: "Sample", deploy_order: i + 1, base: this.git(this.base(name), "rev-parse", "HEAD") }));
    for (const name of repos) {
      const wt = this.worktree(id, name);
      this.git(this.base(name), "worktree", "add", "-q", "-b", `aidlc/${id}`, wt);
      fs.writeFileSync(path.join(wt, "src/main.rs"), `// ${title}\nfn main() {}\n`);
      this.git(wt, "commit", "-qam", `${title}\n\nDtech-Aidlc-Intent: ${id}\nDtech-Aidlc-Stage: build`);
      for (const rel of files[name] ?? []) {
        fs.mkdirSync(path.dirname(path.join(wt, rel)), { recursive: true });
        fs.writeFileSync(path.join(wt, rel), "sample\n");
      }
    }
    fs.writeFileSync(file, JSON.stringify(st, null, 2));
    if (end === "closed") this.cli(["close", id, "--reason", "Not needed"]);
    return id;
  }

  /** A task without intents. Returns its id. */
  task(title, { type, hints = [], description } = {}) {
    const args = ["task", "new", title, "--json"];
    if (type) args.push("--type", type);
    if (hints.length) args.push("--hints", hints.join());
    if (description) args.push("--description", description);
    return JSON.parse(this.cli(args)).id;
  }

  /** What a refused or cancelled deletion may not change: worktrees, git's lists, intents and tasks. */
  everything() {
    const intents = path.join(this.aidlc, "intents");
    const states = fs.readdirSync(intents).sort().map((id) => fs.readFileSync(path.join(intents, id, "state.json"), "utf8"));
    return JSON.stringify([this.worktreeState(), states, this.cli(["task", "list", "--json"])]);
  }

  /** Every file under the worktrees folder with its size and time, but not the hub's own lock files, and git's own list. */
  worktreeState() {
    const root = path.join(this.aidlc, "worktrees");
    const files = [];
    const walk = (dir) => {
      for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
        const p = path.join(dir, e.name);
        if (e.isDirectory()) walk(p);
        else if (dir !== path.join(root, ".trash")) files.push(`${path.relative(root, p)} ${fs.lstatSync(p).size} ${fs.lstatSync(p).mtimeMs}`);
      }
    };
    walk(root);
    return JSON.stringify([files.sort(), REPOS.map((r) => this.worktreeList(r))]);
  }

  worktreeList(repo) {
    return this.git(this.base(repo), "worktree", "list", "--porcelain");
  }

  /** Serves the hub without a runner, so no session starts. */
  async serve() {
    const args = ["--no-run", "--port", String(20000 + Math.floor(Math.random() * 20000)), "--hub", path.basename(this.dir)];
    this.server = spawn(path.join(BIN, "dtech-aidlc-web"), args, { cwd: this.home, env: this.env, stdio: ["ignore", "ignore", "pipe"] });
    let log = "";
    this.server.stderr.on("data", (d) => (log += d));
    const link = await until(() => log.match(/(http:\/\/127\.0\.0\.1:\d+)\/board(#token=\S+)/));
    if (!link) throw new Error(`no startup line: ${log}`);
    [, this.origin, this.fragment] = link;
    this.browser = await puppeteer.launch({ executablePath: CHROME, headless: true, args: ["--no-first-run", "--no-sandbox", `--user-data-dir=${path.join(this.tmp, "profile")}`] });
  }

  /** A tab. `page.problems` collects script errors and policy messages, `page.sent` each API request. */
  async page(width, height) {
    const page = await this.browser.newPage();
    await page.setViewport({ width, height });
    page.problems = [];
    page.sent = [];
    page.on("pageerror", (e) => page.problems.push(String(e)));
    page.on("console", (m) => {
      if (/content security policy|trusted ?type/i.test(m.text())) page.problems.push(m.text());
    });
    page.on("request", (r) => page.sent.push(`${r.method()} ${new URL(r.url()).pathname}`));
    return page;
  }

  async open(page, route) {
    // The same address with a new fragment would not load again.
    await page.goto("about:blank");
    await page.goto(`${this.origin}${route}${this.fragment}`, { waitUntil: "networkidle0" });
  }

  async close() {
    await this.browser?.close();
    if (this.server && this.server.exitCode === null) {
      const gone = new Promise((r) => this.server.once("exit", r));
      this.server.kill();
      await gone;
    }
    fs.rmSync(this.tmp, { recursive: true, force: true });
  }
}

/** The text of the first element, or "" when there is none. */
export const textOf = (page, selector) => page.$eval(selector, (e) => e.textContent).catch(() => "");

/** The id of the focused element. */
export const focused = (page) => page.evaluate(() => document.activeElement?.id ?? "");

/** Whether the page itself scrolls sideways. */
export const scrollsSideways = (page) => page.evaluate(() => document.documentElement.scrollWidth > document.documentElement.clientWidth);

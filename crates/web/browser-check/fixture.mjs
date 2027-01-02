// Shared by every script that ci.yml runs: a throwaway hub with two git repos, a fake `claude` and
// a fake `gh`, the real web binary on it, and headless Chrome. All names, accounts and keys are synthetic, and no
// real `claude`, `gh` or keychain is reached. Env: CHROME (default /usr/bin/google-chrome), BIN_DIR (default
// ../../../target/debug).
import { spawn, spawnSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import zlib from "node:zlib";
import { fileURLToPath } from "node:url";
import { deflateSync } from "node:zlib";
import puppeteer from "puppeteer-core";

const here = path.dirname(fileURLToPath(import.meta.url));
const CHROME = process.env.CHROME || "/usr/bin/google-chrome";
const BIN = path.resolve(process.env.BIN_DIR || path.join(here, "../../../target/debug"));
const REPOS = ["api", "web"];
const STAGES = ["plan", "design", "build", "test", "deploy", "maintain"];

export const VIEWPORTS = [["desktop", 1440, 900], ["narrow", 375, 812]];

// The length of the path to the fake `gh`, the same on every OS: Settings has to hold a long one.
const TOOL_PATH = 150;

/** Answers `--version`, before the script reads stdin or logs a call. */
const versioned = (script, version) => script.replace("#!/bin/sh\n", `#!/bin/sh\nif [ "$1" = --version ]; then echo "${version}"; exit 0; fi\n`);

// The shell of the terminal: a prompt without a real name, and a Claude Code that a person starts by hand.
const SHELL_START = "PS1='sam@hub-host:~$ '\nclaude() { (exec -a claude sleep 600); }\n";

// Each call is one line of claude.calls; claude.mode says how it ends. The question on stdin is read first. Only the
// session in the terminal has a mod.
const FAKE_CLAUDE = `#!/bin/sh
case " $* " in *" --plugin-dir "*) exec python3 -I "${path.join(here, "fake-claude.py")}" "__DIR__" "$@" ;; esac
cat > /dev/null
echo call >> "__DIR__/claude.calls"
title='{"is_error":false,"result":"Hide cancelled orders and page the list"}'
case "$(cat "__DIR__/claude.mode")" in
  title) printf '%s' "$title" ;;
  slow) sleep 3; printf '%s' "$title" ;;
  junk) printf '%s' '{"is_error":false,"result":"Sure! Here is a title:\\nHide orders"}' ;;
  hang) exec sleep 120 ;;
  test) printf '%s' '{"type":"result","is_error":false,"result":"OK"}' ;;
  *) echo "API Error: 401 authentication_error" >&2; exit 1 ;;
esac
`;

const FILES = { plan: "intent.md", design: "spec.md", build: "plan.md", test: "test-report.md", deploy: "review.md" };

/** A report that passes the checks of `report`: every heading of the stage's template. */
export function reportText(stage, title, { decision = "ready", line = "Sample text." } = {}) {
  const template = fs.readFileSync(path.join(here, "../../../assets/templates", FILES[stage]), "utf8");
  const own = {
    "Results": "- **All suites pass**",
    "Acceptance criteria check": "- AC1 — pass — ran the login test\n- AC2 — pass — looked at the page\n- AC3 — not checked — needs a real account",
    "Release decision": `${decision} — small change`,
  };
  const sections = [...template.matchAll(/^## (.+)$/gm)].map(([, h]) => `## ${h}\n\n${own[h] ?? line}\n`);
  if (stage === "design") sections.push("## Affected repos\n\n| Repo | Why | Deploy order |\n|---|---|---|\n| api | Sample | 1 |\n| web | Sample | 2 |\n");
  return `# ${title}\n\n${sections.join("\n")}`;
}

/** The screenshot folder of the command line, created. */
export function outDir() {
  if (!process.argv[2]) throw new Error(`usage: node ${path.basename(process.argv[1])} <screenshot-dir>`);
  const out = path.resolve(process.argv[2]);
  fs.mkdirSync(out, { recursive: true });
  return out;
}

const results = { ok: 0, failed: 0 };
let lastCheck = "no check yet";

/** Prints one result line: `ok <AC> <what>` or `FAIL <AC> <what>`. */
export function check(ac, ok, what) {
  results[ok ? "ok" : "failed"] += 1;
  lastCheck = `${ac} ${what}`.slice(0, 120);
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
  /** It has a `HOME` of its own, so nothing of the person's is read. `bin` is the folder of its programs. */
  constructor({ bin = BIN } = {}) {
    this.bin = bin;
    // The real path: macOS links its temp folder.
    this.tmp = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "aidlc-browser-check-")));
    this.home = path.join(this.tmp, "home");
    this.dir = path.join(this.tmp, "sample-hub");
    this.aidlc = path.join(this.dir, ".dtech-aidlc");
    fs.mkdirSync(this.dir, { recursive: true });
    // The length is in this folder and not in TMPDIR: Chrome does not start with a long one.
    this.tools = path.join(this.tmp, "a-long-folder-name-".repeat(8).slice(0, TOOL_PATH - this.tmp.length - "//gh".length));
    fs.mkdirSync(this.tools);
    this.script("claude", versioned(FAKE_CLAUDE, "2.1.352 (Claude Code)"));
    // One answer per branch: `pr list --repo <slug> --head <branch>`.
    const gh = fs.readFileSync(path.join(here, "../../../tests/fixtures/fake-gh.sh"), "utf8");
    this.script("gh", versioned(gh, "gh version 2.83.0 (2026-11-04)").replace('$(echo "$4" | tr / -)"', '$(echo "$4-$6" | tr / -)"').replace('"__DIR__/gh.pr.fail"', '"__DIR__/gh.pr.fail-$(echo "$6" | tr / -)"'));
    this.claude("title");
    this.env = {
      ...process.env,
      DTECH_AIDLC_HOME: this.home,
      DTECH_AIDLC_ACTOR: "sam",
      DTECH_AIDLC_CLAUDE: path.join(this.tools, "claude"),
      DTECH_AIDLC_GH: path.join(this.tools, "gh"),
      DTECH_AIDLC_FAKE_KEYCHAIN: path.join(this.tmp, "keychain"),
    };
    // The shell of the terminal starts there. Its prompt names no real person and no real machine.
    this.env.HOME = path.join(this.tmp, "sam");
    this.env.SHELL = "/bin/bash";
    fs.mkdirSync(this.env.HOME);
    for (const name of [".bashrc", ".bash_profile"]) fs.writeFileSync(path.join(this.env.HOME, name), SHELL_START);
    // Ubuntu greets without it.
    fs.writeFileSync(path.join(this.env.HOME, ".hushlogin"), "");
    // An agent may run these scripts: its session must not look like the hub's. Monitor needs telemetry.
    for (const name of ["CLAUDECODE", "CLAUDE_CONFIG_DIR", "DTECH_AIDLC_INTENT", "DTECH_AIDLC_ROOT", "DTECH_AIDLC_TELEMETRY"]) delete this.env[name];
    this.cli(["init", "--hub", this.dir, "--name", "Sample hub"]);
    fs.writeFileSync(path.join(this.aidlc, "repos.json"), JSON.stringify({ repos: REPOS.map((name) => ({ name, github: `acme/${name}`, description: name })) }));
    for (const name of REPOS) this.clone(name);
  }

  /** A fake tool in the tools folder; the files it reads and writes are in the temp folder. */
  script(name, text) {
    fs.writeFileSync(path.join(this.tools, name), text.replaceAll("__DIR__", this.tmp), { mode: 0o755 });
  }

  /** How the next `claude` calls end: title, slow, junk, hang, test (it answers a Test of an AI profile) or fail. */
  claude(mode) {
    fs.writeFileSync(path.join(this.tmp, "claude.mode"), mode);
  }

  /** How the fake Claude Code of the terminal behaves: a file `chat.<name>` in the temp folder, see fake-claude.py. */
  chatHas(name, yes) {
    const file = path.join(this.tmp, `chat.${name}`);
    yes ? fs.writeFileSync(file, "") : fs.rmSync(file, { force: true });
  }

  /** Whether a reply of the Assistant that says why the build stopped may end. */
  chatMayEnd(yes) {
    this.chatHas("go", yes);
  }

  /** Whether a reply to "Think…" may say its first word. */
  chatMayStart(yes) {
    this.chatHas("first", yes);
  }

  /** Asks the hub as the page does: `{status, body}`. */
  async api(route, body, method = body ? "POST" : "GET") {
    const token = new URLSearchParams(this.fragment.slice(1)).get("token");
    const headers = { Authorization: `Bearer ${token}`, Origin: this.origin, "Content-Type": "application/json" };
    const r = await fetch(this.origin + route, { method, headers, body: body && JSON.stringify(body) });
    return { status: r.status, body: await r.json().catch(() => null) };
  }

  /** What the hub says about the terminal, once its state is one of `states`. */
  async terminalIs(...states) {
    let last;
    const found = await until(async () => {
      last = (await this.api("/api/assistant/terminal")).body;
      return states.includes(last.state) && last;
    });
    if (!found) throw new Error(`the terminal is not ${states}: ${JSON.stringify(last)}`);
    return found;
  }

  /** Types into the terminal, as Terminal view does. */
  async types(text) {
    const r = await this.api("/api/assistant/terminal/input", { text });
    if (r.status !== 200) throw new Error(`input: ${r.status} ${JSON.stringify(r.body)}`);
  }

  /** Ends the terminal with what runs in it. */
  async noTerminal() {
    await this.api("/api/assistant/terminal/close", {});
    await this.terminalIs("closed", "off");
  }

  /** A new terminal with a session of the fake Claude Code: a new chat, or `chat` again. Returns the id of the chat. */
  async live({ chat, skip = false } = {}) {
    this.cli(["terminal", "on"]);
    await this.noTerminal();
    const asked = async (route, body, method) => {
      const r = await this.api(`/api/assistant/terminal${route}`, body, method);
      if (r.status !== 200) throw new Error(`terminal${route}: ${r.status} ${JSON.stringify(r.body)}`);
    };
    await asked("/open", { cols: 100, rows: 30 });
    await asked("", skip ? { skip_permissions: true, accept: true } : { skip_permissions: false }, "PUT");
    await asked("/claude", chat ? { chat } : {});
    return (await this.terminalIs("live")).session;
  }

  /**
   * A chat with an id of its own, `minutes` old: `messages` are `{role, state, text}`, `proposals` `{state, action, result,
   * error}` and `facts` proposed memory entries, all of the last message's time unless they have `minutes`. With `old` it
   * is from before Terminal view; otherwise its session has ended and can be opened again. Returns its id.
   */
  chat(title, { minutes = 0, messages = [], proposals = [], facts = [], old = false } = {}) {
    const id = randomUUID();
    const at = (m) => Date.now() - Math.round(60000 * (m ?? minutes));
    if (!old) {
      this.sql(`c.execute("INSERT INTO assistant_sessions(hub,chat,config,mode,ended_ms) VALUES(?,?,?,'manual',?)", args)`, this.dir, id, this.claudeConfig, at());
      this.transcript(id, messages.map((m) => ({ ...m, at: at(m.minutes) })));
    }
    this.sql(`
hub, chat, title, at, messages, proposals, facts = args
c.execute("INSERT INTO assistant_chats(hub,id,title,created_ms,updated_ms) VALUES(?,?,?,?,?)", (hub, chat, title, at, at))
for m in messages:
    c.execute("INSERT INTO assistant_messages(hub,chat,role,state,text,at_ms) VALUES(?,?,?,?,?,?)", (hub, chat, m["role"], m.get("state", "done"), m["text"], m["at"]))
for p in proposals:
    c.execute("INSERT INTO assistant_actions(hub,chat,state,at_ms,json) VALUES(?,?,?,?,?)", (hub, chat, p["state"], p["at"], json.dumps({k: p.get(k) for k in ("action", "result", "error")})))
for f in facts:
    c.execute("INSERT INTO assistant_memory(hub,chat,state,text,at_ms) VALUES(?,?,'proposed',?,?)", (hub, chat, f["text"], f["at"]))`,
      this.dir, id, title, at(), ...[old ? messages : [], proposals, facts].map((all) => all.map((x) => ({ ...x, at: at(x.minutes) }))));
    return id;
  }

  /** Where the fake Claude Code keeps its transcripts. */
  get claudeConfig() {
    return path.join(this.env.HOME, ".claude");
  }

  /** What Claude Code wrote down about a session, as `messages` of `chat`, all from Terminal view. */
  transcript(id, messages) {
    const folder = path.join(this.claudeConfig, "projects", "sample");
    fs.mkdirSync(folder, { recursive: true });
    const rows = messages.flatMap(({ role, state, text, at }) => {
      const row = (type, content, more) => ({ type, uuid: randomUUID(), sessionId: id, timestamp: new Date(at).toISOString(), message: { role: type, content }, ...more });
      if (role === "person") return [row("user", text, { promptId: randomUUID(), origin: { kind: "human" } })];
      const said = row("assistant", [{ type: "text", text }], state === "failed" ? { isApiErrorMessage: true } : {});
      return state === "interrupted" ? [said, row("user", [{ type: "text", text: "[Request interrupted by user]" }])] : [said];
    });
    fs.writeFileSync(path.join(folder, `${id}.jsonl`), rows.map((r) => `${JSON.stringify(r)}\n`).join(""));
  }

  /** No chat, no memory and no terminal: for a check that starts from nothing. */
  async noChats() {
    await this.noTerminal();
    this.sql("for t in ('chats', 'messages', 'actions', 'memory', 'sessions'): c.execute(f'DELETE FROM assistant_{t} WHERE hub=?', (args[0],))", this.dir);
    // The number of a message is given again, and its images would show in the new one.
    this.sql("for t in ('message_images', 'assistant_deliveries'): c.execute(f'DELETE FROM {t}')");
  }

  /** Each message that the fake Claude Code got: its `text`, and the `note` that the hub's hook added. */
  chatCalls() {
    const log = path.join(this.tmp, "chat.calls");
    return fs.existsSync(log) ? fs.readFileSync(log, "utf8").trim().split("\n").map((l) => JSON.parse(l)) : [];
  }

  /** A PNG of one colour in the temp folder; returns its path. */
  png(name, width = 600, height = 400) {
    const part = (type, data) => {
      const body = Buffer.concat([Buffer.from(type), data]);
      const [size, sum] = [Buffer.alloc(4), Buffer.alloc(4)];
      size.writeUInt32BE(data.length);
      sum.writeUInt32BE(crc32(body));
      return Buffer.concat([size, body, sum]);
    };
    const head = Buffer.alloc(13);
    head.writeUInt32BE(width, 0);
    head.writeUInt32BE(height, 4);
    head.set([8, 2], 8);
    const rows = Buffer.alloc((1 + 3 * width) * height, 0x60);
    for (let y = 0; y < height; y++) rows[y * (1 + 3 * width)] = 0;
    const file = path.join(this.tmp, name);
    fs.writeFileSync(file, Buffer.concat([Buffer.from("\x89PNG\r\n\x1a\n", "latin1"), part("IHDR", head), part("IDAT", zlib.deflateSync(rows)), part("IEND", Buffer.alloc(0))]));
    return file;
  }

  /** Changes the AI settings: `edit` gets the config's `ai` and answers the new one; null removes it. */
  ai(edit) {
    const file = path.join(this.aidlc, "config.json");
    const config = fs.existsSync(file) ? JSON.parse(fs.readFileSync(file, "utf8")) : {};
    const ai = edit(config.ai);
    if (ai) config.ai = ai;
    else delete config.ai;
    fs.writeFileSync(file, JSON.stringify(config, null, 2));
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
    return this.run(path.join(this.bin, "dtech-aidlc"), args, this.dir, input);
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
   * written there afterwards, as `{repo: [paths]}`. `task` is the id of its task. `reports` writes the report of each
   * stage that is over; `ready` also reports the current stage, with the `decision` of a review, `policy` is that
   * stage's gate and `pushed` its commits. Returns its id.
   */
  intent(title, end, { repos = [], files = {}, task, reports = false, ready = false, policy, decision, pushed = false } = {}) {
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
    if (policy) st.stages[stage].policy = policy;
    const dated = STAGES.slice(0, STAGES.indexOf(stage) + (ready ? 1 : 0)).filter((s) => FILES[s]);
    if (reports || ready) for (const s of dated) fs.writeFileSync(path.join(dir, FILES[s]), reportText(s, title, { decision }));
    else fs.writeFileSync(path.join(dir, "intent.md"), `# ${title}\n\n## Summary\n\nSample text.\n`);
    if (repos.length) st.repos = repos.map((name, i) => ({ name, why: "Sample", deploy_order: i + 1, branch: `aidlc/${id}`, base: this.git(this.base(name), "rev-parse", "HEAD") }));
    for (const name of repos) {
      const wt = this.worktree(id, name);
      this.git(this.base(name), "worktree", "add", "-q", "-b", `aidlc/${id}`, wt);
      fs.writeFileSync(path.join(wt, "src/main.rs"), `// ${title}\nfn main() {}\n`);
      this.git(wt, "commit", "-qam", `${title}\n\nDtech-Aidlc-Intent: ${id}\nDtech-Aidlc-Stage: build`);
    }
    fs.writeFileSync(file, JSON.stringify(st, null, 2));
    if (pushed) this.pushed(id);
    if (ready) this.cli(["report", id, stage]);
    // Afterwards: a report commits what is left in the worktrees.
    for (const [name, paths] of Object.entries(files)) {
      for (const rel of paths) {
        const file = path.join(this.worktree(id, name), rel);
        fs.mkdirSync(path.dirname(file), { recursive: true });
        fs.writeFileSync(file, "sample\n");
      }
    }
    if (end === "closed") this.cli(["close", id, "--reason", "Not needed"]);
    return id;
  }

  dirOf(id) {
    return path.join(this.aidlc, "intents", id);
  }

  state(id) {
    return JSON.parse(fs.readFileSync(path.join(this.dirOf(id), "state.json"), "utf8"));
  }

  /** The repos an intent changes. */
  reposOf(id) {
    return (this.state(id).repos ?? []).map((r) => r.name);
  }

  /** What GitHub would have: each repo's branch at its commit. Fixture commits are otherwise not pushed. */
  pushed(id) {
    for (const name of this.reposOf(id)) this.git(this.worktree(id, name), "update-ref", `refs/remotes/origin/aidlc/${id}`, "HEAD");
  }

  /** Writes the stage's report again, and reports it when `report` is true. */
  rereport(id, stage, text, { report = true } = {}) {
    fs.writeFileSync(path.join(this.dirOf(id), FILES[stage]), text);
    if (report) this.cli(["report", id, stage]);
  }

  /** The hub's database, for rows that only a session writes: a Python `body` that sees `c` and `args`. */
  sql(body, ...args) {
    const db = path.join(this.home, fs.readdirSync(this.home).find((f) => f.endsWith(".db")));
    const code = `import json, sqlite3, sys\nc = sqlite3.connect(sys.argv[1], timeout=10)\nargs = [json.loads(a) for a in sys.argv[2:]]\n${body}\nc.commit()`;
    this.run("python3", ["-I", "-c", code, db, ...args.map((a) => JSON.stringify(a))], this.dir);
  }

  /** The runner's row of an intent, as its state; a `log` text becomes the last run log. */
  runner(id, { log, minutes = 13, ...row }) {
    const stage = this.state(id).stage ?? "plan";
    const now = Date.now();
    const name = `runs/${stage}-1.log`;
    const all = { stage, queued_at: now - 60000 * (minutes + 2), started_at: now - 60000 * minutes, spawns: 1, retries: 0, reason: null, log: log ? name : null, ...row };
    if (log) {
      fs.mkdirSync(path.join(this.dirOf(id), "runs"), { recursive: true });
      fs.writeFileSync(path.join(this.dirOf(id), name), log);
    }
    this.sql("c.execute('INSERT OR REPLACE INTO runner(hub,intent,json) VALUES(?,?,?)', (args[0], args[1], json.dumps(args[2])))", this.dir, id, all);
  }

  /** The session view the runner stores: its `agents`, a compaction `request`, and the session's `state`. */
  session(id, agents, { state = "running", request = null } = {}) {
    const at = Date.now() - 60000 * 13;
    const view = { state, session: "11111111-2222-4333-8444-555555555555", started_at: at, ended_at: state === "ended" ? Date.now() : null,
      agents: agents.map((a) => ({ state: "running", model: "claude-opus-5-5", tokens: null, window: null, percent: null, compactions: 0, started_at: at, ...a })) };
    this.sql("c.execute('INSERT OR REPLACE INTO session_live(hub,intent,json) VALUES(?,?,?)', (args[0], args[1], json.dumps(args[2])))", this.dir, id, { session: view.session, view, request });
  }

  /** Telemetry events: `{event, trace_id, stage, agent, session_id, outcome, ms, ts}`, now when there is no `ts`. */
  events(rows) {
    const all = rows.map((r, i) => ({ v: 1, ts: new Date(Date.now() - i * 1000).toISOString(), outcome: "ok", via: "cli", ...r }));
    this.sql(`
for e in args[1]:
    c.execute("INSERT INTO events(root,ts,event,trace_id,session_id,stage,agent,model,via,outcome,ms,json) VALUES(?,?,?,?,?,?,?,?,?,?,?,?)",
              [args[0]] + [e.get(k) for k in ("ts","event","trace_id","session_id","stage","agent","model","via","outcome","ms")] + [json.dumps(e)])`, this.dir, all);
  }

  /** Token usage: `{session_id, owner, input, output}`; an owner is an intent id, "(unattributed)" or "(shared)". */
  usage(rows) {
    this.sql(`
for i, u in enumerate(args[1]):
    c.execute("INSERT INTO usage_turns(root,session_id,source,turn,owner,ts,input_tokens,output_tokens,cache_read_input_tokens,cache_creation_input_tokens,status) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
              (args[0], u["session_id"], "main", i, u["owner"], args[2], u["input"], u["output"], u["input"] * 7, u["input"] // 3, "available"))`, this.dir, rows, new Date().toISOString());
  }

  /** The pull request the fake `gh` knows for a repo of an intent: `state` OPEN or MERGED, `conclusion` SUCCESS, FAILURE or "" while it runs. */
  pr(repo, id, { state = "OPEN", conclusion = "SUCCESS", number = { api: 12, web: 7 }[repo] } = {}) {
    const url = `https://github.com/acme/${repo}`;
    const run = { name: "test (ubuntu)", status: conclusion ? "COMPLETED" : "IN_PROGRESS", conclusion, detailsUrl: `${url}/actions/runs/1/job/2` };
    fs.writeFileSync(path.join(this.tmp, `gh.pr.acme-${repo}-aidlc-${id}`), JSON.stringify([{ number, url: `${url}/pull/${number}`, state, headRefOid: this.git(this.worktree(id, repo), "rev-parse", "HEAD"), statusCheckRollup: [run] }]));
  }

  /** Whether GitHub answers for an intent. */
  gh(id, works) {
    const fail = path.join(this.tmp, `gh.pr.fail-aidlc-${id}`);
    works ? fs.rmSync(fail, { force: true }) : fs.writeFileSync(fail, "");
  }

  /** Questions the session asked, as `dtech-aidlc ask` takes them. */
  ask(id, context, questions) {
    this.cli(["ask", id], JSON.stringify({ context, questions }));
  }

  /** An extension file of the hub (`repo` empty) or committed in a repo's default branch. `kind` is agents or templates. */
  extension(kind, name, text, repo = "") {
    const root = repo ? this.base(repo) : this.dir;
    const file = path.join(root, ".dtech-aidlc", kind, `${name}.md`);
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, text);
    if (!repo) return;
    this.git(root, "add", "-Af", ".dtech-aidlc");
    this.git(root, "commit", "-q", "-m", "Extension");
    this.git(root, "update-ref", "refs/remotes/origin/main", "HEAD");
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

  /** Copies the hub's programs into a folder of their own, as a direct install has them. Returns the folder. */
  installed() {
    const dir = path.join(this.tmp, "bin");
    fs.mkdirSync(dir, { recursive: true });
    for (const name of ["dtech-aidlc", "dtech-aidlc-mcp", "dtech-aidlc-web"]) fs.copyFileSync(path.join(this.bin, name), path.join(dir, name));
    return dir;
  }

  /**
   * Serves the hub without a runner, so no session starts; with `run` queued intents start. `bin` is the folder of the programs, and
   * `port` one that it used before, for pages that stay open.
   */
  async serve({ bin = this.bin, env = {}, run = false, port = 20000 + Math.floor(Math.random() * 20000) } = {}) {
    const args = [...(run ? [] : ["--no-run"]), "--port", String(port), "--hub", path.basename(this.dir)];
    this.server = spawn(path.join(bin, "dtech-aidlc-web"), args, { cwd: this.home, env: { ...this.env, ...env }, stdio: ["ignore", "ignore", "pipe"] });
    let log = "";
    this.server.stderr.on("data", (d) => (log += d));
    const link = await until(() => log.match(/(http:\/\/127\.0\.0\.1:\d+)\/board(#token=\S+)/));
    if (!link) throw new Error(`no startup line: ${log}`);
    [, this.origin, this.fragment] = link;
    this.printed = () => log.slice(link.index + link[0].length);
    this.browser ??= await puppeteer.launch({ executablePath: CHROME, headless: true, args: ["--no-first-run", "--no-sandbox", `--user-data-dir=${path.join(this.tmp, "profile")}`] });
    this.chrome = await this.browser.version();
  }

  /**
   * A tab. `page.problems` collects script errors (see `scriptError`) and policy messages, `page.sent` each API request, `page.posts` each
   * write with its JSON body and `page.answered` counts their answers. `page.hold` and `page.change` step into an answer. `theme` is dark or light.
   */
  async page(width, height, theme) {
    const page = await this.browser.newPage();
    await page.setViewport({ width, height });
    // Not in a mockup's sandboxed frame, which has no storage.
    if (theme) await page.evaluateOnNewDocument((t) => window === top && location.host && localStorage.setItem("dtech-aidlc.theme", t), theme);
    page.problems = [];
    page.sent = [];
    page.posts = [];
    page.answered = 0;
    page.on("response", (r) => {
      if (r.request().method() !== "GET") page.answered += 1;
    });
    page.on("request", (r) => {
      const at = new URL(r.url()).pathname;
      // An image is not JSON.
      if (r.method() !== "GET") page.posts.push({ method: r.method(), path: at, body: at.startsWith("/api/images/") ? null : JSON.parse(r.postData() || "null") });
    });
    intercept(page);
    // The question before a page with unsaved text is left: answered with yes, and counted.
    page.unloads = 0;
    page.on("dialog", (d) => {
      if (d.type() !== "beforeunload") return;
      page.unloads += 1;
      return d.accept();
    });
    const panics = [];
    page.on("pageerror", (e) => page.problems.push(this.scriptError(page, e, panics.splice(0))));
    page.on("console", (m) => {
      if (m.text().startsWith("panic at ")) panics.push(m.text());
      if (/content security policy|trusted ?type/i.test(m.text())) page.problems.push(m.text());
    });
    page.on("request", (r) => page.sent.push(`${r.method()} ${new URL(r.url()).pathname}`));
    return page;
  }

  /**
   * One line for a script error: what, when, where and after which check. A wasm trap says only "unreachable"; `panics`
   * are the places that the page wrote just before it. Never the token, which the address holds after `#`.
   */
  scriptError(page, error, panics) {
    const stack = String(error?.stack ?? error).split("\n").map((l) => l.trim()).join(" < ");
    const at = page.url().replace(/#.*/s, "").replace(this.origin, "");
    const line = `${stack} [${panics.join(", ") || "no panic"}; page ${at}; ${new Date().toISOString()}; after "${lastCheck}"; ${this.chrome}]`;
    return line.replaceAll(this.fragment.replace("#token=", ""), "...");
  }

  /** Opens a page, signed in; `anchor` is the part of the address that names a target on it. */
  async open(page, route, anchor = "") {
    // The same address with a new fragment would not load again.
    await page.goto("about:blank");
    page.posts.length = 0;
    page.answered = 0;
    page.sent.length = 0;
    await page.goto(`${this.origin}${route}${this.fragment}${anchor && `&${anchor}`}`, { waitUntil: "networkidle0" });
  }

  async stop() {
    if (!this.server || this.server.exitCode !== null) return;
    const gone = new Promise((r) => this.server.once("exit", r));
    this.server.kill();
    await gone;
  }

  async close() {
    await this.browser?.close();
    await this.stop();
    // A check that failed may leave a folder without write permission.
    spawnSync("chmod", ["-R", "u+w", this.tmp]);
    fs.rmSync(this.tmp, { recursive: true, force: true });
  }
}

/** Adds `page.hold` and `page.change`; requests are intercepted from the first use on. */
function intercept(page) {
  const rules = [];
  const rule = async (method, end, run) => {
    if (!page.steps) {
      page.steps = true;
      await page.setRequestInterception(true);
      page.on("request", (r) => {
        const at = new URL(r.url()).pathname;
        const found = rules.find((x) => r.method() === x.method && at.endsWith(x.end));
        return found ? found.run(r) : r.continue();
      });
    }
    const it = { method, end, run };
    rules.push(it);
    return () => rules.splice(rules.indexOf(it), 1);
  };
  /** Holds back each request (`GET` without a `method`) whose path ends in `end`, until `release()` lets them go or `fail()` answers with a 500. */
  page.hold = async (end, method = "GET") => {
    const held = [];
    let failing = false;
    const answer = (r) => r.respond({ status: 500, contentType: "application/json", body: '{"error":"hub_unavailable"}' });
    const stop = await rule(method, end, (r) => (failing ? answer(r) : held.push(r)));
    return {
      held,
      release: async () => {
        stop();
        await Promise.all(held.splice(0).map((r) => r.continue()));
      },
      fail: async () => {
        failing = true;
        await Promise.all(held.splice(0).map(answer));
      },
      stop,
    };
  };
  /** Answers each request whose path ends in `end` here, so it never reaches the hub: a canned answer. */
  page.reply = (method, end, status, body) => rule(method, end, (r) => r.respond({ status, contentType: "application/json", body: JSON.stringify(body) }));
  /** The hub gets each request whose path ends in `end`, but the page never gets the answer: the connection breaks. */
  page.lose = (method, end) =>
    rule(method, end, async (r) => {
      await fetch(r.url(), { method, headers: { ...r.headers(), origin: new URL(r.url()).origin }, body: r.postData() }).then((got) => got.text());
      await r.abort("connectionreset");
    });
  /** Changes the hub's JSON answer to each `GET` whose path ends in `end`. A check that uses it says "(canned answer)". */
  page.change = (end, edit) =>
    rule("GET", end, async (r) => {
      // The hub closes a connection that sends no request for 5 s, and this process can wait longer than that for a
      // slow disk. The page then gets the network error of a browser, and the check fails with the reason.
      const real = await fetch(r.url(), { headers: r.headers() }).catch((e) => void page.problems.push(`${r.url()}: ${e.cause ?? e}`));
      if (!real) return r.abort();
      await r.respond({ status: real.status, contentType: "application/json", body: JSON.stringify(edit(await real.json())) });
    });
}

/** Chooses files in a file input, as its picker does. */
export const pick = async (page, input, ...files) => (await page.waitForSelector(input)).uploadFile(...files);

/** Presses the first visible button, link or tab in `root` whose text starts with `label`. */
export async function press(page, root, label) {
  const found = () =>
    page.evaluateHandle((root, label) => [...document.querySelectorAll(`${root} :is(button, a, summary)`)].find((b) => b.textContent.trim().startsWith(label) && b.checkVisibility({ visibilityProperty: true }) && !b.disabled), root, label);
  const el = await until(async () => (await found()).asElement(), 10000);
  if (!el) throw new Error(`no "${label}" in ${root}`);
  await el.click();
}

/** Puts the focus into the Markdown editor with this id, once it is there. */
async function focusEditor(page, id) {
  const ready = await until(() => page.evaluate((id) => {
    const content = document.getElementById(id)?.shadowRoot?.querySelector(".cm-content");
    content?.focus();
    return !!content;
  }, id));
  if (!ready) throw new Error(`no editor #${id}`);
}

/** Types into the Markdown editor with this id, once it is there. */
export async function write(page, id, text) {
  await focusEditor(page, id);
  await page.keyboard.type(text);
}

/** Empties the Markdown editor with this id, as a person does: select all, then Backspace. */
export async function clear(page, id) {
  await focusEditor(page, id);
  // CodeMirror's own rule: on a Mac Ctrl+A only goes to the start of the line.
  const all = (await page.evaluate(() => /Mac/.test(navigator.platform))) ? "Meta" : "Control";
  await page.keyboard.down(all);
  await page.keyboard.press("a");
  await page.keyboard.up(all);
  await page.keyboard.press("Backspace");
  const left = await written(page, id);
  if (left !== "") throw new Error(`#${id} is not empty: ${left}`);
}

/** What the Markdown editor with this id holds: "" when it is empty, not its placeholder; null when it is not there. */
export const written = (page, id) => page.evaluate((id) => {
  const e = document.getElementById(id);
  const content = e?.shadowRoot?.querySelector(".cm-content");
  if (!content) return e?.value ?? null;
  const lines = [...content.querySelectorAll(".cm-line")];
  const empty = lines.length === 1 && (!lines[0].textContent || lines[0].querySelector(".cm-placeholder"));
  return empty ? "" : content.innerText;
}, id);

/** The text of the first element, or "" when there is none. */
export const textOf = (page, selector) => page.$eval(selector, (e) => e.textContent).catch(() => "");

/** The id of the focused element. */
export const focused = (page) => page.evaluate(() => document.activeElement?.id ?? "");

/**
 * The buttons, links and fields shown in `root` that Tab does not reach, or that look the same with the focus. Each is
 * tried from just before it, so this says nothing about the order of the whole page. Radio buttons are left out, and
 * tabs that the arrow keys reach. The focus goes back to where it was.
 */
export async function tabProblems(page, root) {
  const count = await page.evaluate((root) => {
    const all = document.querySelectorAll(`${root} :is(button, a[href], summary, input:not([type=radio]), textarea, select)`);
    window.tabBefore = document.activeElement;
    window.tabTargets = [...all].filter((e) => e.checkVisibility({ visibilityProperty: true }) && !e.disabled && !e.closest("[inert]") && !(e.getAttribute("role") === "tab" && e.tabIndex < 0));
    return window.tabTargets.length;
  }, root);
  const problems = [];
  for (let i = 0; i < count; i++) {
    const ready = await page.evaluate((i) => {
      const target = window.tabTargets[i];
      if (!target.isConnected) return false;
      // The mark of the focus can be on the box around a field. The look without it comes first: the box has the mark
      // already while the focus is just before the field.
      window.tabLook = () => [target, target.parentElement, target.parentElement?.parentElement, target.closest(".chat-box")].map((e) => {
        const s = e && getComputedStyle(e);
        return s && `${s.outlineStyle} ${s.outlineWidth} ${s.outlineColor} ${s.boxShadow} ${s.borderColor} ${s.backgroundColor}`;
      }).join("|");
      document.activeElement?.blur();
      window.tabPlain = window.tabLook();
      const before = document.createElement("span");
      before.tabIndex = 0;
      before.id = "tab-from-here";
      // Nothing but the summary of a closed `details` is shown.
      (target.tagName === "SUMMARY" ? target.parentElement : target).before(before);
      before.focus();
      return true;
    }, i);
    if (!ready) continue;
    await page.keyboard.press("Tab");
    await new Promise((r) => setTimeout(r, 200));
    const problem = await page.evaluate((i) => {
      const target = window.tabTargets[i];
      const name = `${target.tagName.toLowerCase()} "${(target.textContent.trim() || target.getAttribute("aria-label") || target.id).slice(0, 40)}"`;
      const reached = document.activeElement === target;
      const marked = window.tabLook() !== window.tabPlain;
      document.getElementById("tab-from-here")?.remove();
      if (!target.isConnected) return null;
      return reached ? (marked ? null : `no focus mark on ${name}`) : `Tab does not reach ${name}`;
    }, i);
    if (problem) problems.push(problem);
  }
  await page.evaluate(() => (window.tabBefore?.isConnected && window.tabBefore !== document.body ? window.tabBefore.focus() : document.activeElement?.blur()));
  return problems;
}

/** Whether the page itself scrolls sideways. */
export const scrollsSideways = (page) => page.evaluate(() => document.documentElement.scrollWidth > document.documentElement.clientWidth);

/** The checksum of a PNG chunk; `zlib.crc32` needs Node 22.2. */
function crc32(bytes) {
  let crc = ~0;
  for (const b of bytes) {
    crc ^= b;
    for (let i = 0; i < 8; i++) crc = (crc >>> 1) ^ (crc & 1 ? 0xedb88320 : 0);
  }
  return ~crc >>> 0;
}

/** A small PNG of a made-up page: a bar and some lines on a colour that `n` picks. */
export function picture(n, width = 320, height = 200) {
  const paper = [[238, 242, 255], [236, 253, 245], [255, 247, 237], [250, 245, 255]][n % 4];
  const ink = [[59, 91, 219], [5, 150, 105], [217, 119, 6], [126, 34, 206]][n % 4];
  const rows = Array.from({ length: height }, (_, y) => {
    const row = [0];
    for (let x = 0; x < width; x++) {
      const line = y > 50 && y % 24 < 8 && x > 20 && x < 120 + ((n * 37 + y * 3) % 180);
      row.push(...(y < 30 || line ? ink : paper));
    }
    return Buffer.from(row);
  });
  const chunk = (type, data) => {
    const body = Buffer.concat([Buffer.from(type), data]);
    const [size, crc] = [Buffer.alloc(4), Buffer.alloc(4)];
    size.writeUInt32BE(data.length);
    crc.writeUInt32BE(crc32(body));
    return Buffer.concat([size, body, crc]);
  };
  const head = Buffer.alloc(13);
  head.writeUInt32BE(width, 0);
  head.writeUInt32BE(height, 4);
  head.set([8, 2], 8);
  return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk("IHDR", head), chunk("IDAT", deflateSync(Buffer.concat(rows))), chunk("IEND", Buffer.alloc(0))]);
}

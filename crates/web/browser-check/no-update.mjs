// Browser check: the hub looks for no other version, says nothing about one, and ignores what a branch build with an
// update left behind (AC41, AC42). It needs a release build: a debug build of the old code asked nobody. Usage:
// node no-update.mjs <screenshot-dir> <folder with the programs>. It takes 10 minutes. See README.md.
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { check, Hub, main, outDir, textOf, until } from "./fixture.mjs";

const out = outDir();
const BIN = path.resolve(process.argv[3] ?? "");
if (!process.argv[3] || !fs.existsSync(path.join(BIN, "dtech-aidlc-web"))) throw new Error("usage: node no-update.mjs <screenshot-dir> <folder with the programs>");
const SIZES = [[1280, 900], [375, 812]];
const MINUTE = 60_000;
const WAIT = 10 * MINUTE;
const NEW = "99.0.0";
const PROGRAMS = ["dtech-aidlc", "dtech-aidlc-web", "dtech-aidlc-mcp"];
const RELEASE = { tag_name: `v${NEW}`, assets: ["SHA256SUMS", `dtech-aidlc-${NEW}-x86_64-unknown-linux-musl.tar.gz`].map((name) => ({ name })) };

/** The hub's answer to a request as the page sends it: `{status, body}`. */
async function ask(hub, route, body, method = body ? "POST" : "GET") {
  const token = new URLSearchParams(hub.fragment.slice(1)).get("token");
  const headers = { Authorization: `Bearer ${token}`, Origin: hub.origin, "Content-Type": "application/json" };
  const r = await fetch(hub.origin + route, { method, headers, body: body && JSON.stringify(body) });
  return { status: r.status, body: await r.json().catch(() => null) };
}

/** A program instead of `curl`: it writes down its arguments and its input, which holds the address, and answers with a newer release. */
class Recorder {
  constructor(folder) {
    this.log = path.join(folder, "curl.calls");
    this.program = path.join(folder, "curl");
    fs.writeFileSync(this.program, `#!/bin/sh
{ echo "arguments: $*"; cat; echo; } >> "${this.log}"
printf 'HTTP/1.1 200 OK\\r\\nContent-Type: application/json\\r\\n\\r\\n%s' '${JSON.stringify(RELEASE)}'
`, { mode: 0o755 });
    const answer = spawnSync(this.program, ["-K", "-"], { input: 'url = "https://example.invalid/control"', encoding: "utf8" }).stdout;
    check("AC41", answer.includes(NEW) && /-K -[^]*example\.invalid\/control/.test(this.text()), "control: the recorder answers and writes down the address");
    fs.rmSync(this.log);
  }

  text() {
    return fs.existsSync(this.log) ? fs.readFileSync(this.log, "utf8") : "";
  }

  /** Each address that names a release or a tag. */
  lookUps() {
    return this.text().split("\n").filter((line) => /release|\/tags?\b/i.test(line));
  }
}

/** What the page in `page` shows about another version: texts, links and controls. */
const offers = (page) => page.evaluate((version) => {
  const found = [];
  const text = document.body.innerText;
  for (const words of [version, "newer version", "new version", "latest version", "is available.", "Check now", "docker compose", "--pull always"]) if (text.includes(words)) found.push(words);
  for (const e of document.querySelectorAll("a, button, [role=tab], [role=option]")) {
    const label = e.textContent.trim();
    if (/^updates?$|^update to v?\d/i.test(label) || /update|releases\b/i.test(e.getAttribute("href") ?? "") || /^(tab-updates|update-)/.test(e.id)) found.push(`${e.localName} "${label}"`);
  }
  return found;
}, NEW);

/** Opens every page and every tab on it. */
async function everyPage(hub, routes) {
  const version = hub.cli(["--version"]).split(" ").pop();
  for (const [width, height] of SIZES) {
    const page = await hub.page(width, height);
    const look = async (where) => {
      const found = await offers(page);
      check("AC41", found.length === 0, `${width} ${where}: nothing about another version ${found.join(", ")}`);
    };
    for (const route of routes) {
      await hub.open(page, route);
      const shown = await textOf(page, "#app-version");
      check("AC41", shown === `v${version}`, `${width} ${route}: the sidebar says ${shown}`);
      await look(route);
      if (route === "/board") {
        await page.screenshot({ path: path.join(out, `no-update-board-${width}.png`) });
        if (width < 1024) {
          await page.click("#nav-open");
          await until(() => page.$eval("#sidebar", (s) => s.getBoundingClientRect().left === 0));
          await look("the open drawer");
          await page.screenshot({ path: path.join(out, `no-update-drawer-${width}.png`) });
          await page.keyboard.press("Escape");
        }
      }
      for (const tab of await page.$$eval("[role=tab][id]", (all) => all.map((e) => e.id))) {
        await page.$eval(`#${tab}`, (e) => e.click());
        await until(() => page.$eval(`#${tab}`, (e) => e.ariaSelected === "true"));
        await page.waitForNetworkIdle({ idleTime: 200, timeout: 20000 }).catch(() => {});
        await look(`${route} ${tab}`);
        if (route === "/settings" && tab === "tab-access") await page.screenshot({ path: path.join(out, `no-update-settings-${width}.png`), fullPage: true });
      }
    }
    await hub.open(page, "/board");
    await page.keyboard.down("Control");
    await page.keyboard.press("k");
    await page.keyboard.up("Control");
    check("AC41", await until(() => page.$$eval("[role=option]", (all) => all.length > 0)), `${width}: "Jump to" opens`);
    await look("Jump to");
    check("AC41", page.problems.length === 0, `${width}: no script error or policy message ${page.problems.join("; ")}`);
    await page.close();
  }
}

/** The old routes answer as routes that never existed. */
async function oldRoutes(hub) {
  const pairs = [["GET", "/api/update", "/api/made-up", 404], ["POST", "/api/update/check", "/api/made-up/check", 405], ["POST", "/api/update/install", "/api/made-up/install", 405]];
  for (const [method, old, madeUp, status] of pairs) {
    const body = method === "POST" ? {} : undefined;
    const [a, b] = [await ask(hub, old, body), await ask(hub, madeUp, body)];
    check("AC41", a.status === status && JSON.stringify(a) === JSON.stringify(b), `${method} ${old} gives ${a.status}, a made-up path gives ${b.status}`);
  }
}

const setRow = (hub, key, value) => hub.sql("c.execute('INSERT OR REPLACE INTO app(key, value) VALUES(?, ?)', (args[0], json.dumps(args[1])))", key, value);
const oldCheck = (now) => ({ at_ms: now - 48 * 60 * MINUTE, good_at_ms: now - 48 * 60 * MINUTE, latest: { version: NEW, files: RELEASE.assets.map((a) => a.name) }, error: null });

/** A hub with an old check date. Returns what is left to do after the wait. */
async function noLookUp() {
  const hub = new Hub({ ownHome: true, bin: BIN });
  const recorder = new Recorder(hub.tmp);
  const task = hub.task("Export report");
  const build = hub.intent("Export it", "build", { task, repos: ["api"], reports: true });
  const done = hub.intent("Page the list", "done", { repos: ["web"], reports: true });
  setRow(hub, "update_check", oldCheck(Date.now()));
  await hub.serve({ env: { DTECH_AIDLC_CURL: recorder.program } });
  const start = performance.now();
  return {
    hub,
    look: async () => {
      await everyPage(hub, ["/", "/monitor", "/settings", "/board", `/board/task/${task}`, `/board/intent/${build}`, `/board/intent/${done}`, "/board/extensions", "/assistant"]);
      await oldRoutes(hub);
    },
    end: async () => {
      await new Promise((r) => setTimeout(r, Math.max(0, start + WAIT - performance.now())));
      const asked = recorder.lookUps();
      check("AC41", asked.length === 0, `${Math.round((performance.now() - start) / MINUTE)} minutes after the start nobody was asked for a release or tag ${[...new Set(asked)].join("; ")}`);
      check("AC41", (await ask(hub, "/api/app")).status === 200, "and the hub still serves");
    },
  };
}

/** A home that a branch build left behind in the middle of an update. */
async function leftovers() {
  const hub = new Hub({ ownHome: true, bin: BIN });
  try {
    const recorder = new Recorder(hub.tmp);
    const bin = hub.installed();
    const files = [path.join(hub.home, "update.lock"), path.join(hub.home, "update.json"), path.join(hub.home, "backups", "dtech-aidlc.db"), ...PROGRAMS.map((name) => path.join(bin, `${name}.previous`))];
    fs.mkdirSync(path.join(hub.home, "backups"));
    for (const file of files) fs.writeFileSync(file, file.endsWith(".json") ? JSON.stringify({ state: "done", from: "2.42.1", to: "2.43.0" }) : "");
    const contents = () => files.map((file) => (fs.existsSync(file) ? fs.readFileSync(file, "utf8") : null)).join("\n");
    const before = contents();
    const id = hub.intent("Export report", "plan");
    hub.cli(["intent", "run", id]);
    setRow(hub, "update_check", oldCheck(Date.now()));
    setRow(hub, "update_hold", { until_ms: Date.now() + 14 * MINUTE });
    await hub.serve({ bin, run: true, env: { DTECH_AIDLC_CURL: recorder.program } });
    check("AC42", (await ask(hub, "/api/app")).status === 200, "the hub serves");
    const session = () => JSON.parse(hub.cli(["status", id, "--json"])).runner;
    check("AC42", await until(() => session().spawns > 0, 30000), `a queued intent starts a session, it is ${session().state}`);

    const sent = await ask(hub, "/api/assistant/messages", { text: "Remember that" });
    const chat = sent.body.chat;
    const overview = async (id) => (await ask(hub, `/api/assistant?chat=${id}`)).body;
    const replied = chat && (await until(async () => {
      const now = await overview(chat);
      return !now.busy && now.messages.length === 2 && now.messages[1].state === "done";
    }));
    check("AC42", !!replied, `a reply of the Assistant ends ${sent.body.message ?? ""}`);

    const on = await ask(hub, "/api/settings/host-control", { on: true, accept: true }, "PUT");
    check("AC42", on.body.on === true, `host control can be turned on ${on.body.message ?? ""}`);
    const wanted = await ask(hub, "/api/assistant/messages", { text: "Run for 60 s: echo still works" });
    const proposal = wanted.body.chat && (await until(async () => {
      const now = await overview(wanted.body.chat);
      return !now.busy && now.proposals[0];
    }));
    if (!proposal) return check("AC42", false, `a host command is proposed ${wanted.body.message ?? ""}`);
    const { command, folder, limit_s } = proposal.action;
    const told = await ask(hub, `/api/assistant/actions/${proposal.id}`, { decision: "confirm", shown: { command, folder, limit_s } });
    const view = await until(async () => {
      const now = (await ask(hub, `/api/assistant/host-actions/${proposal.id}`)).body;
      return now.state === "done" && now;
    }, 30000);
    check("AC42", !!view && view.output.includes("still works"), `a confirmed host command ends as done ${told.body.message ?? ""}`);
    check("AC42", contents() === before, "the files of the update are as before");
  } finally {
    await hub.close();
  }
}

await main(async () => {
  // A release build ignores the fake keychain of the fixture. Set before the first Hub, which runs the CLI at once.
  const secrets = fs.mkdtempSync(path.join(os.tmpdir(), "aidlc-secrets-"));
  process.env.DTECH_AIDLC_SECRET_DIR = secrets;
  let watched;
  try {
    watched = await noLookUp();
    await watched.look();
    await leftovers();
    await watched.end();
  } finally {
    await watched?.hub.close();
    fs.rmSync(secrets, { recursive: true, force: true });
  }
});

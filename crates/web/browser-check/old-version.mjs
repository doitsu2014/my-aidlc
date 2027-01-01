// Browser check: an older version of the hub on the data of this one, and the first upgrade by hand (AC19, AC32).
// Usage: OLD_BIN=<folder with the debug programs of 2.42.1> node old-version.mjs <screenshot-dir> [upgrade]. With
// `upgrade` only the upgrade runs, which also works with the programs of 2.41.0. See README.md.
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { check, Hub, main, outDir, textOf, until } from "./fixture.mjs";

const out = outDir();
const OLD = path.resolve(process.env.OLD_BIN ?? "");
if (!fs.existsSync(path.join(OLD, "dtech-aidlc-web"))) throw new Error("set OLD_BIN to the folder with the older programs");
const PROGRAMS = ["dtech-aidlc", "dtech-aidlc-web", "dtech-aidlc-mcp"];
const SIZES = [[1280, 900], [375, 812]];
const CARD = "article.proposal";
const UNKNOWN = "Result unknown: the hub stopped while it ran.";
/** More than the newest 512 bytes, which do not show while a command runs. */
const STARTED = "printf 'started %.0s' {1..99}";
const STAYS = "What it had already changed stays.";

/** The version that a folder of programs says. Not asked of `dtech-aidlc-web`: older ones do not answer. */
const versionOf = (bin) => spawnSync(path.join(bin, "dtech-aidlc"), ["--version"], { encoding: "utf8" }).stdout.trim().split(" ").pop();

/** The hub's JSON answer, asked as the page does. */
async function ask(hub, route, body, method = body ? "POST" : "GET") {
  const token = new URLSearchParams(hub.fragment.slice(1)).get("token");
  const headers = { Authorization: `Bearer ${token}`, Origin: hub.origin, "Content-Type": "application/json" };
  const r = await fetch(hub.origin + route, { method, headers, body: body && JSON.stringify(body) });
  return { status: r.status, body: await r.json() };
}

/** Kills the hub, as an administrator or the kernel can. */
async function kill(hub) {
  const gone = new Promise((r) => hub.server.once("exit", r));
  hub.server.kill("SIGKILL");
  await gone;
}

/** The text of each card on the page, by the number of its proposal. */
const cards = (page) => page.$$eval(CARD, (all) => Object.fromEntries(all.map((e) => [e.id.replace("proposal-", ""), e.textContent])));

/** A tab whose pictures show no real person and no real machine. */
async function tab(hub, width, height) {
  const page = await hub.page(width, height);
  await page.change("/api/assistant", (v) => (v.machine ? { ...v, machine: { ...v.machine, user: "sam", machine: "hub-host" } } : v));
  await page.change("/api/settings/host-control", (v) => ({ ...v, user: "sam" }));
  await page.change("/api/resources", (v) => ({ ...v, host: "hub-host", gpus: [] }));
  return page;
}

/** Opens the only chat in both sizes, and calls `look(page, width)` when all its cards are there. */
async function openChat(hub, count, look) {
  for (const [width, height] of SIZES) {
    const page = await tab(hub, width, height);
    await hub.open(page, "/assistant");
    const came = await until(async () => (await page.$$(CARD)).length === count);
    check("AC32", came, `${width}: the chat loads with its ${count} cards`);
    await look(page, width);
    check("AC32", page.problems.length === 0, `${width}: no script error or policy message ${page.problems.join("; ")}`);
    await page.close();
  }
}

const shot = async (page, name, width) => page.screenshot({ path: path.join(out, `${name}-${width}.png`), fullPage: true });
const inChat = async (page, name, width) => {
  // The whole conversation, which scrolls inside the page.
  await page.setViewport({ width, height: 4200 });
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
  await shot(page, name, width);
};

/** A database of the new version with a host action in every state, opened by the old one, and by the new one again. */
async function goBack() {
  const hub = new Hub({ ownHome: true });
  try {
    await hub.serve();
    const on = await ask(hub, "/api/settings/host-control", { on: true, accept: true }, "PUT");
    check("AC32", on.body.on === true, `the new version has host control on ${on.body.message ?? ""}`);
    let chat;
    const overview = async () => (await ask(hub, `/api/assistant${chat ? `?chat=${chat}` : ""}`)).body;
    const view = async (id) => (await ask(hub, `/api/assistant/host-actions/${id}`)).body;
    const propose = async (seconds, command) => {
      const known = (await overview()).proposals.length;
      const sent = await ask(hub, "/api/assistant/messages", { text: `Run for ${seconds} s: ${command}`, ...(chat && { chat }) });
      chat ??= sent.body.chat;
      const page = await until(async () => {
        const now = await overview();
        return !now.busy && now.proposals.length === known + 1 && now;
      });
      if (!page) throw new Error(`no proposal for ${command}: ${JSON.stringify(sent.body)}`);
      return page.proposals.at(-1);
    };
    const confirm = async (p) => {
      const { command, folder, limit_s } = p.action;
      return ask(hub, `/api/assistant/actions/${p.id}`, { decision: "confirm", shown: { command, folder, limit_s } });
    };
    const has = (id, state) => until(async () => (await view(id)).state === state, 60000);

    // ---- Every state, each made by a real command ----
    const work = path.join(hub.env.HOME, "dtech-aidlc-files");
    const cases = [];
    const add = async (state, seconds, command, words, before = async () => {}, during = async () => {}) => {
      const p = await propose(seconds, command);
      await before(p);
      const told = await confirm(p);
      await during(p);
      check("AC32", await has(p.id, state), `the new version has a command that is ${state} ${told.body.message ?? ""}`);
      cases.push({ id: p.id, state, words, command });
    };
    const printed = async (p) => {
      if (!(await until(async () => (await view(p.id)).output?.includes("started")))) throw new Error(`proposal ${p.id} does not run`);
    };
    await add("done", 60, "echo free space", "Done. Confirmed by a person, through the Assistant.");
    await add("stopped", 60, `${STARTED}; sleep 50`, `Not done: Stopped by a person after `, undefined, async (p) => {
      await printed(p);
      await ask(hub, `/api/assistant/host-actions/${p.id}/stop`, {});
    });
    await add("timed_out", 1, "sleep 50", `Not done: Stopped at its time limit, after 1 second. ${STAYS}`);
    await add("output_limit", 60, "yes 0123456789012345678901234567890123456789", "Not done: Stopped after ");
    await add("failed", 60, "echo never", "Not done: Nothing ran. ", async () => {
      fs.renameSync(work, `${work}-old`);
      fs.symlinkSync(`${work}-old`, work);
    }, async () => {
      fs.unlinkSync(work);
      fs.renameSync(`${work}-old`, work);
    });
    const dismissed = await propose(60, "echo dismissed");
    await ask(hub, `/api/assistant/actions/${dismissed.id}`, { decision: "dismiss" });
    cases.push({ id: dismissed.id, state: "dismissed", words: "Dismissed. Nothing changed.", command: "echo dismissed" });
    const late = await propose(60, "echo late");
    hub.sql("c.execute('UPDATE assistant_actions SET at_ms = at_ms - 960000 WHERE id = ?', (args[0],))", late.id);
    cases.push({ id: late.id, state: "expired", words: "Expired after 15 minutes. Nothing changed; ask for it again.", command: "echo late" });
    // The hub is killed while it runs, and marks it at its next start.
    const cut = await propose(600, `${STARTED}; sleep 500`);
    await confirm(cut);
    await printed(cut);
    await kill(hub);
    await hub.serve();
    check("AC32", await has(cut.id, "interrupted"), "the new version has a command that is interrupted");
    cases.push({ id: cut.id, state: "interrupted", words: UNKNOWN, command: `${STARTED}; sleep 500` });
    const open = await propose(60, "touch made-by-the-open-one");
    cases.push({ id: open.id, state: "open", words: "Nothing changes until you confirm.", command: "touch made-by-the-open-one" });
    const running = await propose(600, `${STARTED}; sleep 501`);
    await confirm(running);
    await printed(running);

    const before = {};
    await openChat(hub, cases.length + 1, async (page, width) => {
      before[width] = await cards(page);
    });
    const views = {};
    for (const { id } of cases) views[id] = await view(id);
    // The row still says that it runs when the older version opens the file.
    await kill(hub);
    cases.push({ id: running.id, state: "running", words: UNKNOWN, command: `${STARTED}; sleep 501` });

    // ---- The older version ----
    await hub.serve({ bin: OLD });
    const old = await overview();
    check("AC32", old.proposals.length === cases.length && old.proposals.every((p) => p.result === null), `${versionOf(OLD)} reads ${old.proposals.length} proposals, none with a result`);
    await openChat(hub, cases.length, async (page, width) => {
      const shown = await cards(page);
      for (const { id, state, words, command } of cases) {
        const card = shown[id] ?? "";
        check("AC32", card.includes(state === "open" ? "Confirm: unknown proposal" : "Unknown proposal") && card.includes(words) && card.includes(command), `${width} ${versionOf(OLD)}: the card of ${state} says "${words}"`);
      }
      const links = await page.$$eval(`${CARD} a`, (all) => all.map((a) => a.getAttribute("href")));
      check("AC32", links.every((l) => !/\/board\/(intent|task)/.test(l)), `${width}: no card links to an intent or a task ${links.join(" ")}`);
      await inChat(page, "old-version-chat", width);
      const button = await page.$(`#proposal-${open.id} button`);
      check("AC32", (await button.evaluate((b) => b.textContent.trim())) === "Confirm", `${width}: the open one can be confirmed`);
      const answers = page.answered;
      await button.click();
      await until(() => page.answered > answers);
      const said = await until(async () => {
        const text = await textOf(page, "main");
        return text.includes("cannot propose host_command");
      });
      check("AC32", !!said && (await overview()).proposals.find((p) => p.id === open.id).state === "open", `${width}: Confirm is refused and changes nothing`);
      await inChat(page, "old-version-refused", width);
    });
    const refused = await confirm(open);
    const plain = await ask(hub, `/api/assistant/actions/${open.id}`, { decision: "confirm" });
    check("AC32", refused.status >= 400 && plain.status >= 400, `confirming the open one is refused: ${plain.status} ${plain.body.message ?? plain.body.error}`);
    check("AC32", !fs.existsSync(path.join(work, "made-by-the-open-one")), "and its command did not run");
    await hub.stop();

    // ---- The new version again ----
    await hub.serve();
    check("AC32", await has(running.id, "interrupted"), "the command that ran is interrupted now");
    for (const { id, state } of cases.filter((c) => views[c.id])) {
      check("AC32", JSON.stringify(await view(id)) === JSON.stringify(views[id]), `the state and output of ${state} are as before`);
    }
    await openChat(hub, cases.length, async (page, width) => {
      const after = await cards(page);
      const changed = cases.filter((c) => c.state !== "running" && after[c.id] !== before[width][c.id]).map((c) => `${c.state}: ${before[width][c.id]} | ${after[c.id]}`);
      check("AC32", changed.length === 0, `${width}: every card is as before ${changed.join("; ")}`);
    });
    const told = await confirm(open);
    check("AC32", told.status === 200 && (await has(open.id, "done")) && fs.existsSync(path.join(work, "made-by-the-open-one")), "the open one can be confirmed here");
  } finally {
    await hub.close();
  }
}

/** Reads a copy of the database: whether it is sound, and how many rows the task and the chat have. */
const COPIED = `import sqlite3, sys
c = sqlite3.connect(sys.argv[1])
one = lambda sql, *args: c.execute(sql, args).fetchone()[0]
print(one("PRAGMA integrity_check"), one("SELECT COUNT(*) FROM tasks WHERE id = ?", sys.argv[2]), one("SELECT COUNT(*) FROM assistant_chats WHERE id = ?", sys.argv[3]))`;

/** Every value of `was` is in `is`; the new version may add fields. `checked_at` is when the hub asked, not data. Returns the places that differ. */
function lost(was, is, at = "") {
  if (Array.isArray(was)) {
    if (!Array.isArray(is) || is.length !== was.length) return [at];
    return was.flatMap((v, i) => lost(v, is[i], `${at}/${i}`));
  }
  if (was && typeof was === "object") return Object.keys(was).filter((k) => k !== "checked_at").flatMap((k) => lost(was[k], is?.[k], `${at}/${k}`));
  return was === is ? [] : [`${at}: ${JSON.stringify(was)} is now ${JSON.stringify(is)}`];
}

/**
 * An intent as versions from 2.42.0 on answer it. Before, `proof` of a stage had the pictures as `screenshots` and the
 * number of those left out as `hidden`; now it counts both in `images.current`. Says so when it changes something.
 */
function withImages(route, intent) {
  const renamed = (intent.stages ?? []).filter((s) => s.proof?.screenshots);
  for (const stage of renamed) {
    const { screenshots, hidden, ...proof } = stage.proof;
    stage.proof = { ...proof, images: { current: screenshots.length + hidden } };
  }
  if (renamed.length) console.log(`note /api/${route}: the old "screenshots" and "hidden" of ${renamed.length} stages are compared as "images.current"`);
  return intent;
}

/** A home and a hub of the old version, upgraded as docs/installation.md says. */
async function upgradeByHand() {
  const hub = new Hub({ ownHome: true, bin: OLD });
  try {
    const bin = hub.installed();
    const task = hub.task("Export report", { type: "bug", hints: ["api"], description: "As CSV" });
    const build = hub.intent("Export it", "build", { task, repos: ["api"], reports: true });
    const done = hub.intent("Page the list", "done", { repos: ["web"], reports: true });
    hub.cli(["settings", "general", "--name", "Payments"]);
    hub.cli(["settings", "workflow", "--max-parallel", "2"]);
    await hub.serve({ bin });
    const said = await ask(hub, "/api/assistant/messages", { text: "Remember that" });
    const chat = said.body.chat;
    check("AC19", await until(async () => !(await ask(hub, `/api/assistant?chat=${chat}`)).body.busy && (await ask(hub, `/api/assistant?chat=${chat}`)).body.messages.length === 2), "the old hub has a chat");
    const proposed = (await ask(hub, "/api/assistant/memory")).body.entries.at(-1);
    await ask(hub, "/api/assistant/memory", { proposal: proposed.id });
    const routes = ["tasks", `tasks/${task}`, "intents", `intents/${build}`, `intents/${done}`, "settings/general", "settings/workflow", "settings/repos", `assistant?chat=${chat}`, "assistant/memory"];
    const data = async () => Object.fromEntries(await Promise.all(routes.map(async (r) => [r, (await ask(hub, `/api/${r}`)).body])));
    const before = await data();
    check("AC19", routes.every((r) => !before[r].error) && before["assistant/memory"].entries[0]?.state === "saved", "and tasks, intents, settings and a saved memory entry");
    await hub.stop();

    // The copy that docs/installation.md asks for, made while the hub is stopped.
    const copy = path.join(hub.tmp, "copy");
    fs.mkdirSync(copy);
    const databases = fs.readdirSync(hub.home).filter((name) => name.startsWith("dtech-aidlc.db"));
    for (const name of databases) fs.copyFileSync(path.join(hub.home, name), path.join(copy, name));

    // The archive has what release-assets.yml puts into it.
    const archive = path.join(hub.tmp, "new.tar.gz");
    const fresh = path.resolve(process.env.BIN_DIR || path.join(import.meta.dirname, "../../../target/debug"));
    hub.run("tar", ["-czf", archive, "-C", fresh, ...PROGRAMS], hub.tmp);
    hub.run("tar", ["-xzf", archive, "-C", bin, ...PROGRAMS], hub.tmp);
    await hub.serve({ bin });

    const version = versionOf(fresh);
    check("AC19", version !== versionOf(OLD) && versionOf(bin) === version, `the programs changed from ${versionOf(OLD)} to ${version}`);
    const after = await data();
    for (const route of routes) {
      const differs = lost(withImages(route, before[route]), after[route]);
      check("AC19", differs.length === 0, `/api/${route} is as before ${differs.join("; ")}`);
    }
    const kept = hub.run("python3", ["-I", "-c", COPIED, path.join(copy, "dtech-aidlc.db"), task, chat], hub.tmp);
    check("AC19", kept === "ok 1 1", `the copy of ${databases.join(", ")} opens and has the task and the chat: ${kept}`);
    const control = (await ask(hub, "/api/settings/host-control")).body;
    check("AC19", control.on === false, "host control is off");
    const refused = await ask(hub, "/api/settings/host-control", { on: true }, "PUT");
    check("AC19", refused.status >= 400, "and turning it on still needs the consent");
    for (const [width, height] of SIZES) {
      const page = await tab(hub, width, height);
      await hub.open(page, "/board");
      check("AC19", await until(async () => (await textOf(page, "main")).includes("Export report")), `${width}: the Board shows the task`);
      check("AC19", (await textOf(page, "#app-version")) === `v${version}`, `${width}: the sidebar says v${version}`);
      await shot(page, "upgraded-board", width);
      await hub.open(page, "/assistant");
      check("AC19", await until(async () => (await textOf(page, "main")).includes("Remember that")), `${width}: the chat is there`);
      await shot(page, "upgraded-assistant", width);
      await hub.open(page, "/settings", "host-control");
      check("AC19", await until(async () => (await textOf(page, "#host-state")) === "Off"), `${width}: Settings says that host control is off`);
      await shot(page, "upgraded-host-control", width);
      check("AC19", page.problems.length === 0, `${width}: no script error or policy message ${page.problems.join("; ")}`);
      await page.close();
    }
  } finally {
    await hub.close();
  }
}

await main(async () => {
  if (process.argv[3] !== "upgrade") await goBack();
  await upgradeByHand();
});

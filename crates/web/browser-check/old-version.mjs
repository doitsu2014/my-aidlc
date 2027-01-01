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

/** The version that a folder of programs says. Not asked of `dtech-aidlc-web`: older ones do not answer. */
const versionOf = (bin) => spawnSync(path.join(bin, "dtech-aidlc"), ["--version"], { encoding: "utf8" }).stdout.trim().split(" ").pop();

/** The hub's JSON answer, asked as the page does. */
async function ask(hub, route, body, method = body ? "POST" : "GET") {
  const token = new URLSearchParams(hub.fragment.slice(1)).get("token");
  const headers = { Authorization: `Bearer ${token}`, Origin: hub.origin, "Content-Type": "application/json" };
  const r = await fetch(hub.origin + route, { method, headers, body: body && JSON.stringify(body) });
  return { status: r.status, body: await r.json() };
}

/** The text of each card on the page, by the number of its proposal. */
const cards = (page) => page.$$eval(CARD, (all) => Object.fromEntries(all.map((e) => [e.id.replace("proposal-", ""), e.textContent])));

/** A tab whose pictures show no real person and no real machine. */
async function tab(hub, width, height) {
  const page = await hub.page(width, height);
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

/** A chat of the new version with a proposal in every state, opened by the old one, and by the new one again. */
async function goBack() {
  const hub = new Hub({ ownHome: true });
  try {
    await hub.serve();
    let chat;
    const overview = async () => (await ask(hub, `/api/assistant${chat ? `?chat=${chat}` : ""}`)).body;
    const propose = async () => {
      const known = (await overview()).proposals.length;
      const sent = await ask(hub, "/api/assistant/messages", { text: "Make a task of it", ...(chat && { chat }) });
      chat ??= sent.body.chat;
      const page = await until(async () => {
        const now = await overview();
        return !now.busy && now.proposals.length === known + 1 && now;
      });
      if (!page) throw new Error(`no proposal: ${JSON.stringify(sent.body)}`);
      return page.proposals.at(-1).id;
    };
    const decide = (id, decision) => ask(hub, `/api/assistant/actions/${id}`, { decision });
    const cases = [];
    const add = async (state, words, after) => {
      const id = await propose();
      await after(id);
      cases.push({ id, state, words });
    };
    await add("done", "Done. Confirmed by a person, through the Assistant.", (id) => decide(id, "confirm"));
    await add("dismissed", "Dismissed. Nothing changed.", (id) => decide(id, "dismiss"));
    await add("expired", "Expired after 15 minutes. Nothing changed; ask for it again.", (id) => hub.sql("c.execute('UPDATE assistant_actions SET at_ms = at_ms - 960000 WHERE id = ?', (args[0],))", id));
    await add("open", "Nothing changes until you confirm.", () => {});
    const states = (page) => cases.every((c) => page.proposals.find((p) => p.id === c.id)?.state === c.state);
    check("AC32", states(await overview()), "the new version has a proposal in each state");
    const before = {};
    await openChat(hub, cases.length, async (page, width) => {
      before[width] = await cards(page);
    });
    await hub.stop();

    await hub.serve({ bin: OLD });
    check("AC32", states(await overview()), `${versionOf(OLD)} reads the same states`);
    await openChat(hub, cases.length, async (page, width) => {
      const shown = await cards(page);
      for (const { id, state, words } of cases) check("AC32", shown[id]?.includes(words), `${width} ${versionOf(OLD)}: the card of ${state} says "${words}"`);
      await inChat(page, "old-version-chat", width);
    });
    await hub.stop();

    await hub.serve();
    await openChat(hub, cases.length, async (page, width) => {
      const after = await cards(page);
      const changed = cases.filter((c) => after[c.id] !== before[width][c.id]).map((c) => `${c.state}: ${before[width][c.id]} | ${after[c.id]}`);
      check("AC32", changed.length === 0, `${width}: every card is as before ${changed.join("; ")}`);
    });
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
    for (const [width, height] of SIZES) {
      const page = await tab(hub, width, height);
      await hub.open(page, "/board");
      check("AC19", await until(async () => (await textOf(page, "main")).includes("Export report")), `${width}: the Board shows the task`);
      check("AC19", (await textOf(page, "#app-version")) === `v${version}`, `${width}: the sidebar says v${version}`);
      await shot(page, "upgraded-board", width);
      await hub.open(page, "/assistant");
      check("AC19", await until(async () => (await textOf(page, "main")).includes("Remember that")), `${width}: the chat is there`);
      await shot(page, "upgraded-assistant", width);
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

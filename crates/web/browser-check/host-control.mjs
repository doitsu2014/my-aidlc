// Browser check: host control (AC1, AC11, AC15, AC26), with the keyboard only: turned on in Settings, a command that the
// fake model proposes, its confirmation, its ends, a reload, and turned off again. The commands really run, in the
// sandbox and in a home of their own. Usage: node host-control.mjs <screenshot-dir>. See README.md.
import fs from "node:fs";
import path from "node:path";
import { check, focused, Hub, main, outDir, scrollsSideways, textOf, until } from "./fixture.mjs";

const out = outDir();
const SIZES = [1280, 375];
const CARD = "article.proposal.host";
const API = "/api/settings/host-control";
/** Longer than the card is wide, with its danger at the end. */
const LONG = `echo ${"one-long-word-without-a-break-".repeat(12)} && echo ${"some words ".repeat(20)}&& echo THE-END`;

/** Presses Tab until the focused element fits `test`, which runs in the page with `arg`. */
async function tabTo(page, test, arg) {
  for (let i = 0; i < 600; i++) {
    if (await page.evaluate(test, arg)) return;
    await page.keyboard.press("Tab");
  }
  throw new Error(`Tab does not reach ${JSON.stringify(arg)}`);
}

const toId = (page, id) => tabTo(page, (id) => document.activeElement.id === id, id);
/** The newest card, by its number: the chat is in the order of the clock, and a clock that is set back puts a new card above older ones. */
const newest = async (page) => {
  const ids = await page.$$eval(CARD, (all) => all.map((e) => Number(e.id.replace("proposal-", ""))));
  return `#proposal-${Math.max(0, ...ids)}`;
};
const toButton = async (page, label) =>
  tabTo(page, ([card, label]) => document.querySelector(card)?.contains(document.activeElement) && document.activeElement.textContent.trim() === label, [await newest(page), label]);
const pressId = async (page, id) => {
  await toId(page, id);
  await page.keyboard.press("Enter");
};
const pressButton = async (page, label) => {
  await toButton(page, label);
  await page.keyboard.press("Enter");
};

/** Whether each element shows all of its text: nothing is cut or scrolled away. */
const whole = (page, selector) => page.$$eval(selector, (all) => all.length > 0 && all.every((e) => e.scrollWidth <= e.clientWidth && e.scrollHeight <= e.clientHeight + 1 && getComputedStyle(e).textOverflow !== "ellipsis"));

await main(async () => {
  const hub = new Hub({ ownHome: true });
  try {
    const reports = path.join(hub.tmp, "reports");
    fs.mkdirSync(reports);
    await hub.serve();
    for (const width of SIZES) {
      const page = await hub.page(width, width === 375 ? 812 : 900);
      const shot = async (what) => {
        await page.evaluate(() => document.activeElement?.blur?.() ?? null);
        await page.screenshot({ path: path.join(out, `${what}-${width}.png`), fullPage: true });
      };
      // The pictures show no real person and no real machine.
      await page.change("/api/assistant", (v) => ({ ...v, machine: { ...v.machine, user: "sam", machine: "hub-host" } }));
      let settings = (v) => v;
      await page.change(API, (v) => settings({ ...v, user: "sam" }));
      await page.change("/api/resources", (v) => ({ ...v, host: "hub-host", gpus: [] }));
      const state = () => textOf(page, "#host-state");
      const panel = () => textOf(page, "#host-control");
      const card = async () => textOf(page, await newest(page));
      const cardHas = (text, limit) => until(async () => (await card()).includes(text), limit);
      /** The card alone, as it is then. */
      const shotCard = async (what) => (await page.$(await newest(page))).screenshot({ path: path.join(out, `assistant-${what}-${width}.png`) });
      const ask = async (text) => {
        const before = (await page.$$(CARD)).length;
        await toId(page, "assistant-text");
        await page.keyboard.type(text);
        await page.keyboard.press("Enter");
        const came = await until(async () => (await page.$$(CARD)).length === before + 1 && (await page.$eval(".chat-log", (e) => e.ariaBusy !== "true")));
        if (!came) throw new Error(`no card for ${text}`);
      };
      const confirmed = async (text) => {
        await ask(text);
        await pressButton(page, "Run this command");
      };

      // ---- Settings: off, a folder, on ----
      await hub.open(page, "/settings", "host-control");
      if ((await until(state)) === "Not available") {
        check("AC1", !(await page.$("#host-on")), `${width}: no sandbox on this system, so it cannot be turned on`);
        await page.close();
        continue;
      }
      check("AC1", (await state()) === "Off", `${width}: host control is off at first`);
      check("AC26", !(await scrollsSideways(page)), `${width}: Settings does not scroll sideways`);
      await shot("settings-off");
      check("AC1", await page.$eval("#host-on", (b) => b.disabled), `${width}: it cannot be turned on without the checkbox`);
      await toId(page, "host-folder");
      await page.keyboard.type(hub.home);
      await page.keyboard.press("Enter");
      check("AC11", await until(async () => (await textOf(page, "#host-problem")).length > 0), `${width}: the folder with the hub's token is refused: ${await textOf(page, "#host-problem")}`);
      await shot("settings-folder-refused");
      await toId(page, "host-folder");
      await page.evaluate(() => document.activeElement.select());
      await page.keyboard.type(reports);
      await page.keyboard.press("Enter");
      check("AC11", await until(async () => (await panel()).includes(`${reports}Read`)), `${width}: another folder is listed`);
      check("AC26", await whole(page, "#host-control .host-path"), `${width}: each path is shown in full`);
      await toId(page, "host-accept");
      await page.keyboard.press("Space");
      await pressId(page, "host-on");
      check("AC1", await until(async () => (await state()) === "On", 60000), `${width}: turned on after the checks passed ${await textOf(page, "#host-problem")}`);
      check("AC26", await until(async () => (await focused(page)) === "host-title"), `${width}: the focus goes to the title`);
      check("AC1", (await panel()).includes("all checks passed"), `${width}: and it says when it was checked`);
      await shot("settings-on");

      // ---- A command ----
      await hub.open(page, "/assistant");
      await until(() => page.$("#assistant-text"));
      await ask("Run for 60 s: echo free space | tee disk.txt; cat disk.txt");
      check("AC1", (await card()).includes("Needs your decision") && !fs.existsSync(path.join(hub.env.HOME, "dtech-aidlc-files/disk.txt")), `${width}: a proposed command waits and has not run`);
      check("AC26", (await until(async () => (await focused(page)).startsWith("proposal-"))) && !(await page.evaluate(() => document.activeElement.matches("button"))), `${width}: the focus goes to the card, not to its button`);
      const told = await card();
      check("AC1", ["echo free space | tee disk.txt; cat disk.txt", "dtech-aidlc-files", "sam, on hub-host", "1 minute", "Shows what you asked for.", "/bin/"].every((t) => told.includes(t)), `${width}: with every field`);
      await shotCard("waiting");
      await pressButton(page, "Run this command");
      check("AC1", await cardHas("Done, exit code 0", 30000), `${width}: it ran after the confirmation`);
      check("AC1", await cardHas("free space\nfree space"), `${width}: its output shows`);
      check("AC26", await until(async () => (await focused(page)).startsWith("proposal-")), `${width}: the focus stays on the card`);
      await cardHas("Took");
      await shotCard("done");
      check("AC1", fs.readFileSync(path.join(hub.env.HOME, "dtech-aidlc-files/disk.txt"), "utf8") === "free space\n", `${width}: and wrote its file`);
      fs.rmSync(path.join(hub.env.HOME, "dtech-aidlc-files/disk.txt"));
      const answers = () => page.$$eval(".chat-log", (all) => all.map((e) => e.textContent).join());
      await pressButton(page, "Ask about this result");
      check("AC26", await until(async () => (await focused(page)) === "assistant-text"), `${width}: "Ask about this result" only fills the field`);
      check("AC1", !(await answers()).includes("The command ended as"), `${width}: and sends nothing by itself`);
      await page.keyboard.press("Enter");
      check("AC1", await until(async () => (await answers()).includes("The command ended as done. It printed: free")), `${width}: the Assistant reads the result after the next message`);

      // ---- The whole command, however long ----
      await ask(`Run for 60 s: ${LONG}`);
      check("AC1", (await textOf(page, `${await newest(page)} .host-cmd`)) === LONG, `${width}: a long command is on the card in full`);
      check("AC26", await whole(page, `${CARD} .host-cmd`), `${width}: and nothing of it is cut or scrolled away`);
      check("AC26", !(await scrollsSideways(page)), `${width}: the page does not scroll sideways`);
      await shotCard("waiting-long");
      await pressButton(page, "Do not");
      check("AC1", await cardHas("Dismissed. Nothing ran."), `${width}: Do not dismisses it`);
      await shotCard("dismissed");

      // ---- Running, a reload, Stop ----
      await confirmed("Run for 600 s: for i in {1..40}; do echo line $((i+100)) is up; done; sleep 600");
      check("AC15", (await cardHas("Running for")) && (await cardHas("line 101 is up")), `${width}: a running command shows its output so far`);
      await hub.open(page, "/assistant");
      check("AC15", (await cardHas("Running for")) && (await cardHas("line 101 is up")), `${width}: also after a reload`);
      await cardHas("Running for 3 seconds");
      await shotCard("running");
      await pressButton(page, "Stop");
      check("AC15", (await cardHas("Stopped by a person")) && (await cardHas("All its processes have ended.")), `${width}: Stop ends it: ${await textOf(page, `${await newest(page)} .host-note`)}`);
      check("AC26", await until(async () => (await focused(page)).startsWith("proposal-")), `${width}: the focus stays on the card after Stop`);
      await cardHas("Took");
      await shotCard("stopped");

      // ---- The other ends ----
      await confirmed("Run for 2 s: echo slow; sleep 30");
      check("AC26", await cardHas("Time limit reached", 30000), `${width}: the time limit`);
      await cardHas("Took");
      await shotCard("time-limit");
      await confirmed("Run for 7 s: exit 3");
      check("AC26", await cardHas("Done, exit code 3", 30000), `${width}: another exit code`);
      await shotCard("exit-code");
      await confirmed("Run for 60 s: yes 0123456789012345678901234567890123456789");
      check("AC26", await cardHas("Output limit reached", 60000), `${width}: the output limit`);
      await cardHas("Took");
      await shotCard("output-limit");
      if (process.platform === "linux") {
        await confirmed("Run for 600 s: for i in {1..40}; do echo line $((i+100)) is up; done; sleep 600");
        await cardHas("line 101 is up");
        killSupervisor(hub.server.pid);
        check("AC26", (await cardHas("Interrupted", 30000)) && (await cardHas("supervisor_lost")), `${width}: a lost supervisor`);
        await cardHas("Took");
        await shotCard("interrupted");
      }
      // The folder is a link now, so nothing may run in it.
      const work = path.join(hub.env.HOME, "dtech-aidlc-files");
      fs.renameSync(work, `${work}-old`);
      fs.symlinkSync(`${work}-old`, work);
      await confirmed("Run for 60 s: echo never");
      check("AC26", (await cardHas("Not run", 30000)) && (await cardHas("Open Settings, Host control")), `${width}: a command that may not start says why`);
      await shotCard("not-run");
      fs.unlinkSync(work);
      fs.renameSync(`${work}-old`, work);
      await ask("Run for 60 s: echo late");
      hub.sql("c.execute(\"UPDATE assistant_actions SET at_ms = at_ms - 960000 WHERE state='open'\")");
      await hub.open(page, "/assistant");
      // It is older now than the cards before it.
      const old = () => page.evaluateHandle((root) => [...document.querySelectorAll(root)].find((e) => e.textContent.includes("Expired after 15 minutes.")), CARD);
      const expired = await until(async () => (await old()).asElement());
      check("AC26", !!expired, `${width}: an old proposal has expired`);
      await expired?.screenshot({ path: path.join(out, `assistant-expired-${width}.png`) });
      await page.screenshot({ path: path.join(out, `assistant-page-${width}.png`) });

      // ---- Settings: the list, not available, off ----
      await hub.open(page, "/settings", "host-control");
      check("AC15", await until(async () => (await panel()).includes("Recent host actions") && (await panel()).includes("Time limit reached")), `${width}: Settings lists what was run`);
      check("AC26", await whole(page, "#host-control .host-line"), `${width}: each command in full`);
      check("AC26", !(await scrollsSideways(page)), `${width}: the list does not scroll sideways`);
      await shot("settings-recent");
      await pressId(page, "host-check");
      check("AC1", await until(async () => (await focused(page)) === "host-check", 60000), `${width}: "Check protection" passes ${await textOf(page, "#host-problem")}`);
      settings = (v) => ({ ...v, on: false, available: false, code: "landlock_missing", reason: "Host control needs Linux 5.13 or newer with Landlock, on x86_64 or aarch64.", recent: [] });
      await hub.open(page, "/settings", "host-control");
      check("AC1", (await until(state)) === "Not available" && !(await page.$("#host-on")), `${width}: without a sandbox it cannot be turned on (canned answer)`);
      await shot("settings-not-available");
      settings = (v) => v;
      await hub.open(page, "/settings", "host-control");
      await until(() => page.$("#host-off"));
      await pressId(page, "host-off");
      check("AC1", await until(async () => (await state()) === "Off"), `${width}: turned off`);
      const row = await page.$$eval("#host-control button", (all) => all.findIndex((b) => b.ariaLabel?.startsWith("Remove ")));
      check("AC11", row >= 0, `${width}: the folder is still listed`);
      await tabTo(page, () => document.activeElement.ariaLabel?.startsWith("Remove "));
      await page.keyboard.press("Enter");
      check("AC11", await until(async () => !(await panel()).includes(reports)), `${width}: Remove takes it from the list`);
      hub.noChats();
      hub.sql("c.execute('DELETE FROM host_runs')");
      check("AC26", page.problems.length === 0, `${width}: no script error or policy message ${page.problems.join("; ")}`);
      await page.close();
    }
  } finally {
    await hub.close();
  }
});

/** Kills the process between the hub and its command, as an administrator can. */
function killSupervisor(server) {
  const numbers = fs.readdirSync("/proc").filter((n) => /^\d+$/.test(n));
  const parent = (n) => Number(fs.readFileSync(`/proc/${n}/stat`, "utf8").split(") ").at(-1).split(" ")[1]);
  const found = numbers.find((n) => {
    try {
      return parent(n) === server && fs.readFileSync(`/proc/${n}/cmdline`, "utf8").includes("host-supervise");
    } catch {
      return false;
    }
  });
  if (!found) throw new Error("no supervisor");
  process.kill(Number(found), "SIGKILL");
}

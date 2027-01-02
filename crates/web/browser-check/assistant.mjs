// Browser check: the Assistant page (AC9, AC12, AC17, AC18, AC19), with the keyboard only. Claude Code is
// fake-claude.py in the hub's real terminal, with the hub's real hooks, socket and tool server. Usage: node assistant.mjs <screenshot-dir> [ui]; `ui` runs only the
// checks of assistant-ui.mjs, which otherwise follow on the same hub. See README.md.
import path from "node:path";
import { assistantUi } from "./assistant-ui.mjs";
import { check, focused, Hub, main, outDir, scrollsSideways, textOf, until, VIEWPORTS } from "./fixture.mjs";

const out = outDir();
const LOG = ".chat-log";
const DIALOG = '[role="dialog"].modal';

/** Presses Tab until the focused element fits `test`, which runs in the page with `arg`. */
async function tabTo(page, test, arg) {
  for (let i = 0; i < 120; i++) {
    if (await page.evaluate(test, arg)) return;
    await page.keyboard.press("Tab");
  }
  throw new Error(`Tab does not reach ${test} ${arg}`);
}

const toId = (page, id) => tabTo(page, (id) => document.activeElement.id === id, id);
/** To the button with this text in the last element that matches `root`. */
const toButton = (page, root, label) =>
  tabTo(page, ([root, label]) => [...document.querySelectorAll(root)].at(-1)?.contains(document.activeElement) && document.activeElement.textContent.trim() === label, [root, label]);

const busy = (page) => page.$eval(LOG, (e) => e.ariaBusy === "true");
const has = (page, selector, text) => until(async () => (await textOf(page, selector)).includes(text));

await main(async () => {
  const hub = new Hub();
  try {
    const intent = hub.intent("Export the orders as CSV", "design", { repos: ["api"], ready: true, policy: "human" });
    await hub.serve();
    for (const [name, width, height] of process.argv[3] === "ui" ? [] : VIEWPORTS) {
      const page = await hub.page(width, height);
      const shot = (what) => page.screenshot({ path: path.join(out, `assistant-${name}-${what}.png`) });
      const tasks = () => JSON.parse(hub.cli(["task", "list", "--json"])).length;
      const say = async (text) => {
        await toId(page, "assistant-text");
        await page.keyboard.type(text);
        await page.keyboard.press("Enter");
      };
      const idle = () => until(async () => !(await busy(page)));
      const answered = async (text) => (await has(page, LOG, text)) && (await idle());
      const before = tasks();
      hub.chatMayEnd(false);
      // The pictures show no real machine.
      let gpus = (real) => real;
      await page.change("/api/resources", (v) => ({ ...v, host: "hub-host", gpus: gpus(v.gpus) }));

      // ---- A new chat, and a reply while it is written ----
      await hub.noChats();
      await hub.live();
      await hub.open(page, "/assistant");
      check("AC18", await has(page, "#assistant-notice", 'go to the AI provider of profile "machine"'), `${name}: the page says where the text goes`);
      check("AC18", (await textOf(page, "#memory")).includes("can still be in the text of old chats"), `${name}: the page says what clearing does not do`);
      check("AC19", (await textOf(page, "#sidebar nav")).includes("Assistant"), `${name}: the page is in the menu`);
      check("AC17", await has(page, "#resources", "CPU"), `${name}: the machine's numbers show`);
      await shot("1-new-chat");
      await say("Why is the export intent blocked?");
      check("AC9", await has(page, LOG, "The build stopped"), `${name}: the reply shows while it is written`);
      check("AC9", (await busy(page)) && !(await textOf(page, LOG)).includes("10,000"), `${name}: it is not complete yet`);
      check("AC18", (await page.$eval(LOG, (e) => e.role)) === "log", `${name}: the conversation is a log`);
      check("AC19", (await focused(page)) === "assistant-text" && !!(await page.$("#assistant-stop")), `${name}: the focus stays in the field, and Stop is offered`);
      await shot("2-writing");
      hub.chatMayEnd(true);
      check("AC9", await answered("10,000 rows"), `${name}: the reply is complete`);

      // ---- Confirm and dismiss ----
      await say("Make a task for it");
      const card = "article.proposal";
      check("AC12", await has(page, card, "Nothing changes until you confirm"), `${name}: the proposal shows`);
      const told = await textOf(page, card);
      const fields = ["Export times out on large reports", "bug", "api", "Export stops after 30 s when a report has more than 10,000 rows."];
      check("AC12", fields.every((t) => told.includes(t)), `${name}: with every field`);
      check("AC12", tasks() === before, `${name}: nothing happened yet`);
      check("AC18", await until(async () => (await focused(page)).startsWith("proposal-")), `${name}: the focus moves to the new card`);
      await idle();
      await shot("3-confirm");
      await toButton(page, card, "Confirm");
      await page.keyboard.press("Enter");
      check("AC12", await has(page, card, "Done. Confirmed by a person"), `${name}: the card says that it is done`);
      check("AC12", tasks() === before + 1, `${name}: one task more`);
      check("AC18", (await focused(page)).startsWith("proposal-"), `${name}: the focus stays on the card`);
      await shot("4-done");

      await say("Make another task");
      await page.keyboard.type("My next message");
      check("AC12", await until(async () => (await page.$$(card)).length === 2), `${name}: a second proposal`);
      await idle();
      check("AC18", (await focused(page)) === "assistant-text", `${name}: a person who types keeps the focus`);
      check("AC18", (await page.$eval("#assistant-text", (e) => e.value)) === "My next message", `${name}: and the text`);
      await toButton(page, card, "Do not");
      await page.keyboard.press("Enter");
      const last = () => page.$$eval(card, (all) => all.at(-1).textContent);
      check("AC12", await until(async () => (await last()).includes("Dismissed. Nothing changed.")), `${name}: Do not dismisses it`);
      check("AC12", tasks() === before + 1, `${name}: and no task is made`);
      await toId(page, "assistant-text");
      await page.evaluate(() => document.activeElement.select());
      await page.keyboard.press("Backspace");

      // ---- Memory ----
      await say("Remember this");
      check("AC10", await has(page, '[id^="fact-"]', "Prefer small tasks."), `${name}: a fact is only proposed`);
      check("AC10", !(await page.$(".memory-row")), `${name}: and not saved yet`);
      await idle();
      await toButton(page, '[id^="fact-"]', "Save to memory");
      await page.keyboard.press("Enter");
      check("AC10", await has(page, ".memory-row", "Prefer small tasks."), `${name}: saved after the confirmation`);
      await toId(page, "chat-details");
      await page.keyboard.press("Enter");
      await toId(page, "memory-add");
      await page.keyboard.press("Enter");
      await until(async () => (await focused(page)) === "memory-text");
      await page.keyboard.type("Release on Friday.");
      await toButton(page, DIALOG, "Save");
      await page.keyboard.press("Enter");
      check("AC18", await has(page, ".memory-list", "Release on Friday."), `${name}: a person adds an entry`);
      await shot("5-memory");
      await toId(page, "memory-clear");
      await page.keyboard.press("Enter");
      await until(() => page.$(`${DIALOG} .btn-danger`));
      await toButton(page, DIALOG, "Clear all");
      await page.keyboard.press("Enter");
      check("AC18", await has(page, "#memory", "Nothing saved."), `${name}: Clear all empties the memory`);
      await toId(page, name === "narrow" ? "rail-back" : "chat-details");
      await page.keyboard.press("Enter");
      await until(async () => (await focused(page)) === "chat-details" && !(await page.$eval("#memory", (e) => e.checkVisibility())));

      // ---- A gate stays with a person ----
      await say(`Approve ${intent}`);
      check("AC13", await answered("I cannot decide gates"), `${name}: the Assistant decides no gate`);
      check("AC13", !!(await page.$(`${LOG} a[href="/board/intent/${intent}"]`)), `${name}: and links to the decision`);
      await shot("6-gate");

      // ---- After a reload ----
      await hub.open(page, "/assistant");
      check("AC9", await has(page, LOG, "Why is the export intent blocked?"), `${name}: a reload keeps the chat`);
      gpus = () => null;
      await hub.open(page, "/assistant");
      const parts = () => page.$$eval("#resources li", (all) => all.map((l) => l.textContent));
      check("AC17", await until(async () => (await parts()).some((l) => l.includes("GPUnot available"))), `${name}: without a GPU it says so (canned answer)`);
      check("AC17", (await parts()).some((l) => /^Memory\d/.test(l)), `${name}: and the rest still shows (canned answer)`);
      check("AC19", !(await scrollsSideways(page)), `${name}: the page does not scroll sideways`);
      await has(page, LOG, "I cannot decide gates");
      await shot("8-no-gpu");
      await page.screenshot({ path: path.join(out, `assistant-${name}-9-full.png`), fullPage: true });

      // ---- Delete ----
      check("AC10", await page.$eval("#chat-delete", (b) => b.disabled), `${name}: a chat cannot be deleted while its session runs`);
      await hub.types("/exit\r");
      check("AC9", await has(page, "#chat-notice", "Claude Code ended"), `${name}: the page says that the session ended`);
      check("AC9", (await has(page, LOG, "I cannot decide gates")) && (await page.$eval("#assistant-text", (e) => e.disabled)), `${name}: the chat can be read, and nothing can be written`);
      await shot("7-ended");
      await toId(page, "chat-delete");
      await page.keyboard.press("Enter");
      await until(() => page.$(`${DIALOG} .btn-danger`));
      await toButton(page, DIALOG, "Delete chat");
      await page.keyboard.press("Enter");
      check("AC10", await has(page, LOG, "No Claude Code session"), `${name}: the deleted chat is gone`);
      check("AC19", page.problems.length === 0, `${name}: no script error or policy message ${page.problems.join("; ")}`);
      await page.close();
    }
    await assistantUi(hub, out);
  } finally {
    await hub.close();
  }
});

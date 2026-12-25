// Browser check: how the Assistant page looks and behaves: the chat list, messages, "Try again", scrolling, the message
// field, proposals and the phone. assistant.mjs runs it on its hub, after its own checks. The numbers are the acceptance
// criteria of the intent that redesigned the page. See README.md.
import path from "node:path";
import { check, focused, scrollsSideways, textOf, until, VIEWPORTS } from "./fixture.mjs";

const LOG = ".chat-log";
const PROMPT_TEXT = "It cannot decide gates, merge, delete or change settings.";

const count = { ok: 0, failed: 0 };
const ui = (ac, ok, what) => {
  count[ok ? "ok" : "failed"] += 1;
  check(`UI-${ac}`, !!ok, what);
};

/** Whether an element that matches is drawn. */
const seen = (page, selector) => page.$$eval(selector, (all) => all.some((e) => e.checkVisibility({ visibilityProperty: true })));
const has = (page, selector, text) => until(async () => (await textOf(page, selector)).includes(text));
/** The names of the visible controls. */
const named = (page, name) =>
  page.$$eval("main :is(button, a)", (all, name) => all.filter((e) => e.checkVisibility({ visibilityProperty: true }) && (e.ariaLabel || e.textContent).trim() === name).length, name);

const TWO = [{ role: "person", text: "What waits for me?" }, { role: "assistant", text: "One gate waits for you." }];
const TITLES = ["Why is the export intent blocked?", "What waits for me?", "Split the billing task", "Which runs failed this week?", "Rename orders to purchases", "Is the design of the invoice page approved?", "Compare the two export formats", "Prepare the release task", "Which intents touch the api repo?"];

/** Nine chats, a day apart; the first is the newest. Returns their ids. */
const nineChats = (hub) => TITLES.map((title, i) => hub.chat(title, { minutes: 1440 * i + 1, messages: [{ role: "person", text: title }, { role: "assistant", text: `Answer ${i + 1}.` }] }));

/** AC2, AC3, AC4: every chat can be found and opened. */
async function chatList({ hub, page, name, phone, shot }) {
  hub.noChats();
  const ids = nineChats(hub);
  await hub.open(page, "/assistant");
  ui("AC2", await has(page, LOG, "Answer 1."), `${name}: the page opens the chat that was used last`);
  const rows = () => page.$$eval(".chat-row", (all) => all.filter((r) => r.checkVisibility()).map((r) => ({ title: r.querySelector("span").textContent, time: r.querySelector("time").textContent, current: r.ariaCurrent })));
  const oldest = `#chat-${ids[8]}`;
  const inLog = async () => ui("AC22", await until(() => page.evaluate((log) => document.activeElement.matches(log), LOG)), `${name}: opening a chat puts the focus into the conversation`);
  if (phone) {
    ui("AC3", !(await seen(page, ".chat-rail")), `${name}: the conversation has the whole width`);
    await page.click("#chat-list-open");
    ui("AC3", (await until(async () => (await rows()).length === 9)) && !(await seen(page, "#rail-more")), `${name}: "Chats" shows all nine`);
    ui("AC3", !(await seen(page, ".chat")) && (await until(async () => (await focused(page)) === "rail-title")), `${name}: in place of the chat, with the focus`);
    await shot("chats");
    ui("AC4", (await named(page, "New chat")) === 1, `${name}: one "New chat" in the chat list`);
    await page.click(oldest);
    ui("AC3", (await has(page, LOG, "Answer 9.")) && (await seen(page, LOG)), `${name}: a press opens the oldest`);
    await inLog();
    await page.click("#chat-list-open");
    await page.click("#rail-back");
    ui("AC22", (await until(async () => (await focused(page)) === "chat-list-open")) && (await seen(page, LOG)), `${name}: "Back" leads to the chat and to the button`);
  } else {
    const five = await rows();
    ui("AC2", five.map((r) => r.title).join() === TITLES.slice(0, 5).join(), `${name}: the five newest chats are listed`);
    ui("AC2", /^\d\d:\d\d$|^Yesterday$/.test(five[0].time) && five.slice(2).every((r) => /^\d+ [A-Z][a-z]{2}( \d{4})?$/.test(r.time)), `${name}: each with its time (${five.map((r) => r.time)})`);
    ui("AC2", five.map((r) => r.current).join() === "true,,,,", `${name}: and the current one is marked`);
    ui("AC2", (await textOf(page, "#rail-more")) === "Show all 9 chats", `${name}: "Show all 9 chats" is there`);
    await page.click("#rail-more");
    ui("AC2", await until(async () => (await rows()).length === 9), `${name}: it shows them`);
    ui("AC22", await until(async () => (await focused(page)) === `chat-${ids[5]}`), `${name}: with the focus on the first new one`);
    await page.click(oldest);
    ui("AC2", await has(page, LOG, "Answer 9."), `${name}: the oldest opens with the second press`);
    await inLog();
  }
  ui("AC4", (await named(page, "New chat")) === 1, `${name}: one "New chat" beside the conversation`);

  // ---- From Memory and resources ----
  await page.click("#chat-details");
  ui("AC22", await until(async () => (await focused(page)) === "rail-title"), `${name}: Memory and resources takes the focus`);
  ui("AC4", (await named(page, "New chat")) === 1 && (await seen(page, "#memory")) && (await seen(page, "#resources")), `${name}: one "New chat" beside Memory and resources`);
  await page.click("#rail-all");
  ui("AC3", (await until(async () => (await rows()).length === 9)) && (await until(async () => (await focused(page)) === "rail-title")), `${name}: "All chats" shows every chat`);
  await page.click(`#chat-${ids[5]}`);
  ui("AC3", await has(page, LOG, "Answer 6."), `${name}: and one press opens an old one`);
  if (!phone) {
    const six = await rows();
    ui("AC4", six.length === 6 && six[5].title === TITLES[5] && six[5].current === "true", `${name}: the sixth chat is listed and marked while it is open`);
  } else {
    await page.click("#chat-list-open");
    await page.click("#rail-new");
    ui("AC4", (await has(page, LOG, PROMPT_TEXT)) && (await seen(page, LOG)), `${name}: "New chat" in the list shows a new chat`);
    ui("AC4", await until(async () => (await focused(page)) === "assistant-text"), `${name}: with the focus in the field`);
  }
  await page.click("#chat-details");
  if (phone) await page.click("#rail-back");
  else await page.click("#chat-details");
  ui("AC22", await until(async () => (await focused(page)) === "chat-details"), `${name}: closing it leads back to its button`);
}

/** AC20: a refusal shows where the person is. */
async function errorsInView({ hub, page, name, phone }) {
  hub.noChats();
  hub.chat("What waits for me?", { messages: TWO });
  hub.sql("c.execute(\"INSERT INTO assistant_memory(hub,state,text,at_ms) VALUES(?,'saved','Release on Friday.',1)\", (args[0],))", hub.dir);
  await hub.open(page, "/assistant");
  await has(page, LOG, "One gate waits");
  const stop = await page.reply("POST", "/memory/clear", 500, { error: "assistant_unavailable", message: "the database is locked" });
  await page.click("#chat-details");
  await page.click("#memory-clear");
  await page.waitForSelector(".modal .btn-danger");
  await page.click(".modal .btn-danger");
  const at = phone ? "#rail-problem" : "#assistant-problem";
  ui("AC20", (await has(page, at, "Not cleared: the database is locked")) && (await seen(page, at)), `${name}: "Not cleared" is in view (canned answer)`);
  ui("AC20", !(await seen(page, phone ? "#assistant-problem" : "#rail-problem")), `${name}: and shows once`);
  stop();
}

/** Runs all of it at both sizes and prints its own count. */
export async function assistantUi(hub, out) {
  for (const [name, width, height] of VIEWPORTS) {
    const page = await hub.page(width, height);
    // The pictures show no real machine.
    await page.change("/api/resources", (v) => ({ ...v, host: "hub-host" }));
    const shot = (what) => page.screenshot({ path: path.join(out, `assistant-ui-${name}-${what}.png`) });
    const run = { hub, page, name, phone: name === "narrow", shot };
    for (const part of [chatList, errorsInView]) await part(run);
    ui("AC21", !(await scrollsSideways(page)), `${name}: the page does not scroll sideways`);
    ui("AC21", page.problems.length === 0, `${name}: no script error or policy message ${page.problems.join("; ")}`);
    await page.close();
  }
  console.log(`assistant-ui: ${count.ok} ok, ${count.failed} failed`);
}

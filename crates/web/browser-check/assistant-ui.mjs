// Browser check: how the Assistant page looks and behaves: the chat list, messages, "Try again", scrolling, the message
// field, proposals and the phone. assistant.mjs runs it on its hub, after its own checks. The numbers are the acceptance
// criteria of the intent that redesigned the page. See README.md.
import path from "node:path";
import { check, focused, scrollsSideways, textOf, until, VIEWPORTS } from "./fixture.mjs";

const LOG = ".chat-log";
const PROMPT_TEXT = "Changes to tasks and intents are proposals that you confirm here.";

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
  await hub.noChats();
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
  if (phone) {
    await page.click("#rail-all");
    ui("AC3", (await until(async () => (await rows()).length === 9)) && (await until(async () => (await focused(page)) === "rail-title")), `${name}: "All chats" shows every chat`);
  } else {
    await page.click("#rail-close");
    ui("AC3", (await until(async () => (await focused(page)) === "chat-details")) && (await seen(page, ".chat-row")), `${name}: "Back to chat" shows the chats again`);
    await page.click("#rail-more");
  }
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
  await hub.noChats();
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

/** Types a message and sends it with Enter. */
async function say(page, text) {
  await page.click("#assistant-text");
  await page.keyboard.type(text);
  await page.keyboard.press("Enter");
}
const idle = (page) => until(() => page.$eval(LOG, (e) => e.ariaBusy === "false"));
const field = (page) => page.$eval("#assistant-text", (e) => e.value);
/** The visible button with this name in the last element that matches `root`. */
const button = (page, root, label) =>
  page.evaluateHandle((root, label) => [...([...document.querySelectorAll(root)].at(-1)?.querySelectorAll("button") ?? [])].find((b) => b.textContent.trim() === label), root, label).then((h) => h.asElement());

/** AC5: a new chat. */
async function welcome({ hub, page, name, shot }) {
  await hub.noChats();
  await hub.live();
  await hub.open(page, "/assistant");
  ui("AC5", (await has(page, LOG, PROMPT_TEXT)) && (await page.$$(".chat-prompt")).length === 4, `${name}: a new chat has four prompts and says what the Assistant cannot do`);
  await shot("new");
  const [first, , , last] = await page.$$(".chat-prompt");
  await first.click();
  ui("AC5", (await until(async () => (await focused(page)) === "assistant-text")) && (await field(page)) === "Which intents wait for me?", `${name}: a prompt fills the field and moves the focus there`);
  await page.keyboard.type(" Be short.");
  await last.click();
  ui("AC5", (await field(page)) === "Which intents wait for me? Be short.\nHow much disk space is free?", `${name}: what was typed stays`);
  ui("AC5", page.posts.length === 0, `${name}: nothing is sent`);
}

/** AC6, AC7: a long reply, its copy buttons, and a reply that failed. */
async function messages({ hub, page, name, shot }) {
  await hub.noChats();
  await hub.live();
  await hub.open(page, "/assistant");
  await say(page, "Write the report of this week");
  await has(page, LOG, "SELECT id FROM orders");
  await idle(page);
  const who = await page.$$eval(".msg", (all) => all.map((m) => `${m.querySelector("b").textContent} ${m.querySelector("time").textContent}`));
  ui("AC6", who.length === 2 && /^You \d\d:\d\d$/.test(who[0]) && /^Assistant \d\d:\d\d$/.test(who[1]), `${name}: each message has its sender and time (${who})`);
  const parts = await page.$eval(".msg .md", (md) => ["h2, h3, h4", "li", "a[href]", "table", "pre code"].filter((s) => !md.querySelector(s)));
  ui("AC6", parts.length === 0, `${name}: heading, list, link, table and code are drawn ${parts}`);
  const wide = await page.evaluate(() => [".md-table", ".md-copy pre"].map((s) => document.querySelector(s)).map((e) => e.scrollWidth > e.clientWidth && getComputedStyle(e).overflowX === "auto"));
  ui("AC6", wide.every(Boolean), `${name}: the wide table and the code scroll in themselves (${wide})`);
  ui("AC6", !(await scrollsSideways(page)) && (await page.$eval(LOG, (e) => e.scrollWidth <= e.clientWidth)), `${name}: the page and the conversation do not`);
  await shot("long");

  await hub.browser.defaultBrowserContext().overridePermissions(hub.origin, ["clipboard-read", "clipboard-sanitized-write"]);
  await page.bringToFront();
  const copied = () => page.evaluate(() => navigator.clipboard.readText());
  const press = async (label) => {
    // For 2 seconds a button says what came of the last press.
    const find = () => page.evaluateHandle((label) => [...document.querySelectorAll(".msg button")].find((b) => (b.ariaLabel || b.textContent).trim() === label), label);
    const b = await until(async () => (await find()).asElement());
    await b.click();
    return (said) => until(() => b.evaluate((b, said) => b.textContent.trim() === said, said), 1900);
  };
  for (const [label, want] of [["Copy reply", "| Intent | Stage |"], ["Copy code block 1", "cd api\nEXPORT_ROWS=10000 cargo test"], ["Copy code block 2", "SELECT id FROM orders;"]]) {
    const says = await press(label);
    const done = await says("Copied");
    const text = await copied();
    ui("AC7", done && text.includes(want) && (label === "Copy reply" ? text.startsWith("Three runs") : text.startsWith(want.slice(0, 6))), `${name}: "${label}" copies it and says "Copied"`);
  }
  ui("AC7", await until(async () => (await textOf(page, ".msg-tools button")) === "Copy reply", 4000), `${name}: and says what it is for again`);
  await page.evaluate(() => (navigator.clipboard.writeText = () => Promise.reject(new Error("refused"))));
  ui("AC7", (await (await press("Copy reply"))("Not copied")) && (await textOf(page, ".msg-tools")).includes("Select the text and copy it yourself."), `${name}: refused, it says "Not copied" and what to do`);
  await page.evaluate(() => Object.defineProperty(navigator, "clipboard", { value: undefined, configurable: true }));
  ui("AC7", await (await press("Copy code block 1"))("Not copied"), `${name}: also without a clipboard`);

  await say(page, "Fail after a word");
  ui("AC6", await has(page, ".msg-failed", "This reply failed.API Error: 529 overloaded"), `${name}: a failed reply says why`);
  ui("AC6", (await page.$$eval(".msg .md", (all) => all.at(-1).textContent)) === "I looked at the first run.", `${name}: apart from what it said`);
  await shot("failed");
}

/** AC10: what is sent shows at once, stays, and never shows twice. */
async function sending({ hub, page, name, shot }) {
  await hub.noChats();
  await hub.live();
  await hub.open(page, "/assistant");
  for (const [chat, text] of [["the first", "Think about the gate"], ["the next", "Think once more"]]) {
    hub.chatMayStart(false);
    const held = await page.hold("/messages", "POST");
    await page.evaluate((text) => {
      window.seen = { least: 9, most: 0, elsewhere: false, moments: 0 };
      window.watch?.disconnect();
      window.watch = new MutationObserver(() => {
        const n = [...document.querySelectorAll(".msg-me")].filter((m) => m.textContent.includes(text)).length;
        if (!n && !window.seen.most) return;
        window.seen.moments += 1;
        window.seen.least = Math.min(window.seen.least, n);
        window.seen.most = Math.max(window.seen.most, n);
        window.seen.elsewhere ||= document.querySelector(".chat").textContent.includes("another chat");
      });
      window.watch.observe(document.querySelector(".chat"), { childList: true, subtree: true, characterData: true });
    }, text);
    await say(page, text);
    const shows = () => page.evaluate((text) => {
      const all = [...document.querySelectorAll(".msg")].map((m) => m.textContent);
      const says = all.at(-1);
      return all.filter((t) => t.includes(text)).length === 1 && (says.includes("Sending…") || says.includes("Claude is working"));
    }, text);
    ui("AC10", await until(shows, 1000), `${name}, ${chat}: the message and that it is being sent show within a second`);
    let stays = true;
    for (const end = performance.now() + 3000; performance.now() < end; await new Promise((r) => setTimeout(r, 100))) stays &&= await shows();
    ui("AC10", stays && held.held.length === 1, `${name}, ${chat}: and stay for 3 seconds while the hub has nothing`);
    if (chat === "the first") await shot("sent");
    await held.release();
    ui("AC10", (await has(page, LOG, "Claude is working")) && (await shows()) && !!(await page.$("#assistant-stop")), `${name}, ${chat}: also while the hub waits for the first word, with Stop`);
    hub.chatMayStart(true);
    await until(async () => (await page.$$eval(".msg", (all) => all.at(-1).textContent)).includes("One gate waits"));
    await idle(page);
    const seen = await page.evaluate(() => (window.watch.disconnect(), window.seen));
    ui("AC10", seen.least === 1 && seen.most === 1 && !seen.elsewhere, `${name}, ${chat}: no moment without it, twice or as of another chat ${JSON.stringify(seen)}`);
  }
}

/** AC11, AC12: a reply while it is written: motion, and what a person who scrolled up sees. */
async function writing({ hub, page, name, phone, shot }) {
  await hub.noChats();
  const talk = Array.from({ length: 12 }, (_, i) => ({ role: i % 2 ? "assistant" : "person", text: `Line ${i + 1}. ${"The export is slow. ".repeat(12)}` }));
  const id = hub.chat("Why is the export slow?", { minutes: 5, messages: talk });
  await hub.live({ chat: id });
  await hub.open(page, "/assistant");
  await has(page, LOG, "Line 12.");
  const place = () => page.$eval(LOG, (e) => ({ top: e.scrollTop, left: e.scrollHeight - e.scrollTop - e.clientHeight }));
  ui("AC12", await until(async () => (await place()).left < 2), `${name}: a chat opens at its end`);
  const animations = () => page.evaluate(() => document.getAnimations().length);
  hub.chatMayEnd(false);
  await say(page, "Why is it blocked?");
  await has(page, LOG, "The build stopped");
  await has(page, LOG, "Claude is working");
  ui("AC12", (await until(async () => (await place()).left < 2)) && !(await page.$("#log-latest")), `${name}: the view follows new text at the end`);
  ui("AC7", !(await button(page, ".msg", "Copy reply")), `${name}: a reply in progress has no copy button`);
  // The machine may ask for reduced motion, as the macOS runner of CI does, so both preferences are set here.
  await page.emulateMediaFeatures([{ name: "prefers-reduced-motion", value: "no-preference" }]);
  ui("AC11", (await animations()) > 0, `${name}: the dots move`);
  await page.emulateMediaFeatures([{ name: "prefers-reduced-motion", value: "reduce" }]);
  ui("AC11", (await animations()) === 0, `${name}: with reduced motion nothing moves`);
  await page.emulateMediaFeatures([]);
  await shot("writing");

  await page.$eval(LOG, (e) => (e.scrollTop = 200));
  ui("AC12", (await until(() => page.$("#log-latest"))) && (await textOf(page, "#log-latest")) === "Newest message", `${name}: scrolled up, a button leads to the end`);
  const before = (await place()).top;
  hub.sql(`c.execute("INSERT INTO assistant_actions(hub,chat,state,at_ms,json) VALUES(?,?,'open',?,?)", (args[0], args[1], args[2], json.dumps({"action": {"kind": "run", "intent": "sample"}})))`, hub.dir, id, Date.now());
  ui("AC12", await until(async () => (await textOf(page, "#log-latest")) === "New proposal"), `${name}: it names a new proposal`);
  hub.chatMayEnd(true);
  await has(page, LOG, "10,000 rows");
  await idle(page);
  await new Promise((r) => setTimeout(r, 300));
  ui("AC12", (await place()).top === before && (await focused(page)) === "assistant-text", `${name}: neither text nor the proposal moves the view or the focus`);
  await shot("scrolled-up");
  await page.click("#log-latest");
  ui("AC12", (await until(async () => (await place()).left < 2)) && (await until(async () => !(await page.$("#log-latest")))), `${name}: the button leads to the end and goes away`);
  if (!phone) return;
  await page.click("#chat-list-open");
  await page.click("#rail-back");
  ui("AC12", await until(async () => (await place()).left < 2), `${name}: the end is still in view after a look at the chats`);
}

const CARD = "article.proposal";
const TASK = { kind: "create_task", title: "Export times out", type: "bug", repo_hints: ["api"], description: "Export stops after 30 s." };
/** What each card shows: its badge, its icon and its words. */
const cards = (page) =>
  page.$$eval(CARD, (all) => all.map((c) => ({ word: c.querySelector(".badge").textContent, icon: c.querySelector(".badge path").getAttribute("d"), frame: getComputedStyle(c).borderStyle, text: c.textContent, buttons: [...c.querySelectorAll("button")].map((b) => b.textContent), links: [...c.querySelectorAll("a")].map((a) => new URL(a.href).pathname) })));

/** AC15, AC16, AC17: what a proposal shows in each state, and that it acts once. */
async function proposals({ hub, page, name, shot }) {
  await hub.noChats();
  const long = `${"The export stops when a report is large. ".repeat(130).slice(0, 4990)} The end.`;
  const run = { kind: "run", intent: "rename-orders" };
  hub.chat("Make a task for it", {
    minutes: 1,
    messages: [{ role: "person", text: "Make a task for it" }],
    proposals: [
      { state: "done", action: TASK, result: "t-0021" },
      { state: "dismissed", action: { kind: "edit_task", task: "t-0019", title: "Export in the background" } },
      { state: "expired", action: { kind: "pause", intent: "page-the-invoices" } },
      { state: "failed", action: run, error: "the intent is already running" },
      { state: "claimed", action: { ...run, kind: "retry" } },
      { state: "open", action: { ...TASK, description: long } },
    ],
  });
  await hub.open(page, "/assistant");
  await until(async () => (await cards(page).catch(() => [])).length === 6);
  const all = await cards(page);
  ui("AC15", all.map((c) => c.word).join() === "Done,Dismissed,Expired,Not done,Result unknown,Waiting for you", `${name}: each state has its word`);
  ui("AC15", new Set(all.map((c) => c.icon)).size === 6, `${name}: and its icon`);
  const [done, , , failed, unknown, open] = all;
  ui("AC15", open.text.includes(long) && open.text.includes("Export times out"), `${name}: an open proposal shows every field in full`);
  ui("AC15", await page.$$eval(`${CARD} .proposal-fields`, (all) => { const box = all.at(-1).closest("article"); return box.scrollHeight <= box.clientHeight + 3 && all.at(-1).checkVisibility(); }), `${name}: and cuts nothing`);
  ui("AC15", all.slice(0, 5).every((c) => !c.buttons.length), `${name}: a decided one has no decision`);
  ui("AC15", unknown.links.join() === "/board/intent/rename-orders" && unknown.frame.includes("dashed") && unknown.text.includes("Look at the board before you ask again."), `${name}: an unknown result leads to its intent`);
  ui("AC15", done.links.join() === "/board/task/t-0021" && failed.text.includes("Not done: the intent is already running"), `${name}: the others keep their link and reason`);
  await shot("open-proposal");
  await page.$eval(LOG, (e) => (e.scrollTop = 0));
  await until(() => page.$("#log-latest"));
  await shot("decided");

  // ---- One confirmation, one task ----
  const tasks = () => JSON.parse(hub.cli(["task", "list", "--json"])).length;
  await hub.noChats();
  const chat = hub.chat("Make a task for it", { messages: [{ role: "person", text: "Make a task for it" }], proposals: [{ state: "open", action: TASK }] });
  await hub.open(page, "/assistant");
  await page.waitForSelector(CARD);
  const before = tasks();
  const id = await page.$eval(CARD, (c) => c.id.replace("proposal-", ""));
  const held = await page.hold(`/actions/${id}`, "POST");
  // The hub answers "claimed" while it runs an action.
  const claimed = await page.change("/api/assistant", (v) => ({ ...v, proposals: v.proposals.map((p) => ({ ...p, state: "claimed" })) }));
  const confirm = await button(page, CARD, "Confirm");
  await confirm.evaluate((b) => (b.click(), b.click()));
  ui("AC16", tasks() === before && (await has(page, CARD, "Working…")), `${name}: nothing happens before the hub has the confirmation`);
  ui("AC16", await page.$$eval(`${CARD} button`, (all) => all.length === 2 && all.every((b) => b.disabled)), `${name}: both buttons are off while it works`);
  // Another write reads the chat again, now with the state "claimed".
  await page.evaluate(() => document.querySelector("#memory-add").click());
  await page.waitForSelector("#memory-text");
  await page.type("#memory-text", "A fact.");
  await page.click('.modal button[type="submit"]');
  await until(async () => (await textOf(page, "#memory")).includes("A fact."));
  await page.evaluate(() => [...document.querySelectorAll("#memory button")].find((b) => b.textContent === "Remove").click());
  await has(page, "#memory", "Nothing saved.");
  await new Promise((r) => setTimeout(r, 300));
  const card = await textOf(page, CARD);
  ui("AC16", card.includes("Working…") && !card.includes("Result unknown") && card.includes(TASK.description), `${name}: a read that says "claimed" changes nothing (canned answer)`);
  claimed();
  await held.release();
  ui("AC16", await has(page, CARD, "Done. Confirmed by a person"), `${name}: then the card says that it is done`);
  ui("AC16", tasks() === before + 1 && held.held.length === 0 && page.posts.filter((p) => p.path.endsWith(`/actions/${id}`)).length === 1, `${name}: two presses make one task`);
  void chat;

  // ---- It expires while the page is open; the real wait, once ----
  if (name !== "desktop") return;
  await hub.noChats();
  const old = hub.chat("Make a task for it", { messages: [{ role: "person", text: "Make a task for it" }], proposals: [{ state: "open", action: TASK }] });
  await hub.open(page, "/assistant");
  await has(page, CARD, "Waiting for you");
  hub.sql("c.execute('UPDATE assistant_actions SET at_ms = at_ms - 960000 WHERE hub=? AND chat=?', (args[0], args[1]))", hub.dir, old);
  ui("AC17", await until(async () => (await textOf(page, CARD)).includes("Expired after 15 minutes"), 35000), `${name}: an idle page shows within 35 seconds that a proposal expired`);
}

/** AC15: a memory entry that waits for a person. */
async function memoryCard({ hub, page, name, shot }) {
  await hub.noChats();
  const chat = hub.chat("Remember this", { messages: [{ role: "person", text: "Remember this" }, { role: "assistant", text: "I can remember that." }], facts: [{ text: "Prefer small tasks." }] });
  await hub.live({ chat });
  await hub.open(page, "/assistant");
  ui("AC15", (await has(page, CARD, "Waiting for you")) && (await textOf(page, CARD)).includes("Prefer small tasks."), `${name}: a proposed memory entry looks like an open proposal`);
  await shot("memory-proposal");
  await (await button(page, CARD, "Do not")).click();
  ui("AC19", (await until(async () => !(await page.$(CARD)))) && (await focused(page)) === "assistant-text", `${name}: after the decision it is gone, and the focus is in the field`);
}

const UNKNOWN = "A proposal from this reply has an unknown result: it may have happened. Look at the board first. If it is still needed, write a new message.";
const CARRIED_OUT = "A proposal from this reply was already carried out, and trying again could do it twice. Write a new message instead.";
const OPEN = "Decide the open proposal first.";

/** AC8, AC9: "Try again" sends the same message once, and never when something could be done twice. */
async function tryAgain({ hub, page, name, shot }) {
  const can = () => until(() => page.$eval("#retry", (b) => !b.disabled).catch(() => false));
  /** Off, with this reason beside it and as its description. */
  const off = (why) => until(() => page.evaluate((why) => {
    const b = document.getElementById("retry");
    return !!b?.disabled && document.getElementById(b.getAttribute("aria-describedby"))?.textContent === why;
  }, why));
  const sent = () => page.posts.filter((p) => p.path.endsWith("/messages")).map((p) => p.body);
  const press = () => page.$eval("#retry", (b) => b.click());
  const settle = () => new Promise((r) => setTimeout(r, 400));
  const tasks = () => JSON.parse(hub.cli(["task", "list", "--json"])).length;
  const open = async () => {
    await hub.open(page, "/assistant");
    await until(() => page.evaluate(() => !!document.querySelector(".msg, .chat-prompt")));
  };
  const replies = () => page.$$eval(".msg:not(.msg-me)", (all) => all.length);
  const chatId = () => page.$eval('.chat-row[aria-current="true"]', (r) => r.id.replace("chat-", ""));

  // ---- A failed reply, then a stopped one ----
  await hub.noChats();
  await hub.live();
  hub.chatMayEnd(true);
  await open();
  await say(page, "Fail now");
  await idle(page);
  ui("AC8", await can(), `${name}: a failed reply can be asked for again`);
  await page.type("#assistant-text", "My draft");
  page.posts.length = 0;
  await press();
  ui("AC8", (await until(async () => (await replies()) === 2)) && (await idle(page)) && (await can()), `${name}: a new reply comes after it`);
  ui("AC8", JSON.stringify(sent()) === JSON.stringify([{ text: "Fail now", chat: await chatId() }]), `${name}: with one message of the same text in the same chat ${JSON.stringify(sent())}`);
  ui("AC8", (await field(page)) === "My draft" && (await focused(page)) === "assistant-text", `${name}: the draft stays, with the focus in the field`);
  ui("AC8", (await page.$$("#retry")).length === 1 && (await page.$$eval(".msg", (all) => !!all.at(-1).querySelector("#retry"))), `${name}: only the newest reply has the button`);

  let stop = await page.reply("POST", "/messages", 409, { error: "profile", message: 'profile "corp" has no key set' });
  await press();
  ui("AC8", (await has(page, "#assistant-problem", "Not sent")) && (await can()) && (await field(page)) === "My draft", `${name}: refused, it says so and the button stays (canned answer)`);
  stop();
  stop = await page.reply("GET", "/api/assistant", 500, { error: "hub_unavailable", message: "the hub does not answer" });
  page.posts.length = 0;
  await press();
  ui("AC9", (await has(page, "#assistant-problem", "Not updated")) && sent().length === 0, `${name}: nothing is sent when the page cannot look first (canned answer)`);
  stop();

  // ---- Another tab was faster ----
  const other = await hub.page(1440, 900);
  await hub.open(other, "/assistant");
  await until(() => other.$eval("#retry", (b) => !b.disabled).catch(() => false));
  await other.$eval("#retry", (b) => b.click());
  await until(async () => (await other.$$(".msg-me")).length === 3);
  await idle(other);
  await other.close();
  await page.bringToFront();
  await press();
  const shown = await until(async () => (await replies()) === 3);
  await settle();
  ui("AC9", shown && sent().length === 0, `${name}: a tab that is out of date sends nothing and shows what is new`);

  await hub.noChats();
  await hub.live();
  await open();
  hub.chatMayEnd(false);
  await say(page, "Why is it blocked?");
  await has(page, LOG, "The build stopped");
  await page.click("#assistant-stop");
  ui("AC8", (await has(page, LOG, "Stopped by you.")) && (await can()), `${name}: a stopped reply can be asked for again`);
  hub.chatMayEnd(true);
  page.posts.length = 0;
  await press();
  ui("AC8", (await has(page, LOG, "10,000 rows")) && JSON.stringify(sent()) === JSON.stringify([{ text: "Why is it blocked?", chat: await chatId() }]), `${name}: with the same message`);
  await idle(page);
  ui("AC8", !(await page.$("#retry")), `${name}: and the older reply has no button`);

  // ---- A stopped reply that proposed something ----
  const stopped = async () => {
    await hub.noChats();
    await hub.live();
    await open();
    hub.chatMayEnd(false);
    await say(page, "Make a task and explain it");
    await page.waitForSelector(CARD);
    await has(page, LOG, "I prepared it");
    await page.click("#assistant-stop");
    await has(page, LOG, "Stopped by you.");
    hub.chatMayEnd(true);
  };
  await stopped();
  ui("AC9", await off(OPEN), `${name}: off while its proposal is open`);
  await shot("stopped-open");
  page.posts.length = 0;
  await press();
  await settle();
  ui("AC9", sent().length === 0, `${name}: a press sends nothing`);
  await (await button(page, CARD, "Do not")).click();
  ui("AC9", await can(), `${name}: (a) on after "Do not"`);

  await stopped();
  const before = tasks();
  await off(OPEN);
  await (await button(page, CARD, "Confirm")).click();
  ui("AC9", (await has(page, CARD, "Done. Confirmed")) && (await off(CARRIED_OUT)), `${name}: (b) off after the task was made`);
  await shot("stopped-done");
  await open();
  ui("AC9", await off(CARRIED_OUT), `${name}: (b) also after a reload`);
  await press();
  await settle();
  ui("AC9", sent().length === 0 && tasks() === before + 1, `${name}: (b) a press sends nothing, and there is one task more`);

  // ---- The other states ----
  const ended = [{ role: "person", text: "Make a task" }, { role: "assistant", state: "interrupted", text: "I prepared" }];
  const seeded = async (more, messages = ended) => {
    await hub.noChats();
    await hub.live({ chat: hub.chat("Make a task", { messages, ...more }) });
    await open();
  };
  await seeded({ proposals: [{ state: "claimed", action: TASK }] });
  ui("AC9", await off(UNKNOWN), `${name}: (c) off when the result is unknown`);
  await shot("stopped-unknown");
  for (const state of ["expired", "failed"]) {
    await seeded({ proposals: [{ state, action: TASK, error: "already running" }] });
    ui("AC9", await can(), `${name}: (d) on when the proposal is "${state}"`);
  }
  const earlier = [{ role: "person", text: "First", minutes: 9 }, { role: "assistant", text: "Done.", minutes: 9 }];
  await seeded({ proposals: [{ state: "done", action: TASK, result: "t-0001", minutes: 8 }] }, [...earlier, ...ended]);
  ui("AC9", await can(), `${name}: on when only an earlier exchange was carried out`);
  await seeded({ proposals: [{ state: "open", action: TASK, minutes: 8 }] }, [...earlier, ...ended]);
  ui("AC9", await off(OPEN), `${name}: off while a proposal of an earlier exchange is open`);

  await seeded({ facts: [{ text: "Prefer small tasks." }] });
  ui("AC9", await off(OPEN), `${name}: off while a memory entry waits`);
  await (await button(page, CARD, "Do not")).click();
  ui("AC9", await can(), `${name}: on after it was refused`);
  await seeded({ facts: [{ text: "Prefer small tasks." }] });
  await off(OPEN);
  await (await button(page, CARD, "Save to memory")).click();
  ui("AC9", await off(CARRIED_OUT), `${name}: off after it was saved`);
}

const NOTICE = 'Messages, memory, images and what Claude reads on this machine go to the AI provider of profile "machine" as they are. This page hides the secrets that the hub knows; Terminal view does not.';

/** AC13, AC14, AC18: the message field, the height of the conversation, and where the text goes. */
async function messageField({ hub, page, name, phone, shot }) {
  await hub.noChats();
  await hub.live({ chat: hub.chat("What waits for me?", { messages: TWO }) });
  await hub.open(page, "/assistant");
  await has(page, LOG, "One gate waits");
  const share = await page.$eval(LOG, (e) => e.getBoundingClientRect().height / innerHeight);
  if (phone) ui("AC14", share >= 0.6, `${name}: the conversation has ${(100 * share).toFixed(1)}% of the window's height`);
  ui("AC18", (await textOf(page, "#assistant-notice")) === NOTICE, `${name}: the notice says what goes to the provider and what is masked`);
  const inView = () => page.$eval("#assistant-notice", (e) => { const r = e.getBoundingClientRect(); return e.checkVisibility() && r.height > 0 && r.bottom <= innerHeight; });
  ui("AC18", await inView(), `${name}: in view, with messages`);

  const box = (id) => page.$eval(id, (e) => { const { left, top, width, height } = e.getBoundingClientRect(); return [left, top, width, height]; });
  const size = () => page.$eval("#assistant-text", (e) => ({ height: e.getBoundingClientRect().height, scrolls: e.scrollHeight > e.clientHeight + 1, atEnd: e.scrollHeight - e.scrollTop - e.clientHeight < 20 }));
  const send = await box("#assistant-send");
  const empty = await size();
  await page.click("#assistant-text");
  await page.keyboard.down("Shift");
  for (let i = 1; i <= 30; i++) {
    await page.keyboard.type(`Line ${i}`);
    if (i < 30) await page.keyboard.press("Enter");
  }
  await page.keyboard.up("Shift");
  const full = await size();
  const most = phone ? 120 : 200;
  ui("AC13", !empty.scrolls && full.height > empty.height * 2 && full.height <= most + 0.5 && full.scrolls && full.atEnd, `${name}: the field grows from ${empty.height} to ${full.height} px, then scrolls with the cursor in view`);
  ui("AC18", await inView(), `${name}: the notice stays in view`);
  await shot("full-field");
  await page.$eval("#assistant-text", (e) => e.select());
  await page.keyboard.press("Backspace");
  ui("AC13", (await size()).height === empty.height, `${name}: and gets small again`);
  hub.chatMayStart(false);
  await say(page, "Think about it");
  await page.waitForSelector("#assistant-stop");
  const [stop, now] = [await box("#assistant-stop"), await box("#assistant-send")];
  ui("AC13", now.every((v, i) => Math.abs(v - send[i]) <= 1) && stop[0] + stop[2] <= now[0] && Math.abs(stop[1] - now[1]) <= 8, `${name}: Send stays where it was, with Stop beside it (${now.map(Math.round)}, ${stop.map(Math.round)})`);
  hub.chatMayStart(true);
  await has(page, LOG, "One gate waits for you.");
  await idle(page);
}

/** AC20: without the Assistant the chats and the memory can still be read, and a refusal shows. */
async function notAvailable({ hub, page, name, phone, shot }) {
  await hub.noChats();
  const old = hub.chat("What waits for me?", { minutes: 90, messages: TWO, old: true });
  hub.chat("Newer", { messages: [{ role: "person", text: "Newer" }], old: true });
  hub.sql("c.execute(\"INSERT INTO assistant_memory(hub,state,text,at_ms) VALUES(?,'saved','Release on Friday.',1)\", (args[0],))", hub.dir);
  const reason = "Terminal view is not available on this system.";
  const stop = await page.change("/api/assistant", (v) => ({ ...v, available: false, reason, lock: { reason: "not_available", message: reason, at_ms: null } }));
  await hub.open(page, "/assistant");
  ui("AC20", (await has(page, "#chat-notice", reason)) && (await page.$eval("#assistant-text", (e) => e.disabled)), `${name}: the reason stands above the field, which is off (canned answer)`);
  ui("AC20", (await page.$eval("#chat-new", (b) => b.disabled)) && !(await page.$(".chat-prompt")), `${name}: no new chat can be started`);
  if (phone) await page.click("#chat-list-open");
  await page.click(`#chat-${old}`);
  ui("AC20", await has(page, LOG, "One gate waits"), `${name}: an old chat opens`);
  const refused = await page.reply("POST", `/chats/${old}/delete`, 500, { error: "io", message: "permission denied" });
  await page.click("#chat-delete");
  await page.waitForSelector(".modal .btn-danger");
  await page.click(".modal .btn-danger");
  ui("AC20", (await has(page, "#assistant-problem", "Not deleted: ")) && (await seen(page, "#assistant-problem")), `${name}: "Not deleted" is in view (canned answer)`);
  await shot("not-available");
  refused();
  await page.click("#chat-details");
  ui("AC20", (await has(page, "#memory", "Release on Friday.")) && (await seen(page, "#memory")), `${name}: the memory can be read`);
  stop();
}

/** AC22: the actions of the page with the keyboard only. The focus is always visible, and every control has a name. */
async function keyboard({ hub, page, name, phone }) {
  await hub.noChats();
  const ids = nineChats(hub);
  hub.chatMayEnd(true);
  await hub.open(page, "/assistant");
  await has(page, LOG, "Answer 1.");
  const unseen = new Set();
  /** Tab until `selector` has the focus; every stop on the way has to show it. */
  const to = async (selector) => {
    for (let i = 0; i < 80; i++) {
      const at = await page.evaluate((selector) => {
        const e = document.activeElement;
        // The frame around the message field shows its focus.
        const shown = e.closest(".chat-box textarea") ? e.closest(".chat-box") : e;
        const style = getComputedStyle(shown);
        const box = e.getBoundingClientRect();
        const visible = (style.outlineStyle !== "none" || (shown !== e && style.boxShadow !== "none")) && box.width > 1 && box.top < innerHeight && box.bottom > 0;
        return { here: e.matches(selector), what: e.id || e.className || e.tagName, bad: e.closest("#view-assistant") && !visible };
      }, selector);
      if (at.bad) unseen.add(at.what);
      if (at.here) return;
      await page.keyboard.press("Tab");
    }
    throw new Error(`Tab does not reach ${selector}`);
  };
  const enter = async (selector) => {
    await to(selector);
    await page.keyboard.press("Enter");
  };
  const lands = (id) => until(async () => (await focused(page)) === id);
  const inLog = () => until(() => page.evaluate((log) => document.activeElement.matches(log), LOG));

  await enter(phone ? "#chat-list-open" : "#rail-more");
  await lands(phone ? "rail-title" : `chat-${ids[5]}`);
  await enter(`#chat-${ids[8]}`);
  ui("AC22", (await inLog()) && (await has(page, LOG, "Answer 9.")), `${name}: the keyboard opens the oldest chat`);
  await enter("#chat-details");
  await lands("rail-title");
  if (phone) {
    await enter("#rail-all");
    await lands("rail-title");
  } else {
    await enter("#rail-close");
    await lands("chat-details");
  }
  await enter(`#chat-${ids[0]}`);
  ui("AC22", (await inLog()) && (await has(page, LOG, "Answer 1.")), `${name}: and another one from Memory and resources`);
  await enter("#chat-new");
  ui("AC22", await lands("assistant-text"), `${name}: "New chat" leads to the field`);
  await page.keyboard.down("Shift");
  for (let i = 0; i < 20 && !(await page.evaluate(() => document.activeElement.matches(".chat-prompt"))); i++) await page.keyboard.press("Tab");
  await page.keyboard.up("Shift");
  await page.keyboard.press("Enter");
  ui("AC22", (await lands("assistant-text")) && (await field(page)) !== "", `${name}: so does a prompt`);

  await page.keyboard.type(" Write the report");
  await page.keyboard.press("Enter");
  await has(page, LOG, "SELECT id FROM orders");
  await idle(page);
  await page.keyboard.type("Write that report again");
  await page.keyboard.press("Enter");
  await until(async () => (await page.$$(".msg-tools")).length === 2);
  await idle(page);
  await page.focus(LOG);
  await page.keyboard.press("Home");
  await page.waitForSelector("#log-latest");
  // The browser moves there step by step; a step that is still to come would move the view away again.
  await until(() => page.$eval(LOG, (e) => e.scrollTop === 0));
  // Tab through the conversation ends at its end. From "Add images" the button is one step back.
  await page.focus("#assistant-add");
  await page.keyboard.down("Shift");
  await page.keyboard.press("Tab");
  await page.keyboard.up("Shift");
  await enter("#log-latest");
  ui("AC22", (await inLog()) && (await until(async () => !(await page.$("#log-latest")))), `${name}: "Newest message" goes to the end and into the conversation`);
  await page.evaluate(() => (navigator.clipboard.writeText = () => Promise.resolve()));
  await enter('[aria-label="Copy code block 1"]');
  ui("AC22", await has(page, ".md-copy", "Copied"), `${name}: a code block is copied`);
  await enter(".msg-tools button");
  ui("AC22", await has(page, ".msg-tools", "Copied"), `${name}: and a reply`);
  await to("#assistant-text");
  await page.keyboard.type("Fail now");
  await page.keyboard.press("Enter");
  await until(() => page.$eval("#retry", (b) => !b.disabled).catch(() => false));
  await page.focus(LOG);
  await enter("#retry");
  ui("AC22", (await lands("assistant-text")) && (await until(async () => (await page.$$(".msg-failed")).length === 2)), `${name}: "Try again" sends and leads to the field`);
  await idle(page);
  // The chat of a session that runs cannot be deleted.
  await hub.noTerminal();
  await until(() => page.$eval("#chat-delete", (b) => !b.disabled));
  await enter("#chat-delete");
  await until(() => page.$(".modal .btn-danger"));
  await to(".modal .btn-danger");
  await page.keyboard.press("Enter");
  ui("AC22", (await until(async () => !(await seen(page, ".msg")))) && (await lands("chat-notice")), `${name}: deleting a chat leads to the notice that says what to do`);
  ui("AC22", unseen.size === 0, `${name}: the focus was always visible ${[...unseen]}`);
  const nameless = await page.$$eval("#view-assistant :is(button, a[href], textarea, select, input)", (all) => all.filter((e) => !(e.ariaLabel || e.textContent.trim() || e.labels?.length)).map((e) => e.id || e.outerHTML.slice(0, 60)));
  ui("AC22", nameless.length === 0, `${name}: every control has a name ${nameless}`);
}

/** Runs all of it at both sizes and prints its own count. */
export async function assistantUi(hub, out) {
  hub.cli(["terminal", "on"]);
  for (const [name, width, height] of VIEWPORTS) {
    const page = await hub.page(width, height);
    // The pictures show no real machine.
    await page.change("/api/resources", (v) => ({ ...v, host: "hub-host" }));
    const shot = (what) => page.screenshot({ path: path.join(out, `assistant-ui-${name}-${what}.png`) });
    const run = { hub, page, name, phone: name === "narrow", shot };
    for (const part of [chatList, errorsInView, welcome, messages, sending, writing, proposals, memoryCard, tryAgain, messageField, notAvailable, keyboard]) await part(run);
    ui("AC21", !(await scrollsSideways(page)), `${name}: the page does not scroll sideways`);
    ui("AC21", page.problems.length === 0, `${name}: no script error or policy message ${page.problems.join("; ")}`);
    await page.close();
  }
  console.log(`assistant-ui: ${count.ok} ok, ${count.failed} failed`);
}

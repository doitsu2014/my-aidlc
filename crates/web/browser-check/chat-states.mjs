// Browser check: every state of the approved screens of Chat box view, on a hub with a real terminal, launcher and socket
// (AC3, AC5, AC12, AC32). Claude Code is fake-claude.py. A state that it cannot bring about has a canned answer, and its
// line says so. Usage: node chat-states.mjs <screenshot-dir>. See README.md.
import fs from "node:fs";
import path from "node:path";
import { check, focused, Hub, main, outDir, pick, picture, press, scrollsSideways, tabProblems, textOf, until } from "./fixture.mjs";

const out = outDir();
const SIZES = [[1280, 812], [375, 812]];
const LOG = ".chat-log";
const CHAT = "section.chat";
const MESSAGES = "/api/assistant/messages";

await main(async () => {
  const hub = new Hub();
  try {
    await hub.serve({ bin: hub.installed() });
    for (const [width, height] of SIZES) {
      const page = await hub.page(width, height);
      // The pictures show no real machine.
      await page.change("/api/resources", (v) => ({ ...v, host: "hub-host", gpus: [] }));
      const s = tools(hub, page, width);
      for (const part of [locked, session, prompts, proposals, notDelivered, ended, oldChat, canned]) await part(s);
      check("AC32", page.problems.length === 0, `${width}: no script error or policy message ${page.problems.join("; ")}`);
      await page.close();
    }
  } finally {
    await hub.close();
  }
});

function tools(hub, page, width) {
  const has = (selector, texts, limit = 12000) => until(async () => {
    const all = await textOf(page, selector);
    return [texts].flat().every((t) => all.includes(t));
  }, limit);
  /** The state shows all `texts`: one check and one picture. */
  const state = async (name, selector, texts, why = "", limit = 12000) => {
    const came = await has(selector, texts, limit);
    const sideways = await scrollsSideways(page);
    await new Promise((r) => setTimeout(r, 200));
    check("AC32", came && !sideways, `${width} ${name}${why}${came ? "" : ` shows "${(await textOf(page, CHAT)).slice(0, 700)}"`}${sideways ? " scrolls sideways" : ""}`);
    await page.screenshot({ path: path.join(out, `chat-${name}-${width}.png`) });
    const unreached = await tabProblems(page, CHAT);
    check("AC32", unreached.length === 0, `${width} ${name}: Tab reaches its actions, and the focus shows${unreached.length ? `: ${unreached.join("; ")}` : ""}`);
  };
  const say = async (text) => {
    await until(() => page.$eval("#assistant-text", (e) => !e.disabled));
    await page.click("#assistant-text");
    await page.keyboard.type(text);
    await page.keyboard.press("Enter");
  };
  const marks = (words) => has(".chat-session", words);
  const ready = () => marks("Claude Code: ready");
  const fresh = async (options) => {
    await hub.noChats();
    for (const name of ["go", "first", "trust", "warns", "nomod", "silent", "stuck", "auto"]) hub.chatHas(name, name === "go");
    const id = await hub.live(options);
    await hub.open(page, "/assistant");
    await ready();
    return id;
  };
  const field = () => page.$eval("#assistant-text", (e) => e.value);
  return { hub, page, width, has, state, say, marks, ready, fresh, field, button: (label) => press(page, CHAT, label) };
}

/** Nothing runs yet: the chat is locked, and says why. */
async function locked({ hub, page, state, button, width }) {
  hub.cli(["terminal", "off"]);
  await hub.noChats();
  await hub.open(page, "/assistant");
  await state("locked-off", CHAT, ["The chat is locked", "Terminal view is off.", "How to turn it on"]);
  hub.cli(["terminal", "on"]);
  await state("no-terminal", CHAT, ["No Claude Code session", "No terminal is open.", "Start Claude Code"]);
  await hub.api("/api/assistant/terminal/open", { cols: 100, rows: 30 });
  await state("locked-no-claude", CHAT, ["Claude Code does not run in a terminal.", "Start Claude Code"]);
  await new Promise((r) => setTimeout(r, 500));
  await hub.types("claude\r");
  await state("locked-by-hand", CHAT, ["This session cannot be shown here", "Claude Code was started by hand."]);
  await hub.types("\u0003");
  await hub.terminalIs("shell");
  hub.chatHas("trust", true);
  const starting = await hub.api("/api/assistant/terminal/claude", {});
  check("AC32", starting.status === 200, `${width}: Claude Code is being started ${starting.body.message ?? ""}`);
  await state("starting", CHAT, ["Claude Code is starting", "has not started a session yet", "Open Terminal view"]);
  await new Promise((r) => setTimeout(r, 1000));
  hub.chatHas("trust", false);
  await hub.types("y");
  await state("empty", CHAT, ["Claude Code: ready", "What should we do?", "Which intents wait for me?"]);
}

/** Messages, a message that waits, Stop, a message from the terminal, images. */
async function session({ hub, page, state, say, marks, ready, fresh, field, button, width, has }) {
  await fresh();
  hub.chatMayEnd(false);
  await say("Create a file hello.txt in ~/spike-test with one line of text.");
  await state("working", CHAT, ["Claude Code: working", "I will create the folder and then the file.", "mkdir -p ~/spike-test", "Claude is working"]);
  await say("Use Vietnamese text.");
  await state("queued", LOG, ["Use Vietnamese text.", "Waiting. Claude gets it when this reply is finished."]);
  await page.click("#assistant-stop");
  await state("interrupted", CHAT, ["Claude Code: ready", "Stopped by you.", "Try again", "Your waiting message was not sent."]);
  check("AC5", (await field()) === "Use Vietnamese text.", `${width}: the text of the message that waited is back in the field`);
  await page.$eval("#assistant-text", (e) => e.select());
  await page.keyboard.press("Backspace");
  hub.chatMayEnd(true);
  await button("Try again");
  await has(LOG, "exists and has one line.");
  await ready();
  await state("ready", CHAT, ["Claude Code: ready", "Done.", "Copy reply"]);
  await hub.types("Think: make it two lines\r");
  hub.chatMayStart(true);
  await state("terminal-message", LOG, ["make it two lines", "Typed in Terminal view"]);
  const before = await textOf(page, LOG);
  await page.reload({ waitUntil: "networkidle0" });
  check("AC2", await until(async () => (await textOf(page, LOG)) === before), `${width}: a reload keeps every message`);

  hub.chatHas("stuck", true);
  hub.chatMayEnd(false);
  await say("Create a file hello.txt once more.");
  await marks("Claude Code: working");
  await has(LOG, "mkdir -p ~/spike-test");
  await page.click("#assistant-stop");
  await state("stop-problem", LOG, ["Stop could not end a command. It may still be running. Check in Terminal view.", "Open Terminal view"]);
  hub.chatHas("stuck", false);
  hub.chatMayEnd(true);

  const file = path.join(hub.tmp, "page.png");
  fs.writeFileSync(file, picture(1));
  await ready();
  await pick(page, "#assistant-images", file);
  await page.waitForSelector(".chat-form .img-thumb img");
  await say("What is wrong on this page?");
  await state("image", LOG, ["What is wrong on this page?", "Claude opened the image.", "I see 1 image."]);

  await page.click("#chat-new");
  await state("switch", CHAT, ["Start a new chat?", "Claude Code ends this session", "Cancel"]);
  await button("Cancel");
  const old = (await hub.api("/api/assistant")).body.session;
  await page.click("#chat-new");
  await button("Start new chat");
  const moved = await until(async () => {
    const now = (await hub.api("/api/assistant")).body;
    return now.session !== old && !now.lock;
  });
  check("AC9", moved && (await has(LOG, "What should we do?")), `${width}: "Start new chat" starts another session`);
  if (width < 1000) await page.click("#chat-list-open");
  await page.click(`#chat-${old}`);
  await state("other-chat", CHAT, ["Claude Code runs another chat now.", "Continue this chat"]);
  await button("Continue this chat");
  await has("#chat-notice", "Continue this chat?");
  await button("Continue this chat");
  check("AC9", await until(async () => {
    const now = (await hub.api("/api/assistant")).body;
    return now.session === old && !now.lock;
  }), `${width}: and "Continue this chat" opens the first one again`);
  await ready();
  hub.sql(`c.execute("INSERT INTO assistant_memory(hub,state,text,at_ms) VALUES(?,'saved','Small tasks, one topic each.',1)", (args[0],))`, hub.dir);
  await hub.open(page, "/assistant");
  await ready();
  await page.click("#chat-details");
  await state("memory", "main", ["Small tasks, one topic each.", "Used from the next start of Claude Code.", "hub-host"]);
}

/** A permission prompt and questions: answered here, there, or only there. */
async function prompts({ hub, page, state, say, ready, fresh, button, width, has }) {
  await fresh();
  const card = '[id^="prompt-"]';
  await say("Delete the old logs in ~/app/logs, please.");
  await state("permission", CHAT, ["Claude Code: waiting for you", "Claude Code asks for permission", "It wants to use Bash", "find ~/app/logs", "description", "Delete the old logs", "Allow once", "Deny",
    "If it was already answered in Terminal view, the buttons here have no effect. To stop the command, press Stop."]);
  check("AC32", await until(async () => (await focused(page)).startsWith("prompt-")), `${width}: the card takes the focus`);
  // The command comes first: a long one scrolls with the keyboard.
  await page.keyboard.press("Tab");
  await page.keyboard.press("Tab");
  const first = await page.evaluate(() => document.activeElement.textContent.trim());
  check("AC32", first === "Allow once", `${width}: Tab goes on to "${first}"`);
  await page.keyboard.press("Enter");
  await state("permission-allowed", LOG, ["Allowed here", "12 files are deleted."]);
  await ready();
  await say("Delete the old logs again.");
  await has(card, "Waiting for you");
  await button("Deny");
  await state("permission-denied", LOG, ["Denied here", "I left the files as they are."]);
  await ready();
  await say("Delete the logs of last year.");
  await has(LOG, "Allow once");
  await hub.types("1\r");
  await state("permission-terminal", LOG, ["Answered in Terminal view", "12 files are deleted."]);
  await ready();
  await say("Ask me first.");
  await state("question", LOG, ["Claude Code asks a question", "How old may a log be?", "30 days", "90 days", "Send answer"]);
  const radio = await page.$$(`${LOG} input[type=radio]`);
  await radio[1].click();
  await button("Send answer");
  await state("question-answered", LOG, ["I will use: 90 days."]);
  await ready();
  await say("Plan it, please.");
  await state("plan", LOG, ["Answer in Terminal view", "Open Terminal view"]);
  await hub.types("1\r");
  check("AC32", await has(LOG, "I start with the first step."), `${width}: the plan is answered in the terminal`);
  await fresh();
  hub.chatHas("auto", true);
  await say("Create a file hello.txt.");
  await has(LOG, "exists and has one line.");
  await state("mode-changed", CHAT, ["Claude Code: ready", "Auto mode: acts without asking you"]);
  await fresh({ skip: true });
  await state("skip", CHAT, ["Claude Code: ready", "Permission prompts skipped"]);
}

async function proposals({ hub, state, say, ready, fresh, button }) {
  await fresh();
  await say("Make a task: the export times out.");
  await ready();
  await state("proposal", LOG, ["Create a task", "Waiting for you", "Nothing changes until you confirm.", "Confirm"]);
  await button("Confirm");
  await state("proposal-done", LOG, ["Done. Confirmed by a person, through the Assistant."]);
  await fresh();
  await say("Make a task: the export times out.");
  await ready();
  await button("Do not");
  await state("proposal-dismissed", LOG, ["Dismissed. Nothing changed."]);
}

/** What Claude Code did not take. */
async function notDelivered({ hub, page, state, say, fresh, field, has, width, button, ready }) {
  const id = await fresh();
  hub.chatMayEnd(false);
  await say("Create a file hello.txt.");
  await has(LOG, "mkdir -p");
  await hub.types("\u001b");
  await has(LOG, "Stopped by you.");
  await ready();
  await say("And what is in it?");
  await state("not-sent", CHAT, ["Not sent.", "Someone stopped Claude with Esc in Terminal view.", "Reopen this session"]);
  check("AC5", (await field()) === "And what is in it?", `${width}: the message is in the field again`);
  hub.chatMayEnd(true);
  await button("Reopen this session");
  await has("#chat-notice", "Continue this chat?").then((asks) => asks && button("Continue this chat"));
  check("AC5", await until(async () => {
    const now = (await hub.api("/api/assistant")).body;
    return now.session === id && !now.lock;
  }), `${width}: the session can be reopened from there`);
  await ready();
  await page.$eval("#assistant-text", (e) => e.select());
  await page.keyboard.press("Backspace");
  hub.chatHas("silent", true);
  await say("Is it there?");
  await state("not-confirmed", CHAT, ["Is it there?", "Claude Code did not say that it got this message.", "Your last message may not have arrived."], ": the hub waits 10 seconds for that", 20000);
  hub.chatHas("silent", false);
}

/** The session ends, and is opened again. */
async function ended({ hub, page, state, say, ready, fresh, has, button, width }) {
  const id = await fresh();
  await say("Create a file hello.txt.");
  await has(LOG, "exists and has one line.");
  await ready();
  await hub.types("/exit\r");
  await state("ended", CHAT, ["Claude Code: ended", "Claude Code ended at", "You can still read this chat.", "Reopen this session"]);
  hub.chatHas("trust", true);
  await button("Reopen this session");
  await state("reopening", CHAT, [`Reopening session ${id.slice(0, 8)}`]);
  await new Promise((r) => setTimeout(r, 1000));
  hub.chatHas("trust", false);
  await hub.types("y");
  await ready();
  check("AC3", (await has(LOG, "exists and has one line.")) && (await hub.api("/api/assistant")).body.session === id, `${width}: the same session goes on, with its messages`);
  await hub.types("/exit\r");
  await has("#chat-notice", "Claude Code ended");
  hub.chatHas("nomod", true);
  await button("Reopen this session");
  check("AC32", await until(async () => (await textOf(page, "#chat-notice")).includes("did not open within 20 seconds"), 40000), `${width}: after 20 seconds the page says that the session did not open`);
  await state("reopen-failed", CHAT, ["The session did not open within 20 seconds.", "Try again"]);
  hub.chatHas("nomod", false);
  await hub.noTerminal();
  await hub.live({ chat: id });
  await ready();
  const { port } = new URL(hub.origin);
  const gone = new Promise((r) => hub.server.once("exit", r));
  hub.server.kill("SIGKILL");
  await gone;
  await hub.serve({ port, bin: hub.installed() });
  await hub.open(page, "/assistant");
  await state("ended-restart", CHAT, ["The hub restarted at", "this ended the terminal", "Reopen this session"]);
}

/** A chat from before Terminal view. */
async function oldChat({ hub, page, state, width }) {
  await hub.noChats();
  const action = { kind: "create_task", title: "Add a build identifier to the API", type: "feature", description: "Return the running version without a login.", repo_hints: ["api"] };
  const id = hub.chat("Which intents wait for me?", { old: true, minutes: 1440 * 13, messages: [{ role: "person", text: "Which intents wait for me?" }, { role: "assistant", text: "Two: one waits for its Design gate, one for an answer." }], proposals: [{ state: "expired", action, minutes: 1440 * 12 }] });
  await hub.open(page, "/assistant");
  const list = async () => width < 1000 && (await page.click("#chat-list-open"));
  await list();
  await page.click(`#chat-${id}`);
  await state("old-chat", CHAT, ["Read-only", "Two: one waits", "Expired", "This chat is read-only.", "New chat"]);
  await list();
  await state("chats", "main", ["Read-only, from before 2.44.0"]);
}

/** The answer about a message is lost: "Not sent" would be a guess, and sending it again would run it twice. */
async function lostAnswers({ hub, page, state, say, fresh, ready, has, field, width }) {
  await fresh();
  const told = (text) => hub.chatCalls().filter((c) => c.text === text).length;
  const arrived = `Create a file hello.txt, please (${width}).`;
  const found = await page.lose("POST", MESSAGES);
  await say(arrived);
  await has(LOG, "exists and has one line.");
  await ready();
  const chat = await textOf(page, CHAT);
  check("AC5", told(arrived) === 1 && (await field()) === "" && !chat.includes("Not sent") && !chat.includes("not known whether"), `${width}: the answer is lost and the message arrived: it is in the chat, not in the field`);
  found();

  // The hub never got this one, but the page cannot know that.
  const lost = `Is it there (${width})?`;
  const broken = await page.reply("POST", MESSAGES, 502, { error: "bad_gateway" });
  await say(lost);
  await state("unknown", CHAT, ["It is not known whether your message was sent", "Look in the chat first"], " (canned answer)");
  const shown = await textOf(page, CHAT);
  check("AC5", (await field()) === lost && !shown.includes("Not sent") && told(lost) === 0, `${width}: a broken gateway: the text is in the field, and nothing says "Not sent"`);
  broken();

  // The hub takes it only after the page has looked.
  const late = await page.change("/api/assistant", (v) => ({ ...v, messages: v.messages.filter((m) => m.text !== lost) }));
  const gone = await page.lose("POST", MESSAGES);
  await page.click("#assistant-text");
  await page.keyboard.press("Enter");
  await has(CHAT, "It is not known whether your message was sent");
  gone();
  late();
  check("AC5", await until(async () => (await field()) === "" && (await textOf(page, LOG)).includes(lost)), `${width}: a message that shows up later leaves the field`);
  check("AC5", told(lost) === 1, `${width}: and Claude got it once`);
  await ready();

  // A message that came back does not count as the one that is sent again.
  const again = `And now (${width})?`;
  hub.chatMayEnd(false);
  await say("Create a file hello.txt.");
  await has(LOG, "mkdir -p");
  await say(again);
  await has(LOG, "Waiting. Claude gets it");
  await page.click("#assistant-stop");
  await until(async () => (await field()) === again);
  await ready();
  hub.chatMayEnd(true);
  const gateway = await page.reply("POST", MESSAGES, 502, { error: "bad_gateway" });
  await page.click("#assistant-text");
  await page.keyboard.press("Enter");
  check("AC5", (await has(CHAT, "It is not known whether your message was sent")) && (await field()) === again, `${width}: a message that came back is sent again, and its lost answer is said (canned answer)`);
  gateway();
}

/** What a hub with this fake cannot show: the answers are canned. */
async function canned({ hub, page, state, say, fresh, ready, has, field, width }) {
  const at = " (canned answer)";
  const held = await page.hold("/api/assistant");
  // Not `hub.open`, which waits for every answer.
  await page.goto("about:blank");
  await page.goto(`${hub.origin}/assistant${hub.fragment}`, { waitUntil: "load" });
  await state("loading", CHAT, ["Loading the chat"], at);
  held.stop();
  await held.release();
  const failing = await page.reply("GET", "/api/assistant", 500, { error: "hub_unavailable", message: "the hub does not answer" });
  await hub.open(page, "/assistant");
  await state("page-error", CHAT, ["The hub did not answer. Nothing was sent.", "Try again"], at);
  failing();
  await hub.noChats();
  for (const [name, reason, message, texts] of [
    ["locked-windows", "not_available", "Terminal view is not available on this system.", ["The chat is locked", "Terminal view is not available on this system."]],
    ["too-old", "claude_too_old", "This Claude Code is too old for the chat. Update it.", ["This Claude Code is too old", "Start Claude Code"]],
  ]) {
    const change = await page.change("/api/assistant", (v) => ({ ...v, chats: [], messages: [], lock: { reason, message, at_ms: null } }));
    await hub.open(page, "/assistant");
    await state(name, CHAT, texts, at);
    change();
  }
  const id = await fresh();
  await say("Create a file hello.txt.");
  await ready();
  const late = await page.change("/api/assistant", (v) => ({ ...v, messages: v.messages.map((m) => (m.role === "person" ? { ...m, late_stop: true, reason: { code: "late_stop", message: "Stop came too late for this message. Claude is answering it." } } : m)) }));
  await hub.open(page, "/assistant");
  await state("stop-late", LOG, ["Stop came too late for this message."], at);
  late();
  const text = "echo ⟨U+202E⟩ done";
  const marked = await page.change("/api/assistant", (v) => ({ ...v, busy: id, permission: { id: "p", tool: "Bash", text, folder: "~/.dtech-aidlc/assistant", marked: true, answerable: false, message: "This can no longer be answered here. Answer in Terminal view.", at_ms: Date.now() } }));
  await hub.open(page, "/assistant");
  await state("permission-late", LOG, ["invisible characters", "This can no longer be answered here.", "Open Terminal view"], at);
  marked();
  await lostAnswers({ hub, page, state, say, fresh, ready, has, field, width });
  const refused = await page.reply("POST", MESSAGES, 409, { error: "message_waits", message: "One message waits already." });
  await hub.open(page, "/assistant");
  await say("One more.");
  await state("refused", CHAT, ["One message waits already."], at);
  refused();
}

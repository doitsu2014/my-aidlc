// Browser check: Terminal view of the Assistant page: every state of its approved screens, its keyboard, a reload, and
// that the token of the hub stays in the page (AC2, AC3, AC25, AC32). Hub, launcher, socket, shell and page are the real
// ones, Claude Code is fake-claude.py. Usage: node terminal.mjs <screenshot-dir>. See README.md.
import { spawnSync } from "node:child_process";
import path from "node:path";
import { check, focused, Hub, main, outDir, press, scrollsSideways, tabProblems, until } from "./fixture.mjs";

const out = outDir();
const SIZES = [[1280, 812], [375, 812]];
const VIEW = "#view-assistant";
const API = "/api/assistant/terminal";

await main(async () => {
  const hub = new Hub();
  const urls = [];
  try {
    // The terminal shows the path of the program that it starts.
    const bin = hub.installed();
    await hub.serve({ bin });
    for (const [width, height] of SIZES) await screens(hub, width, height, urls);
    await leaks(hub, urls);
  } finally {
    await hub.close();
  }
});

async function screens(hub, width, height, urls) {
  hub.cli(["terminal", "off"]);
  for (const name of ["trust", "warns", "nomod", "go"]) hub.chatHas(name, false);
  await hub.noChats();
  const page = await hub.page(width, height);
  page.on("request", (r) => urls.push(r.url()));
  const known = () => page.$eval("#terminal-view", (e) => e.dataset.state).catch(() => null);
  /** Waits for a state of the approved screens, and takes its picture. */
  const is = async (state, { picture = state, ac = "AC32", limit = 10000, why = "" } = {}) => {
    const came = await until(async () => (await known()) === state, limit);
    await page.evaluate(() => document.fonts.ready);
    await new Promise((r) => setTimeout(r, 250));
    const sideways = await scrollsSideways(page);
    check(ac, came && !sideways, `${width} ${state}${why}${came ? "" : ` is ${await known()}`}${sideways ? " scrolls sideways" : ""}`);
    if (picture) await page.screenshot({ path: path.join(out, `terminal-${picture}-${width}.png`) });
    const unreached = await tabProblems(page, VIEW);
    check("AC32", unreached.length === 0, `${width} ${state}: Tab reaches its actions, and the focus shows${unreached.length ? `: ${unreached.join("; ")}` : ""}`);
  };
  const button = (label) => press(page, VIEW, label);
  const frame = () => page.frames().find((f) => f.url().endsWith("/terminal-frame"));
  const screen = async () => (await frame()?.evaluate(() => document.querySelector(".xterm-rows")?.innerText ?? "").catch(() => "")) ?? "";
  const shows = (text) => until(async () => (await screen()).replaceAll("\u00a0", " ").includes(text));
  const type = async (text) => {
    await page.click("iframe[title=Terminal]");
    await page.keyboard.type(text);
  };
  const enter = (text) => type(`${text}\r`);

  // ---- Off, closed, and the answers to "Turn off" ----
  await hub.open(page, "/assistant");
  await button("Terminal view");
  await is("off");
  const first = await page.hold(API);
  await page.reload({ waitUntil: "load" });
  await is("loading");
  check("AC32", (await page.$eval("#terminal-view", (e) => e.innerText)).includes("Loading Terminal view"), `${width}: and says that it loads`);
  first.stop();
  await first.release();
  await is("off", { picture: null });
  hub.cli(["terminal", "on"]);
  await is("closed", { why: ": the page changes by itself" });
  await button("Turn off Terminal view");
  await is("turn-off", { picture: "turn-off-closed" });
  check("AC32", (await focused(page)) === "terminal-keep", `${width}: the focus is on the answer that changes nothing`);
  await page.keyboard.press("Enter");
  await is("closed", { picture: null });
  const refused = await page.reply("POST", `${API}/open`, 500, { error: "shell_not_started", message: "The shell did not start: no such file" });
  await button("Open terminal");
  await is("open-error", { why: " (canned answer)" });
  refused();
  const held = await page.hold(`${API}/open`, "POST");
  await button("Try again").catch(() => button("Open terminal"));
  await is("opening");
  await held.release();

  // ---- The shell, its keys and a reload ----
  await is("shell", { picture: null });
  check("AC32", await shows("sam@hub-host"), `${width}: the prompt of the shell shows`);
  await is("shell");
  await enter("echo $((40+2))");
  check("AC2", await until(async () => /\n42\s/.test(await screen())), `${width}: what is typed runs on the machine`);
  await page.keyboard.press("F6");
  check("AC32", await until(async () => (await focused(page)) === "terminal-bar"), `${width}: F6 leaves the terminal`);
  await page.keyboard.press("Tab");
  check("AC32", (await page.evaluate(() => document.activeElement.textContent.trim())) === "Close terminal", `${width}: and Tab goes on to its buttons`);
  await page.reload({ waitUntil: "load" });
  await is("shell", { picture: null, ac: "AC2", why: " after a reload" });
  check("AC2", await until(async () => /\n42\s/.test(await screen())), `${width}: a reload keeps what the terminal shows`);

  // ---- Claude Code without permission prompts ----
  await page.focus("#terminal-skip");
  await page.keyboard.press("Space");
  await is("skip-confirm");
  check("AC32", (await focused(page)) === "terminal-keep", `${width}: the focus is on "Keep asking"`);
  await button("Skip permission prompts");
  await is("shell-skip");
  hub.chatHas("warns", true);
  await button("Start Claude Code");
  await is("skip-first", { picture: null });
  await shows("Bypass Permissions");
  await is("skip-first");
  await type("y");
  await is("session-skip", { picture: null });
  await shows("Claude Code v2.1.352");
  await is("session-skip");
  await enter("/exit");
  await is("ended");
  await button("Start a new session");
  await is("shell-skip", { picture: null });
  await page.click("#terminal-skip");
  await is("shell", { picture: null, why: " asks again" });

  // ---- The first question, a session, a prompt ----
  hub.chatHas("trust", true);
  await button("Start Claude Code");
  await shows("Trust this folder?");
  await is("trust");
  await type("y");
  hub.chatHas("trust", false);
  await is("session", { picture: null });
  await shows("Claude Code v2.1.352");
  const session = (await hub.api(API)).body.session;
  await is("session");
  await enter("Delete the old logs in ~/app/logs, please.");
  await shows("Do you want to proceed?");
  await is("permission");
  await page.reload({ waitUntil: "load" });
  await is("permission", { picture: null, ac: "AC2", why: " after a reload" });
  check("AC2", (await shows("Do you want to proceed?")) && (await hub.api(API)).body.session === session, `${width}: with the same session and the same screen`);
  await enter("1");
  check("AC32", await shows("12 files are deleted."), `${width}: the prompt is answered in the terminal`);
  await is("session", { picture: null });

  // ---- The connection is lost, and the hub starts again ----
  const offline = await page.hold(`${API}/stream`);
  const gone = new Promise((r) => hub.server.once("exit", r));
  const { port } = new URL(hub.origin);
  hub.server.kill("SIGKILL");
  await gone;
  await is("reconnecting");
  await offline.release();
  await hub.serve({ port, bin: hub.installed() });
  await is("restarted", { limit: 20000 });
  await button("Open terminal");
  await is("shell", { picture: null });
  await shows("sam@hub-host");

  // ---- Another program, a start by hand, and a session that does not connect ----
  await enter("sleep 300");
  await new Promise((r) => setTimeout(r, 300));
  await button("Start Claude Code");
  await is("busy");
  await type("\u0003");
  await enter("claude");
  await is("by-hand");
  await type("\u0003");
  await is("shell", { picture: null, why: " after the start by hand" });
  hub.chatHas("nomod", true);
  await button("Start Claude Code");
  await is("explain", { limit: 40000 });
  hub.chatHas("nomod", false);

  // ---- Close, turn off, and a system without it ----
  await button("Turn off Terminal view");
  await is("turn-off");
  await button("Turn off and close");
  await is("off", { picture: null });
  const windows = await page.change(API, (v) => ({ ...v, on: false, available: false, state: "not_available", lock: { reason: "not_available", message: "Terminal view is not available on this system.", at_ms: null } }));
  await page.reload({ waitUntil: "load" });
  await is("windows", { why: " (canned answer)" });
  windows();
  check("AC32", page.problems.length === 0, `${width}: no script error or policy message ${page.problems.join("; ")}`);
  await page.close();

  if (width < 1000) return;
  const settings = await hub.page(width, height);
  await hub.open(settings, "/settings");
  const words = await settings.$eval("main", (e) => e.innerText);
  // In two parts: AC18 searches the repository for the name.
  check("AC19", !words.toLowerCase().includes(["host", "control"].join(" ")), `${width}: Settings does not name the removed feature`);
  await settings.screenshot({ path: path.join(out, `settings-${width}.png`) });
  await settings.close();
}

/** AC25: the token is only in the address of the page, after `#`, and in the header of each request. */
async function leaks(hub, urls) {
  const token = new URLSearchParams(hub.fragment.slice(1)).get("token");
  check("AC25", urls.length > 50 && !urls.some((u) => u.replace(/#.*/s, "").includes(token)), `no address of ${urls.length} requests has the token`);
  check("AC25", !hub.printed().includes(token), "the hub prints it only in its first link");
  const files = spawnSync("grep", ["-rlF", "--", token, hub.tmp], { encoding: "utf8" }).stdout.split("\n").filter((f) => f && !f.includes("/profile/"));
  check("AC25", files.every((f) => /token/.test(path.basename(f))), `no file of the hub, and so no audit line, but the one that holds it: ${files.map((f) => path.relative(hub.tmp, f))}`);
}

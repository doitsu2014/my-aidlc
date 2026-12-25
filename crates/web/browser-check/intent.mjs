// Browser check: the intent page. What each decision really sends (AC9 to AC13, AC31), how the page keeps itself up to
// date (AC27, AC28), links, keys and focus (AC14, AC15, AC19), what must stay in view (AC26, AC29, AC30), the report,
// changes and screenshots, and the description limit.
// Usage: node intent.mjs <screenshot-dir>. See README.md. REAL_WAIT=1 waits the real 30 s between two refreshes.
import fs from "node:fs";
import path from "node:path";
import { check, clear, focused, Hub, main, outDir, press, reportText, scrollsSideways, textOf, until, VIEWPORTS, write, written } from "./fixture.mjs";

const out = outDir();
const REAL_WAIT = process.env.REAL_WAIT === "1";
const BOTH = ["api", "web"];
const DIALOG = '[aria-modal="true"]:not(#sidebar)';

await main(async () => {
  const hub = new Hub();
  fs.writeFileSync(path.join(hub.tmp, "gh.runlog"), "test\trun\tassertion failed: login()\n");
  try {
    await hub.serve();
    const page = await hub.page(1440, 900);
    await page.evaluateOnNewDocument((real) => {
      window.intervals = [];
      const set = window.setInterval;
      window.setInterval = (f, ms, ...rest) => {
        intervals.push(ms);
        return set.call(window, f, ms === 30000 && !real ? 1000 : ms, ...rest);
      };
    }, REAL_WAIT);
    const t = new Tester(hub, page);
    for (const part of [approve, override, reject, goBack, staleRevision, reloadToReview, refresh, changedWithDraft, stageChange, noRevision, pausedGate, runEnds, logPlace, session, warnings, header, links, keys, answers, extensionsAndFollowUp, reading, wipRequest, dialogs]) {
      await part(t);
    }
    check("AC16", page.problems.length === 0, `no script error or policy message ${page.problems.join("; ")}`);
  } finally {
    await hub.close();
  }
});

/** JSON with the keys sorted at every level, so two bodies with the same content are the same text. */
function canonical(body) {
  const sorted = (_, v) => (v && typeof v === "object" && !Array.isArray(v) ? Object.fromEntries(Object.entries(v).sort(([a], [b]) => (a < b ? -1 : 1))) : v);
  return JSON.stringify(body, sorted);
}

/** The page under test and the synthetic intents on it. */
function Tester(hub, page) {
  let n = 0;
  const wait = (what) => ({ repos: BOTH, reports: true, ready: true, policy: "human", ...what });
  const t = {
    hub,
    page,
    /** A Deploy gate with both PRs; `ci` is what the PR of api says. */
    deploy({ ci = "SUCCESS", runner = "awaiting_approval", ...rest } = {}) {
      const id = hub.intent(`Release number ${++n}`, "deploy", wait({ pushed: true, ...rest }));
      hub.pr("api", id, { conclusion: ci });
      hub.pr("web", id);
      hub.runner(id, { state: runner });
      return id;
    },
    /** A gate before Deploy: commits that are not pushed and no PR. */
    gate(stage, rest = {}) {
      const id = hub.intent(`Gate number ${++n}`, stage, wait({ repos: ["api"], ...rest }));
      hub.runner(id, { state: "awaiting_approval" });
      return id;
    },
    stage: (id) => hub.state(id).stage,
    async open(id, anchor) {
      await hub.open(page, `/board/intent/${id}`, anchor);
      if (!(await until(() => page.$("#status h2")))) throw new Error(`no page of ${id}`);
    },
    /** The revision on the page: the whole one, as it is sent. */
    revision: () => page.$eval("#binding .font-mono", (e) => e.title),
    posts: (id) => page.posts.map((p) => `${p.path.replace(`/api/intents/${id}`, "")} ${canonical(p.body)}`),
    async sent(id, route, body) {
      await until(() => page.posts.length && page.answered === page.posts.length);
      // A second request would follow at once.
      await new Promise((r) => setTimeout(r, 200));
      const want = `${route} ${canonical(body)}`;
      const got = t.posts(id);
      return [got.length === 1 && got[0] === want, `exactly one POST ${want}${got.length === 1 && got[0] === want ? "" : `, but ${got.join(", ") || "none"}`}`];
    },
    async nothingSent(id) {
      await new Promise((r) => setTimeout(r, 250));
      return t.posts(id).length === 0;
    },
    async draft(button, id, text) {
      await press(page, "#status", button);
      await write(page, id, text);
    },
    alert: (part) => until(() => page.$$eval("#status [role=alert]", (all, part) => all.some((a) => a.textContent.includes(part)), part)),
    disabled: (label) => page.$$eval("#status button", (all, l) => all.find((b) => b.textContent.startsWith(l))?.disabled, label),
    shot: (name) => page.screenshot({ path: path.join(out, `${name}.png`) }),
    blur: () => page.evaluate(() => document.activeElement?.blur()),
  };
  return t;
}

// ---- Decisions ----

async function approve(t) {
  for (const [stage, make] of [["deploy", () => t.deploy()], ["build", () => t.gate("build")]]) {
    for (const how of ["button", "A"]) {
      const id = make();
      await t.open(id);
      await t.draft("Reject…", "gate-reason", "A draft nobody sent");
      await press(t.page, "#status", "Cancel");
      check("AC19", await until(async () => (await focused(t.page)) === "act-reject"), `${stage} gate, ${how}: Cancel gives the focus back to its button`);
      const revision = await t.revision();
      const text = await textOf(t.page, "#status");
      check("AC9", (await textOf(t.page, "#act-approve")).startsWith("Approve ") && !text.includes("Approving overrides") && !text.includes("anyway"), `${stage} gate, ${how}: the button says Approve and nothing is overridden`);
      if (how === "A") {
        await t.blur();
        await t.page.keyboard.press("a");
      } else await t.page.click("#act-approve");
      check("AC9", ...(await t.sent(id, "/gate", { stage, decision: "approve", revision, reason: null })));
      check("AC9", t.hub.state(id).stages[stage].status === "approved", `${stage} gate, ${how}: state.json has the approval`);
    }
  }
}

async function override(t) {
  for (const [what, make] of [["failed CI", () => t.deploy({ ci: "FAILURE" })], ["a not-ready release", () => t.deploy({ decision: "not-ready" })]]) {
    const id = make();
    for (const how of ["A", "button"]) {
      await t.open(id);
      if (how === "A") await t.page.keyboard.press("a");
      else await press(t.page, "#status", "Approve anyway…");
      check("AC10", await until(async () => (await focused(t.page)) === "gate-reason"), `${what}, ${how}: the focus is in the reason`);
      check("AC10", (await textOf(t.page, "#status")).includes("Approving overrides"), `${what}, ${how}: the warning stays with the form`);
      await press(t.page, "#status", "Approve ");
      check("AC10", (await t.alert("A reason is required to approve")) && (await t.nothingSent(id)), `${what}, ${how}: an empty reason sends nothing`);
    }
    await t.shot(`override-${what.split(" ").at(-1).toLowerCase()}`);
    const revision = await t.revision();
    await write(t.page, "gate-reason", "Known problem");
    await press(t.page, "#status", "Approve ");
    check("AC10", ...(await t.sent(id, "/gate", { stage: "deploy", decision: "approve", revision, reason: "Known problem" })));
  }
}

async function reject(t) {
  const id = t.gate("test");
  await t.open(id);
  await t.page.keyboard.press("r");
  check("AC11", await until(async () => (await focused(t.page)) === "gate-reason"), "R opens the reject form with the focus in it");
  check("AC11", (await written(t.page, "gate-reason")) === "", "the key is not in the text");
  await press(t.page, "#status", "Reject");
  check("AC11", (await t.alert("A reason is required to reject")) && (await t.nothingSent(id)), "Reject without a reason sends nothing");
  const revision = await t.revision();
  await write(t.page, "gate-reason", "The login test is missing");
  await press(t.page, "#status", "Reject");
  check("AC11", ...(await t.sent(id, "/gate", { stage: "test", decision: "reject", revision, reason: "The login test is missing" })));
}

async function goBack(t) {
  let id = t.deploy({ ci: "FAILURE" });
  await t.open(id);
  let revision = await t.revision();
  await press(t.page, "#status", "Back to Build with the CI failure…");
  const filled = await until(async () => (await written(t.page, "back-reason"))?.includes("test (ubuntu)"));
  check("AC12", filled && (await t.page.$eval("#back-to", (s) => s.value)) === "build", "failed CI: the reason has the failure, and Build is chosen");
  await t.shot("back-to-build");
  await press(t.page, "#go-back", "Go back to Build");
  await until(() => t.page.posts.length);
  const reason = t.page.posts[0]?.body.reason ?? "";
  check("AC12", reason.includes("test (ubuntu)"), "failed CI: the failure is what is sent");
  check("AC12", ...(await t.sent(id, "/gate", { stage: "deploy", decision: "back", revision, to: "build", reason })));

  for (const [stage, to, make] of [["build", "design", () => t.gate("build")], ["deploy", "build", () => t.deploy()]]) {
    id = make();
    await t.open(id);
    revision = await t.revision();
    await t.draft("Go back…", "back-reason", "Split the change");
    await press(t.page, "#go-back", "Go back to");
    check("AC12", ...(await t.sent(id, "/gate", { stage, decision: "back", revision, to, reason: "Split the change" })));
    check("AC12", t.stage(id) === to, `${stage} gate: the intent is at ${to}`);
  }

  id = t.hub.intent("Session ended early", "build", { repos: ["api"], reports: true });
  t.hub.runner(id, { state: "blocked", reason: "session exited 0 without reporting or asking", log: "I stopped before the report.\n" });
  await t.open(id);
  await t.draft("Go back…", "back-reason", "Ask first");
  await t.page.select("#back-to", "plan");
  await press(t.page, "#go-back", "Go back to Plan");
  check("AC12", ...(await t.sent(id, "/back", { from: "build", to: "plan", reason: "Ask first" })));
}

/** The four decisions after the report changed on disk. */
async function staleRevision(t) {
  const sends = [
    ["Approve", () => t.gate("test"), "test", () => t.page.click("#act-approve")],
    ["Reject", () => t.gate("test"), "test", () => t.draft("Reject…", "gate-reason", "No").then(() => press(t.page, "#status", "Reject"))],
    ["Go back", () => t.gate("test"), "test", () => t.draft("Go back…", "back-reason", "No").then(() => press(t.page, "#go-back", "Go back to"))],
    ["Back to Build", () => t.deploy({ ci: "FAILURE" }), "deploy", async () => {
      await press(t.page, "#status", "Back to Build with the CI failure…");
      await until(async () => (await written(t.page, "back-reason"))?.includes("test (ubuntu)"));
      await press(t.page, "#go-back", "Go back to Build");
    }],
  ];
  for (const [what, make, stage, send] of sends) {
    const id = make();
    await t.open(id);
    t.hub.rereport(id, stage, reportText(stage, "Edited", { line: "Edited later." }), { report: false });
    const before = JSON.stringify(t.hub.state(id));
    const status = t.page.waitForResponse((r) => r.request().method() === "POST").then((r) => r.status());
    await send();
    check("AC13", (await status) === 409 && JSON.stringify(t.hub.state(id)) === before, `${what}: the hub answers 409 and nothing is recorded`);
    check("AC13", !!(await until(() => t.page.$("#stale"))) && (await textOf(t.page, "#stale")).includes("Reload to review"), `${what}: the page offers Reload to review`);
    if (what === "Approve") check("AC13", await t.disabled("Approve"), "Approve: the buttons are locked");
    await t.shot(`stale-${what.toLowerCase().replaceAll(" ", "-")}`);
  }
}

async function reloadToReview(t) {
  const again = async (id, word) => {
    t.hub.rereport(id, "test", reportText("test", "Next", { line: `${word} text.` }));
  };
  const shows = (word) => until(async () => (await textOf(t.page, "#report")).includes(`${word} text.`));
  let id = t.gate("test");
  await t.open(id);
  const old = await t.revision();
  await again(id, "Second");
  await t.page.click("#act-approve");
  await until(() => t.page.$("#stale"));
  // The first try cannot load the report: everything stays as it is.
  const hold = await t.page.hold("/artifacts/test");
  await hold.fail();
  await press(t.page, "#stale", "Reload to review");
  check("AC13", (await t.alert("Could not refresh")) && !!(await t.page.$("#stale")) && (await t.revision()) === old && !(await textOf(t.page, "#report")).includes("Second"), "a failed reload keeps the lock, the old text and the old revision");
  hold.stop();
  t.page.posts.length = t.page.answered = 0;
  await press(t.page, "#stale", "Reload to review");
  check("AC13", (await shows("Second")) && !(await t.page.$("#stale")), "Reload to review shows the new text and releases the buttons");
  check("AC13", (await focused(t.page)) === "report" && (await t.page.$eval("#report", (e) => e.scrollTop)) === 0, "the report has the focus, at its top");
  const revision = await t.revision();
  check("AC13", revision !== old && (await t.nothingSent(id)), "the new revision is bound, and the reload sent nothing");
  await t.page.click("#act-approve");
  check("AC13", ...(await t.sent(id, "/gate", { stage: "test", decision: "approve", revision, reason: null })));

  id = t.gate("test");
  await t.open(id);
  await t.draft("Reject…", "gate-reason", "Keep me");
  await again(id, "Third");
  await press(t.page, "#status", "Reject");
  await until(() => t.page.$("#stale"));
  t.page.posts.length = t.page.answered = 0;
  await press(t.page, "#stale", "Reload to review");
  check("AC13", (await shows("Third")) && (await written(t.page, "gate-reason")).trim() === "Keep me" && (await t.nothingSent(id)), "with a form open: the form and its text are still there, and nothing was sent");
  const next = await t.revision();
  await press(t.page, "#status", "Reject");
  check("AC13", ...(await t.sent(id, "/gate", { stage: "test", decision: "reject", revision: next, reason: "Keep me" })));
}

// ---- The page keeps itself up to date ----

async function refresh(t) {
  const id = t.deploy({ ci: "" });
  t.hub.rereport(id, "deploy", reportText("deploy", "Release", { line: "First text." }));
  await t.open(id);
  const loads = () => t.page.sent.filter((s) => s === `GET /api/intents/${id}`).length;
  const tick = async () => {
    const n = loads();
    return until(() => loads() > n, 35000);
  };
  check("AC27", await t.page.evaluate(() => intervals.includes(30000)), "pending CI: the page asks for a refresh every 30 s");
  check("AC27", await tick(), "Report tab, every form closed: the intent is read again");
  await t.page.click("#tab-changes");
  check("AC27", (await tick()) && (await t.page.$eval("#changes", (e) => !e.hidden)), "Changes tab: the intent is read again and the tab stays open");
  await t.page.click("#tab-report");

  // The text and the revision change together or not at all.
  const pair = () => t.page.evaluate(() => `${document.querySelector("#binding .font-mono").title} ${document.querySelector("#report .md").textContent.match(/(\w+) text\./)?.[1]}`);
  await until(async () => (await pair()).endsWith("First"));
  const old = await pair();
  await t.page.evaluate(() => {
    window.pairs = new Set();
    const read = () => pairs.add(`${document.querySelector("#binding .font-mono")?.title} ${document.querySelector("#report .md")?.textContent.match(/(\w+) text\./)?.[1]}`);
    // What a person can see: after each change, once the page is drawn.
    new MutationObserver(() => requestAnimationFrame(read)).observe(document.querySelector(".page"), { childList: true, subtree: true, characterData: true, attributes: true });
  });
  let hold = await t.page.hold("/artifacts/deploy");
  t.hub.rereport(id, "deploy", reportText("deploy", "Release", { line: "Second text." }));
  await until(() => hold.held.length, 35000);
  await new Promise((r) => setTimeout(r, 300));
  check("AC27", (await pair()) === old, "while the new report is on its way, the text and the revision are both the old ones");
  await hold.release();
  await until(async () => (await pair()).endsWith("Second"));
  const next = await pair();
  check("AC27", next.split(" ")[0] !== old.split(" ")[0] && next.endsWith("Second"), "after it arrived, both are new");
  const seen = await t.page.evaluate(() => [...pairs]);
  check("AC27", seen.every((p) => p === old || p === next), `the page never showed one of each (${seen.length} states)`);
  hold = await t.page.hold("/artifacts/deploy");
  await hold.fail();
  t.hub.rereport(id, "deploy", reportText("deploy", "Release", { line: "Third text." }));
  check("AC27", (await until(() => t.page.$("#not-refreshed"), 35000)) && (await pair()) === next, "a report that cannot be read: both stay, and an alert says so");
  hold.stop();
  await until(async () => (await pair()).endsWith("Third"), 35000);
  const third = (await pair()).split(" ")[0];
  t.hub.rereport(id, "deploy", reportText("deploy", "Release", { line: "Fourth text." }), { report: false });
  check("AC27", (await until(async () => (await pair()).endsWith("Fourth"), 35000)) && (await t.revision()) === third, "a file edited without a report shows its new text at the same revision");

  // A text pauses it, in the open form and after Cancel.
  await t.draft("Reject…", "gate-reason", "Not yet");
  const quiet = async () => {
    await new Promise((r) => setTimeout(r, 500));
    const n = loads();
    await new Promise((r) => setTimeout(r, REAL_WAIT ? 35000 : 2500));
    return loads() === n;
  };
  check("AC27", (await quiet()) && (await focused(t.page)) === "gate-reason" && (await written(t.page, "gate-reason")).trim() === "Not yet", "with a reason written nothing is read; the text and the focus stay");
  await press(t.page, "#status", "Cancel");
  check("AC27", (await quiet()) && (await textOf(t.page, "#refresh")).includes("Refresh paused"), "after Cancel it is still paused, and the page says so");
  await press(t.page, "#status", "Reject…");
  await until(() => t.page.$("#gate-reason"));
  await clear(t.page, "gate-reason");
  await press(t.page, "#status", "Cancel");
  await t.blur();
  t.hub.pr("api", id);
  // The hub keeps what GitHub said for a minute.
  check("AC27", await until(async () => (await textOf(t.page, "#status h2")) === "Needs approval", 100000), "when CI ends, the panel shows it without a click");
}

/** A new revision while a decision is being written. */
async function changedWithDraft(t) {
  for (const how of ["in the open form", "in a closed form", "typed while the answer was on its way"]) {
    const id = t.deploy({ ci: "FAILURE" });
    await t.open(id);
    const old = await t.revision();
    const late = how.startsWith("typed");
    if (!late) await t.draft("Approve anyway…", "gate-reason", "Known problem");
    if (how.includes("closed")) await press(t.page, "#status", "Cancel");
    t.hub.rereport(id, "deploy", reportText("deploy", "Release", { line: "New text." }));
    const hold = await t.page.hold("/artifacts/deploy");
    await press(t.page, "#status", "Reload CI");
    await until(() => hold.held.length);
    if (late) {
      await press(t.page, "#stage-tab-deploy", "deploy").catch(() => {});
    }
    if (late) {
      // Reload CI keeps the decision buttons locked; a draft from before is opened by its key only after it.
      await hold.release();
      await until(async () => !(await t.disabled("Approve anyway…")));
      await t.draft("Approve anyway…", "gate-reason", "Known ");
      t.hub.rereport(id, "deploy", reportText("deploy", "Release", { line: "Newer text." }));
      const second = await t.page.hold("/artifacts/deploy");
      await press(t.page, "#status", "Reload CI");
      await until(() => second.held.length);
      await write(t.page, "gate-reason", "");
      await t.page.keyboard.press("End");
      await t.page.keyboard.type("problem");
      await second.release();
    } else await hold.release();
    t.page.posts.length = t.page.answered = 0;
    const callout = await until(async () => (await textOf(t.page, "#stale")).includes("The artifact changed. Your text is kept."));
    check("AC13", callout && (await t.page.$$eval("#status button", (all) => all.filter((b) => /^(Approve|Reject|Back to Build)/.test(b.textContent)).every((b) => b.disabled))), `a draft ${how}: the page says that the artifact changed, and nothing can be sent`);
    await t.blur();
    await t.page.keyboard.press("a");
    await t.page.keyboard.press("r");
    check("AC13", await t.nothingSent(id), `a draft ${how}: A and R send nothing`);
    await t.shot(`changed-${how.split(" ").slice(-2).join("-")}`);
    await press(t.page, "#stale", "Review new revision");
    const revision = await t.revision();
    check("AC13", revision !== old && (await textOf(t.page, "#report")).includes(late ? "Newer text." : "New text.") && (await t.nothingSent(id)), `a draft ${how}: Review new revision shows the new report and sends nothing`);
    if (how.includes("closed")) await press(t.page, "#status", "Approve anyway…");
    check("AC13", (await until(async () => (await written(t.page, "gate-reason"))?.trim() === "Known problem")), `a draft ${how}: the text is still there`);
    await press(t.page, "#status", "Approve ");
    check("AC13", ...(await t.sent(id, "/gate", { stage: "deploy", decision: "approve", revision, reason: "Known problem" })));
  }
}

async function stageChange(t) {
  const id = t.deploy();
  await t.open(id);
  await t.draft("Go back…", "back-reason", "About Deploy");
  await t.page.select("#back-to", "plan");
  t.hub.cli(["back", id, "test", "--note", "From the terminal"]);
  await press(t.page, "#status", "Reload CI");
  const gone = await until(async () => !(await t.page.$("#go-back")) && (await textOf(t.page, "#status .stage")) === "test");
  check("AC13", gone, "the intent moved on: the form for the old stage is closed");
  await press(t.page, "#status", "Go back…").catch(async () => {
    await t.page.click("#intent-more");
    await press(t.page, "[role=menu]", "Go back…");
  });
  await until(() => t.page.$("#back-reason"));
  check("AC13", !(await written(t.page, "back-reason"))?.includes("About Deploy") && (await t.page.$eval("#back-to", (s) => s.value)) === "build", "its text is gone, and Back to starts at the stage before");
}

async function noRevision(t) {
  const id = t.gate("test");
  const stop = await t.page.change(`/api/intents/${id}`, (s) => ({ ...s, stages: s.stages.map((r) => (r.stage === "test" ? { ...r, revision: null } : r)) }));
  const stopReport = await t.page.change("/artifacts/test", (a) => ({ ...a, revision: null }));
  await t.open(id);
  const all = await t.page.$$eval("#status button", (bs) => bs.filter((b) => /^(Approve|Add a note|Go back|Reject)/.test(b.textContent)).map((b) => b.disabled));
  await t.page.keyboard.press("a");
  await t.page.keyboard.press("r");
  check("AC12", all.length === 4 && all.every(Boolean) && (await t.nothingSent(id)), "a waiting decision without a revision (canned answer): no button and no key sends");
  check("AC12", (await textOf(t.page, "#status")).includes("No reported revision yet."), "and the page says why (canned answer)");
  stop();
  stopReport();
}

/** AC31: AC9 to AC13 on a gate whose intent is paused. */
async function pausedGate(t) {
  const paused = (what = {}) => t.deploy({ runner: "paused", ...what });
  let id = paused();
  await t.open(id);
  const lead = await t.page.$$eval("#status .btn-primary", (b) => b.map((x) => x.textContent));
  check("AC31", lead.join() === "Resume", `paused at a gate: Resume is the only primary button (${lead})`);
  check("AC31", (await Promise.all(["#act-approve", "#act-back", "#act-reject"].map((s) => t.page.$eval(s, (b) => b.checkVisibility() && !b.disabled)))).every(Boolean), "Approve, Go back… and Reject… are visible");
  await t.shot("paused-gate");
  let revision = await t.revision();
  await t.page.keyboard.press("a");
  check("AC31", ...(await t.sent(id, "/gate", { stage: "deploy", decision: "approve", revision, reason: null })));
  id = paused({ decision: "not-ready" });
  await t.open(id);
  await t.page.keyboard.press("a");
  check("AC31", (await until(async () => (await focused(t.page)) === "gate-reason")) && (await t.nothingSent(id)), "with a risk A opens the reason and sends nothing");
  await press(t.page, "#status", "Cancel");
  await t.blur();
  await t.page.keyboard.press("r");
  await until(() => t.page.$("#gate-reason"));
  revision = await t.revision();
  await write(t.page, "gate-reason", "No");
  await press(t.page, "#status", "Reject");
  check("AC31", ...(await t.sent(id, "/gate", { stage: "deploy", decision: "reject", revision, reason: "No" })));
  id = paused();
  await t.open(id);
  revision = await t.revision();
  await t.draft("Go back…", "back-reason", "Again");
  await press(t.page, "#go-back", "Go back to Build");
  check("AC31", ...(await t.sent(id, "/gate", { stage: "deploy", decision: "back", revision, to: "build", reason: "Again" })));
  id = paused();
  await t.open(id);
  t.hub.rereport(id, "deploy", reportText("deploy", "Edited", { line: "Edited." }), { report: false });
  await t.page.click("#act-approve");
  check("AC31", !!(await until(() => t.page.$("#stale"))) && t.hub.state(id).stages.deploy.status === "ready", "a changed report is refused");
}

async function runEnds(t) {
  const id = t.hub.intent("Build is running", "build", { repos: ["api"], reports: true });
  t.hub.runner(id, { state: "running", log: "Reading plan.md\n" });
  await t.open(id);
  check("AC28", (await textOf(t.page, "#status h2")) === "Running" && (await t.page.$eval("#tab-log", (b) => b.ariaSelected)) === "true", "a running session opens on its log");
  await t.page.click("#tab-report");
  await t.page.click('main [aria-haspopup="menu"]');
  t.hub.runner(id, { state: "blocked", reason: "session exited 0 without reporting or asking", log: "Reading plan.md\nI stopped.\n" });
  check("AC28", await until(async () => (await textOf(t.page, "#status h2")) === "Blocked", 5000), "the run stops while Report is open: the status says so within 5 s");
  check("AC28", (await t.page.$eval("#tab-report", (b) => b.ariaSelected)) === "true", "the tab stays");
  check("AC28", (await t.page.$eval('main [aria-haspopup="menu"]', (b) => b.ariaExpanded)) === "true", "an open menu stays open: the page is not built again");
}

/** The log stays where its reader is while its run stops; only another run starts at the end again. */
async function logPlace(t) {
  const { hub, page } = t;
  const lines = (word) => Array.from({ length: 400 }, (_, i) => `${word} line ${i + 1}\n`).join("");
  const run = { started_at: Date.now() - 60000, spawns: 1 };
  const stopped = { ...run, state: "blocked", reason: "session exited 0 without reporting or asking", log: `${lines("First")}The last line.\n` };
  const pane = () => page.evaluate(() => {
    const [log, text] = [document.querySelector("#live-log"), document.querySelector("#live-log pre")];
    return {
      top: Math.round(text.scrollTop),
      atEnd: text.scrollHeight - text.scrollTop - text.clientHeight < 8,
      long: text.scrollHeight > 4 * text.clientHeight,
      follow: [...log.querySelectorAll("button")].find((b) => b.textContent === "Follow").ariaPressed === "true",
      title: log.querySelector(".term-bar span").textContent,
      text: text.textContent,
    };
  });
  const shows = (part) => until(async () => (await pane()).text.includes(part), 5000);
  const reads = (id) => page.sent.filter((s) => s === `GET /api/intents/${id}/log`).length;
  const running = async (title) => {
    const id = hub.intent(title, "build", { repos: ["api"], reports: true });
    hub.runner(id, { ...run, state: "running", log: lines("First") });
    await t.open(id);
    if (!(await shows("First line 1\n")) || !(await until(async () => (await pane()).atEnd))) throw new Error("the running log is not there");
    return id;
  };

  const id = await running("Read the log while it runs");
  await page.$eval("#live-log pre", (e) => (e.scrollTop = 600));
  await until(async () => !(await pane()).follow);
  hub.runner(id, stopped);
  const last = await shows("The last line.");
  await until(async () => (await textOf(page, "#status h2")) === "Blocked", 5000);
  let now = await pane();
  check("AC28", now.top === 600 && !now.follow, `the run stops while its log is read: the place stays and Follow stays off (${now.top} px, Follow ${now.follow})`);
  check("AC28", last && now.title === "Last run log", `the last line is there, and the title says that the run is over (${now.title})`);
  await t.shot("log-place-kept");
  // The last read may still be on its way.
  await new Promise((r) => setTimeout(r, 500));
  const before = reads(id);
  await new Promise((r) => setTimeout(r, 3500));
  check("AC28", reads(id) === before, `a stopped run's log is not read any more (${reads(id) - before} more)`);

  await press(page, "#status", "Retry");
  await until(async () => (await textOf(page, "#status h2")) !== "Blocked");
  hub.runner(id, { state: "running", started_at: Date.now(), spawns: 2, log: lines("Second") });
  await shows("Second line 1\n");
  await until(async () => (await pane()).atEnd, 3000);
  now = await pane();
  check("AC28", now.long && now.atEnd && now.follow && now.title === "Live" && !now.text.includes("First"), `another run opens at its end and follows (${now.top} px, Follow ${now.follow}, ${now.title})`);

  const followed = await running("Follow the log to its end");
  hub.runner(followed, stopped);
  await shows("The last line.");
  await until(async () => (await pane()).title === "Last run log", 5000);
  await until(async () => (await pane()).atEnd, 3000);
  now = await pane();
  check("AC28", now.text.endsWith("The last line.\n") && now.atEnd && now.follow, "the run stops while its end is followed: the end stays in view");
}

// ---- What must be in view ----

async function warnings(t) {
  const warning = "web: 2 uncommitted files. Approving is refused until they are committed or removed.";
  const files = { web: ["notes.txt", "draft.txt"] };
  const make = { build: () => t.gate("build", { repos: BOTH, files }), test: () => t.gate("test", { repos: BOTH, files }), deploy: () => t.deploy({ files }) };
  const shown = () => t.page.evaluate((w) => {
    const p = [...document.querySelectorAll("#status p")].find((e) => e.textContent === w);
    const r = p?.getBoundingClientRect();
    return !!r && r.height > 0 && r.top >= 0 && r.bottom <= innerHeight;
  }, warning);
  for (const [stage, intent] of Object.entries(make)) {
    await t.open(intent());
    check("AC26", await shown(), `${stage} gate: the uncommitted files are in the first screen`);
    await press(t.page, "#status", "Reject…");
    await until(() => t.page.$("#gate-reason"));
    check("AC26", await shown(), `${stage} gate: also with a form open`);
  }
  await t.shot("uncommitted-form-open");
  for (const stage of ["plan", "design"]) {
    await t.open(t.gate(stage, { repos: BOTH, files }));
    check("AC26", !(await textOf(t.page, "#status")).includes("uncommitted"), `${stage} gate: no warning`);
  }
}

/** The hub session on the Run log tab, from a row as the runner stores it. */
async function session(t) {
  const id = t.hub.intent("Watch a session", "build", { repos: ["api"], reports: true });
  await t.open(id);
  await t.page.click("#tab-log");
  const panel = () => textOf(t.page, "#session");
  check("SC-AC8", await until(async () => (await panel()).includes("/context")), "no hub session: the panel says so and names the terminal commands");
  check("SC-AC8", await t.page.$eval("#compact", (b) => b.disabled), "no hub session: Compact is off");
  await t.shot("session-none");
  t.hub.runner(id, { state: "running", log: "Working\n" });
  const main = { id: "main", name: "Main session", state: "waiting", tokens: 48000, window: 1000000, percent: 5 };
  const builder = { id: "a1", name: "dtech-aidlc-builder", tokens: 131000, window: 1000000, percent: 13, compactions: 1 };
  t.hub.session(id, [main, builder]);
  await t.open(id);
  await t.page.click("#tab-log");
  const shown = await until(async () => ["131K of 1M (13%)", "48K of 1M (5%)", "waiting", "11111111-2222"].every(((text) => (x) => text.includes(x))(await panel())));
  check("SC-AC2", shown, `both agents are listed (${await panel()})`);
  check("SC-AC1", (await textOf(t.page, "#session-line")).includes("131K of 1M"), "the status panel has one line about the context");
  await t.shot("session-running");
  const enabled = () => t.page.$eval("#compact", (b) => !b.disabled);
  check("SC-AC4", await enabled(), "Compact can be pressed while the builder has 131K");
  await t.page.click("#compact");
  check("SC-AC2", await until(async () => (await panel()).includes("Requested.") && !(await enabled())), "Compact: requested, and off until it ended");
  await t.shot("session-requested");
  const done = { state: "done", at: Date.now(), compacted: [{ name: builder.name, before: 131000, after: 24000 }] };
  t.hub.session(id, [main, { ...builder, tokens: 24000, percent: 2, compactions: 2 }], { request: done });
  check("SC-AC2", await until(async () => (await panel()).includes("went from 131K to 24K tokens")), "done: the agent with its numbers");
  check("SC-AC4", (await panel()).includes("under 40,000 tokens") && !(await enabled()), "too small: off, with the reason");
  await t.shot("session-done-too-small");
  t.hub.session(id, [main, builder], { request: { state: "failed", at: Date.now(), reason: "Nothing was compacted within 10 minutes." } });
  check("SC-AC4", await until(async () => (await panel()).includes("within 10 minutes. The stage was not affected") && await enabled()), "failed: the reason, and it can be asked again");
  await t.shot("session-failed");
  t.hub.session(id, [main, { ...builder, tokens: null, percent: null, window: null }]);
  check("SC-AC1", await until(async () => (await panel()).includes("unknown")), "a poll shows the new numbers; an unknown one reads unknown");
  await t.page.setViewport({ width: 375, height: 812 });
  check("SC-AC1", !(await scrollsSideways(t.page)), "at 375 px nothing scrolls sideways");
  // The sidebar becomes the phone's drawer, which slides out.
  const drawerIsOut = () => t.page.$eval("#sidebar", (s) => s.getBoundingClientRect().right <= 0);
  check("SC-AC1", await until(drawerIsOut), "at 375 px the closed drawer does not cover the panel");
  await t.page.$eval("#compact", (b) => b.scrollIntoView({ block: "center" }));
  await t.shot("session-running-narrow");
  await t.page.setViewport({ width: 1440, height: 900 });
}

async function header(t) {
  const id = t.deploy();
  const file = path.join(t.hub.dirOf(id), "state.json");
  const st = t.hub.state(id);
  st.stages.test.note = "Delegated reviewer: the evidence checks out.";
  fs.writeFileSync(file, JSON.stringify(st));
  t.hub.runner(id, { state: "awaiting_approval", ai: { deploy: { profile: "machine", model: "claude-opus-5-6", model_source: "mapped", agent: "dtech-aidlc-loop-manager", stage_agent: { agent: "dtech-aidlc-releaser", model: "claude-sonnet-5-6", model_source: "mapped" } } } });
  await t.open(id);
  const head = await textOf(t.page, "main header:not(#pagebar)");
  check("AC30", head.includes("Repos") && head.includes("api") && head.includes("web") && !head.includes("machine"), `the header names the frozen repos (${head})`);
  await t.page.click("#tab-log");
  const log = await textOf(t.page, "#log");
  check("AC30", ["AI profile", "machine", "Session model (loop-manager)", "claude-opus-5-6", "Subagent model (releaser)", "claude-sonnet-5-6"].every((x) => log.includes(x)), "Run log has the profile and both models");
  await t.page.click("#stage-tab-test");
  check("AC30", await until(async () => (await textOf(t.page, "#decision-note")).includes("the evidence checks out")), "a decision note is under the report header");
  const task = t.hub.task("Sort the orders", { hints: ["web"] });
  await t.open(t.hub.intent("Sort them by date", "plan", { task }));
  const early = await textOf(t.page, "main header:not(#pagebar)");
  check("AC30", early.includes("Repo hints") && early.includes("web") && early.includes(task), `before Design the header has the hints and the task (${early})`);
}

async function links(t) {
  const visible = (id) => until(() => t.page.evaluate((id) => {
    const e = document.getElementById(id);
    const r = e?.getBoundingClientRect();
    return !!r && e.checkVisibility() && r.height > 0 && r.top < innerHeight && r.bottom > 0;
  }, id), 5000);
  const gate = t.gate("test");
  const blocked = t.hub.intent("Stopped early", "build", { repos: ["api"], reports: true });
  t.hub.runner(blocked, { state: "blocked", reason: "session exited 0 without reporting or asking", log: "I stopped.\n" });
  for (const [id, at] of [["decision", gate], ["status", gate], ["report", gate], ["changes", gate], ["wip", gate], ["go-back", gate], ["answer", blocked], ["live-log", blocked]]) {
    await t.open(at, id);
    check("AC14", await visible(id), `#${id} opens what holds it`);
  }
}

async function keys(t) {
  const id = t.gate("test");
  await t.open(id);
  await t.draft("Add a note…", "gate-reason", "arn");
  check("AC15", (await t.nothingSent(id)) && (await written(t.page, "gate-reason")).trim() === "arn", "A and R in a field are text");
  await t.blur();
  await t.page.keyboard.press("a");
  check("AC15", await t.nothingSent(id), "with a form open A sends nothing");
  await t.page.keyboard.press("r");
  check("AC15", await until(() => t.page.$$eval("#status .btn-danger", (b) => b.length === 1 && b[0].textContent === "Reject")), "with a form open R opens the reject form");
  await t.page.focus("#status .btn-ghost");
  await t.page.keyboard.press("Escape");
  check("AC19", await until(async () => !(await t.page.$("#gate-reason")) && (await focused(t.page)) === "act-reject"), "Escape closes a form, and the focus goes back to its button");

  await t.page.focus("#intent-more");
  await t.page.keyboard.press("Enter");
  const item = () => t.page.evaluate(() => document.activeElement.getAttribute("role") === "menuitem" && document.activeElement.textContent);
  check("AC19", !!(await until(item)), "the menu opens with its first item focused");
  const first = await item();
  await t.page.keyboard.press("ArrowDown");
  check("AC19", (await item()) && (await item()) !== first, "arrows move in the menu");
  await t.page.keyboard.press("Escape");
  check("AC19", (await focused(t.page)) === "intent-more", "Escape closes the menu and gives the focus back");
  await t.page.keyboard.press("Enter");
  await until(item);
  await t.page.keyboard.press("End");
  await t.page.keyboard.press("Enter");
  check("AC19", !!(await until(() => t.page.$(DIALOG))), "the last item opens the Commit, PR or close dialog");
  await t.page.keyboard.press("a");
  await t.blur();
  await t.page.keyboard.press("a");
  await t.page.keyboard.press("r");
  check("AC15", (await t.nothingSent(id)) && !(await t.page.$("#gate-reason")), "with a dialog open A and R do nothing");
  await t.shot("wip-dialog");
  await t.page.keyboard.press("Escape");
  check("AC19", await until(async () => !(await t.page.$(DIALOG)) && (await focused(t.page)) === "intent-more"), "Escape closes the dialog and gives the focus back");

  await t.page.focus("#tab-report");
  await t.page.keyboard.press("ArrowRight");
  check("AC19", (await focused(t.page)) === "tab-changes" && (await t.page.$eval("#changes", (e) => !e.hidden)), "arrows move between the tabs and open them");
  await t.page.keyboard.press("End");
  check("AC19", (await focused(t.page)) === "tab-telemetry", "End goes to the last tab");
  await t.page.keyboard.down("Control");
  await t.page.keyboard.press("k");
  await t.page.keyboard.up("Control");
  check("AC15", !!(await until(() => t.page.$("#palette-input"))), "Ctrl+K opens the palette");
  await t.page.keyboard.press("Escape");
}

/** An intent whose session asks one question, opened. */
async function ask(t, title = "Pick the database") {
  const id = t.hub.intent(title, "build", { repos: ["api"], reports: true });
  t.hub.ask(id, "The list can be stored in one of two databases.", [{ id: "db", text: "Which database?", options: ["PostgreSQL", "SQLite"], multi: false, other: true }]);
  t.hub.runner(id, { state: "needs_input", reason: "questions" });
  await t.open(id);
  return id;
}

async function answers(t) {
  const id = await ask(t);
  await press(t.page, "#status", "Send answers and continue");
  check("AC8", (await t.alert("Answer every question first.")) && (await t.nothingSent(id)), "an unanswered question sends nothing");
  await t.page.click("#answer input[type=radio]");
  await press(t.page, "#status", "Add a note…");
  await write(t.page, "answer-note", "Only for now");
  check("AC8", await t.page.$eval("#answer input[type=radio]", (r) => r.checked), "the answer is kept when the note opens");
  await t.shot("answers");
  const answers = { db: { choices: ["PostgreSQL"], text: "" } };
  await press(t.page, "#answer", "Send answers and continue");
  check("AC8", ...(await t.sent(id, "/answer", { answers, note: "Only for now" })));

  for (const reopened of [false, true]) {
    const id = await ask(t, reopened ? "Pick with a reopened note" : "Pick with a cancelled note");
    await t.page.click("#answer input[type=radio]");
    await t.draft("Add a note…", "answer-note", "Kept in the form");
    await press(t.page, "#status", "Cancel");
    await until(async () => !(await t.page.$("#answer-note")));
    if (reopened) {
      await press(t.page, "#status", "Add a note…");
      check("AC8", await until(async () => (await written(t.page, "answer-note"))?.trim() === "Kept in the form"), "a cancelled note is there again when the form reopens");
    }
    await press(t.page, "#answer", "Send answers and continue");
    const [ok, text] = await t.sent(id, "/answer", reopened ? { answers, note: "Kept in the form" } : { answers });
    check("AC8", ok, `${reopened ? "a reopened note is sent" : "a cancelled note is not sent"}: ${text}`);
  }
}

/** Closing the Commit, PR or close dialog does not stop its request, nor lose what it brings. */
async function wipRequest(t) {
  const { page } = t;
  const id = t.gate("test");
  const accept = (d) => d.accept();
  page.on("dialog", accept);
  await t.open(id);
  const show = async () => {
    await page.click("#intent-more");
    await press(page, "[role=menu]", "Commit, PR or close…");
    await until(() => page.$("#wip"));
  };
  const hide = async () => {
    await press(page, DIALOG, "Cancel");
    await until(async () => !(await page.$("#wip")));
  };
  const disabled = () => page.$$eval("#wip button", (all) => all.length === 4 && all.every((b) => b.disabled));
  const outcome = () => page.$eval("#wip", (w) => ["alert", "status"].map((r) => w.querySelector(`[role=${r}]`).textContent).join(""));
  const answered = (n) => until(() => page.answered === n);

  const commit = await page.hold("/commit", "POST");
  await show();
  await press(page, DIALOG, "Commit & push");
  await until(() => commit.held.length === 1);
  await hide();
  await show();
  check("AC8", await disabled(), "the dialog reopened during its request has its four actions disabled");
  await page.$$eval("#wip button", (all) => all.forEach((b) => b.click()));
  await new Promise((r) => setTimeout(r, 200));
  check("AC8", t.posts(id).length === 1, "the reopened dialog sends no second request");
  await hide();
  await commit.fail();
  await answered(1);
  await show();
  check("AC8", (await until(async () => (await outcome()) !== "")) && !(await disabled()), `the error that came while the dialog was closed is there: ${await outcome()}`);
  await t.shot("commit-failed-while-closed");
  await hide();
  await show();
  check("AC8", (await outcome()) === "", "an error that was seen is gone the next time");
  commit.stop();

  const second = await page.hold("/commit", "POST");
  await press(page, DIALOG, "Commit & push");
  await until(() => second.held.length === 1);
  await hide();
  await second.release();
  await answered(2);
  await show();
  check("AC8", await until(async () => (await outcome()).startsWith("api")), `the result that came while the dialog was closed is there: ${await outcome()}`);
  page.off("dialog", accept);
}

async function extensionsAndFollowUp(t) {
  const task = t.hub.task("Export the orders");
  const merged = (title, end, more = {}) => {
    const id = t.hub.intent(title, end, { repos: ["api"], reports: true, pushed: true, task, ...more });
    t.hub.pr("api", id, { state: "MERGED", conclusion: "FAILURE" });
    return id;
  };
  const closed = merged("Export them as CSV", "closed");
  await t.open(closed);
  const primary = () => t.page.$$eval("#status .btn-primary", (b) => b.map((x) => x.textContent).join());
  const start = await t.page.$eval("#act-follow-up", (b) => ({ shown: b.checkVisibility(), primary: b.classList.contains("btn-primary") })).catch(() => null);
  check("AC29", start?.shown && !start.primary && (await textOf(t.page, "#follow-up")).includes("Merged while CI fails: api #12"), "closed with a failing merge: the follow-up is offered and is not primary");
  await t.shot("follow-up-closed");
  const shipped = merged("Export them as PDF", "maintain");
  t.hub.runner(shipped, { state: "awaiting_approval" });
  t.hub.extension("templates", "maintain", " \n");
  await t.open(shipped);
  check("AC29", (await primary()) === "Start follow-up intent", `merged with failing CI: Start follow-up intent leads (${await primary()})`);
  const error = await t.page.$$eval("#status [role=alert]", (all) => all.map((a) => a.textContent).find((x) => x.startsWith("Extensions: ")));
  check("AC29", !!error, `the extension error is an alert in the status panel (${error})`);
  await t.shot("extension-error");
  await t.page.click("#act-follow-up");
  check("AC8", await until(async () => /Started fix-ci|Started /.test(await textOf(t.page, "#status"))), "the started follow-up is linked");
  fs.rmSync(path.join(t.hub.aidlc, "templates/maintain.md"));
}

// ---- Reading ----

async function reading(t) {
  const { hub, page } = t;
  const id = t.deploy({ ci: "FAILURE" });
  const maker = await hub.browser.newPage();
  await maker.setViewport({ width: 800, height: 450 });
  await maker.setContent('<body style="font:32px sans-serif;background:#eef;display:grid;place-items:center;height:100vh;margin:0">Sample sign-in screen</body>');
  const proof = path.join(hub.dirOf(id), "proof/test");
  fs.mkdirSync(proof, { recursive: true });
  await maker.screenshot({ path: path.join(proof, "sign-in.png") });
  await maker.close();
  fs.appendFileSync(path.join(hub.dirOf(id), "test-report.md"), "\nUI tested: yes\n");

  const commit = "#changes details details > summary";
  const file = "#changes details details details > summary";
  const diff = () => until(() => page.$$eval("#changes pre.diff", (all) => all.some((p) => p.checkVisibility() && p.textContent.includes("+// Release"))), 5000);
  await t.open(id);
  await page.click("#tab-changes");
  await until(() => page.$(commit));
  await page.click(commit);
  await page.click(file);
  check("AC8", await diff(), "Changes, by mouse: a file shows its diff");
  await t.shot("changes");
  await t.open(id);
  await page.click("#tab-changes");
  await until(() => page.$(commit));
  await page.focus(commit);
  for (const key of ["Enter", "Tab", "Enter"]) await page.keyboard.press(key);
  check("AC8", await diff(), "Changes, by keyboard: Enter, Tab, Enter shows the diff");

  await page.click("#stage-tab-design");
  check("AC8", await until(async () => (await textOf(page, "#report")).includes("spec.md")), "the Design card opens spec.md");
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("ArrowRight");
  check("AC19", (await until(async () => (await textOf(page, "#report")).includes("test-report.md"))) && (await focused(page)) === "stage-tab-test", "two steps right open test-report.md, and the focus follows");
  const picture = () => until(() => page.$eval("#report img", (i) => i.complete && i.naturalWidth === 800).catch(() => false), 8000);
  check("AC8", await picture(), "the Test report shows the screenshot");
  await page.$eval("#report", (e) => e.scrollTo(0, e.scrollHeight));
  await t.shot("report-test-picture");
  const shown = (sel) => page.$eval(sel, (e) => (e.innerText.includes("**") ? "source" : e.querySelector("strong") ? "preview" : "neither"));
  check("AC8", (await shown("#report")) === "preview", "a report opens in Preview");
  await press(page, "#report", "Source");
  check("AC8", (await shown("#report")) === "source", "Source shows the raw text");
  await press(page, "#report", "Preview");
  check("AC8", (await shown("#report")) === "preview", "and back");

  const old = hub.intent("Answered before", "build", { repos: ["api"], reports: true });
  fs.writeFileSync(path.join(hub.dirOf(old), "answers.md"), "# Answers from a person\n\n## build · 2026-01-01 10:00\n\n- **Which database?** PostgreSQL\n");
  hub.runner(old, { state: "queued" });
  await t.open(old, "answer");
  await until(() => page.$eval("#answer", (e) => e.open && e.checkVisibility()).catch(() => false));
  check("AC14", (await shown("#answer")) === "preview", "#answer without a question opens the earlier answers in History");

  await t.open(id);
  hub.pr("api", id);
  await press(page, "#status", "Reload CI");
  check("AC8", await until(async () => (await textOf(page, "#status h2")) === "Needs approval"), "Reload CI reads GitHub again");
  check("AC8", /Checked \d{4}-/.test(await textOf(page, "#status")), "the page says when the CI was read");

  // The picture and the commits do not need the worktrees.
  for (const name of BOTH) hub.git(hub.base(name), "worktree", "remove", "--force", hub.worktree(id, name));
  await hub.stop();
  await hub.serve();
  await t.open(id);
  await page.click("#stage-tab-test");
  check("AC8", await picture(), "after a restart without the worktrees the screenshot still shows");
  await page.click("#tab-changes");
  check("AC8", await until(async () => (await page.$$("#changes details")).length > 2), "and so do the changes");
  for (const [size, width, height] of VIEWPORTS) {
    await page.setViewport({ width, height });
    check("AC17", !(await scrollsSideways(page)), `${size}: no sideways scroll`);
  }
  await page.setViewport({ width: 1440, height: 900 });
}

/** The description limit of a task, and the four actions of the Commit, PR or close dialog. */
async function dialogs(t) {
  const { hub, page } = t;
  await hub.open(page, "/board");
  const before = hub.cli(["task", "list", "--json"]);
  await press(page, "main", "+ New task");
  await until(() => page.$(`${DIALOG} [data-dtech-editor]:not([hidden])`));
  await page.type(`${DIALOG} input[maxlength="200"]`, "Too long");
  await page.evaluate((d) => document.querySelector(`${d} [data-dtech-editor]`).shadowRoot.querySelector(".cm-content").focus(), DIALOG);
  await page.keyboard.sendCharacter(`${"x".repeat(99)}\n`.repeat(655) + "x".repeat(37));
  const text = () => textOf(page, DIALOG);
  check("AC8", await until(async () => /65,?537 chars/.test(await text())), "New task: the editor holds 65,537 characters");
  await press(page, DIALOG, "Create task");
  check("AC8", await until(async () => (await text()).includes("the limit is 65,536 bytes")), "New task: the form names the limit");
  check("AC8", /65,?537 chars/.test(await text()) && hub.cli(["task", "list", "--json"]) === before, "New task: the form stays open with its text, and no task was created");

  const id = t.gate("test");
  const asked = [];
  page.on("dialog", (d) => {
    asked.push(d.message());
    return d.dismiss();
  });
  await t.open(id);
  await page.click("#intent-more");
  await press(page, "[role=menu]", "Commit, PR or close…");
  for (const label of ["Commit & push", "Open draft PR", "Ship WIP & close", "Close intent"]) await press(page, DIALOG, label);
  check("AC8", asked.length === 2 && (await textOf(page, "#wip")).includes("Write why you close it first."), "closing needs a reason first");
  await page.type("#wip input[maxlength='2000']", "Not needed");
  for (const label of ["Ship WIP & close", "Close intent"]) await press(page, DIALOG, label);
  check("AC8", asked.length === 4 && asked[3].includes("This cannot be undone") && (await t.nothingSent(id)), "each of the four actions asks first, and Cancel sends nothing");
}

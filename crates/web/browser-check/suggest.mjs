// Browser check: the title suggestion in the Add intent form (AC32, AC33, AC36, AC37). One case waits the real 30 s
// limit. Usage: node suggest.mjs <screenshot-dir>. See README.md.
import path from "node:path";
import { check, focused, Hub, main, outDir, scrollsSideways, textOf, until, VIEWPORTS } from "./fixture.mjs";

const out = outDir();
const TASK = "Clean up the orders page";
const AI = "Hide cancelled orders and page the list";
const TITLE = "#intent-title";

await main(async () => {
  const hub = new Hub();
  try {
    hub.cli(["task", "new", TASK, "--description", "The orders page loads slowly. Hide cancelled orders."]);
    await hub.serve();
    for (const [name, width, height] of VIEWPORTS) {
      const page = await hub.page(width, height);
      const suggested = () => page.sent.filter((s) => s.endsWith("/suggest-title")).length;
      const typed = () => page.$eval(TITLE, (e) => e.value);
      const offer = async () => (await page.$("#suggest-offer .offer")) && page.$eval("#suggest-offer .offer", (e) => e.innerText.replace(/\s+/g, " "));
      const shot = (what) => page.screenshot({ path: path.join(out, `suggest-${name}-${what}.png`) });
      const openForm = async () => {
        await hub.open(page, "/board/task/t-0001");
        // The button comes with the task's data.
        const add = await page.waitForSelector("::-p-xpath(//button[contains(., 'Add intent')])");
        await add.click();
        await page.waitForSelector(TITLE);
      };
      const submit = () => page.$$eval('[role="dialog"] button[type="submit"]', ([b]) => b.click());

      // ---- Nothing by itself ----
      hub.claude("title");
      const calls = hub.claudeCalls();
      await openForm();
      await page.type(TITLE, "My own title");
      check("AC32", suggested() === 0 && hub.claudeCalls() === calls, `${name}: opening the form and typing ask nothing`);
      check("AC32", (await textOf(page, "#suggest-privacy")).includes("AI provider"), `${name}: the form says what is sent`);

      // ---- One click, one call ----
      hub.claude("slow");
      await page.click("#suggest-title");
      await until(async () => (await textOf(page, "#suggest-offer")).includes("Asking the AI"));
      check("AC33", await page.$eval("#suggest-title", (b) => b.disabled), `${name}: no second click while it asks`);
      await shot("1-asking");
      await until(offer);
      check("AC33", hub.claudeCalls() === calls + 1 && suggested() === 1, `${name}: one click is one call`);
      check("AC33", (await offer()).startsWith(AI) && (await offer()).includes("Suggested by AI (profile machine)"), `${name}: the AI title is offered with its source`);
      check("AC33", (await typed()) === "My own title", `${name}: the typed text is the same`);
      check("AC33", !(await scrollsSideways(page)), `${name}: the page does not scroll sideways`);
      await shot("2-ai-title");
      await page.click("#use-title");
      check("AC33", (await typed()) === AI && (await focused(page)) === "intent-title", `${name}: Use this title fills the field`);
      await page.keyboard.press("End");
      await page.keyboard.type(", edited");
      await submit();
      check("AC33", await until(async () => (await textOf(page, "main")).includes(`${AI}, edited`)), `${name}: the edited title is added`);

      // ---- The task text instead ----
      const cases = [["fail", "the AI call failed (API Error: 401 authentication_error)"], ["junk", "the AI's answer was not a usable title"]];
      // The real limit, once.
      if (name === "desktop") cases.push(["hang", "the AI did not answer within 30 seconds"]);
      for (const [mode, reason] of cases) {
        hub.claude(mode);
        await openForm();
        const start = performance.now();
        await page.click("#suggest-title");
        await until(offer, 45000);
        const text = await offer();
        check("AC36", text.startsWith(TASK) && text.includes(`Taken from the task text: ${reason}`), `${name}: ${mode}: ${text} (${Math.round((performance.now() - start) / 1000)} s)`);
        if (mode === "fail") await shot("3-task-title");
      }
      const asked = hub.claudeCalls();
      hub.cli(["ai", "profile", "set", "keyless"], JSON.stringify({ kind: "apikey" }));
      hub.cli(["ai", "use", "keyless"]);
      await openForm();
      await page.click("#suggest-title");
      await until(offer);
      check("AC36", (await offer()).startsWith(TASK) && (await offer()).includes("no key set") && hub.claudeCalls() === asked, `${name}: no key: ${await offer()}`);
      hub.cli(["ai", "use", "machine"]);

      // ---- A late answer ----
      hub.claude("slow");
      await openForm();
      let answered = false;
      page.on("response", (r) => (answered ||= r.url().endsWith("/suggest-title")));
      await page.click("#suggest-title");
      const own = `Typed while it asks, ${name}`;
      await page.type(TITLE, own);
      await submit();
      check("AC37", (await until(async () => (await textOf(page, "main")).includes(own))) && !answered, `${name}: the intent is added with the typed title during the call`);
      await until(() => answered);
      check("AC37", answered && !(await page.$('[role="dialog"]')) && (await textOf(page, "main")).includes(own), `${name}: the late answer changes nothing`);
      check("AC37", page.problems.length === 0, `${name}: no script error or policy message ${page.problems.join("; ")}`);
      await page.close();
    }
  } finally {
    await hub.close();
  }
});

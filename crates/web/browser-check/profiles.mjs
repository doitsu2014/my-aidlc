// Browser check: what an AI profile sends and which of its models see images (AC21). The fake `claude` answers every call of
// a Test, so nothing reaches a provider. Usage: node profiles.mjs <screenshot-dir>. See README.md.
import fs from "node:fs";
import path from "node:path";
import { check, Hub, main, outDir, press, scrollsSideways, textOf, until, VIEWPORTS } from "./fixture.mjs";

const out = outDir();
const DIALOG = '[role="dialog"]';
const DEEPSEEK = { kind: "endpoint", base_url: "https://api.deepseek.com/anthropic", auth: "bearer", default_model: "deepseek-flash", models: { opus: "deepseek-flash", sonnet: "deepseek-flash", haiku: "deepseek-flash" } };
const GENZ = { kind: "endpoint", base_url: "https://genz-shop.example/anthropic", auth: "bearer", default_model: "claude-sonnet-5-6", models: { opus: "claude-sonnet-5-6", sonnet: "claude-sonnet-5-6", haiku: "deepseek-flash" } };

const option = (key) => `#option-${key}`;
const disabled = (page, key) => page.$eval(option(key), (e) => e.disabled);
const valueOf = (page, key) => page.$eval(option(key), (e) => e.value);
const helpOf = (page, key) => textOf(page, `${option(key)}-help`);
/** The values of a list; null for a field where a number is typed. */
const listed = (page, key) => page.$eval(option(key), (e) => (e.options ? [...e.options].map((o) => o.value) : null));

async function openAi(hub, page) {
  await hub.open(page, "/settings", "ai");
  await page.waitForSelector("#hub-ai tbody tr");
}

async function menu(page, profile, item) {
  await page.click(`[aria-label="More for ${profile}"]`);
  await press(page, "#hub-ai [role=menu]:not([hidden])", item);
  await page.waitForSelector(`${DIALOG} button[type="submit"]`);
}

const options = (page, profile) => menu(page, profile, "Reasoning and images");

/** Presses Save and returns the profile that was sent, once the dialog is closed. */
async function save(page) {
  const before = page.posts.length;
  await press(page, DIALOG, "Save");
  const closed = await until(async () => !(await page.$(DIALOG)));
  if (!closed) throw new Error(`not saved: ${await textOf(page, `${DIALOG} [role="alert"]`)}`);
  return page.posts.slice(before).find((p) => p.method === "PUT")?.body.profile;
}

async function typeInto(page, key, text) {
  await page.click(option(key), { count: 3 });
  await page.keyboard.type(text);
}

await main(async () => {
  const hub = new Hub();
  try {
    hub.claude("test");
    const set = (name, profile) => hub.cli(["ai", "profile", "set", name], JSON.stringify(profile));
    /** The picture is higher than the window of the checks, so that it shows the whole form. */
    const shoot = async (page, [size, width, height], what) => {
      await page.setViewport({ width, height: 1500 });
      await page.screenshot({ path: path.join(out, `${what}-${width}.png`) });
      await page.setViewport({ width, height });
    };
    for (const name of ["deepseek", "genz-shop"]) {
      set(name, name === "deepseek" ? DEEPSEEK : GENZ);
      hub.cli(["ai", "set-key", name], "sample-key-0001\n");
    }
    await hub.serve();
    for (const viewport of VIEWPORTS) {
      const [name, width, height] = viewport;
      set("deepseek", DEEPSEEK);
      set("genz-shop", { ...GENZ, base_url: `https://${name}.genz-shop.example/anthropic` });
      const page = await hub.page(width, height, "dark");

      // ---- Claude ----
      await openAi(hub, page);
      await options(page, "machine");
      check("AC21", (await listed(page, "reasoning")).join() === ",low,medium,high,xhigh,max", `${name}: Claude offers all five levels`);
      check("AC21", (await disabled(page, "temperature")) && (await disabled(page, "top-p")), `${name}: Claude: temperature and top_p cannot be set`);
      check("AC21", (await helpOf(page, "thinking")).includes("the hub has not checked it for"), `${name}: Claude: thinking off is not offered, with the reason`);
      check("AC21", (await textOf(page, "#option-images tbody")).includes("Automatic (yes)"), `${name}: Claude: images are known from the documentation`);
      check("AC41", !(await scrollsSideways(page)), `${name}: the page does not scroll sideways`);
      await shoot(page, viewport, "profile-claude");
      // By keyboard only: Tab stays in the dialog, and Escape goes back to the row.
      let stays = true;
      for (let i = 0; i < 16; i++) {
        await page.keyboard.press("Tab");
        stays &&= await page.evaluate((d) => !!document.activeElement.closest(d), DIALOG);
      }
      check("AC41", stays, `${name}: Tab stays in the dialog`);
      await page.keyboard.press("Escape");
      check("AC41", await until(async () => !(await page.$(DIALOG))), `${name}: Escape closes the dialog`);

      // ---- DeepSeek ----
      await openAi(hub, page);
      await options(page, "deepseek");
      check("AC21", (await listed(page, "reasoning")).join() === ",low,high,max", `${name}: DeepSeek offers its three levels`);
      check("AC21", (await disabled(page, "temperature")) && (await helpOf(page, "temperature")).includes("has no effect"), `${name}: DeepSeek, thinking on: ${await helpOf(page, "temperature")}`);
      check("AC21", !(await disabled(page, "top-p")), `${name}: DeepSeek, thinking on: top_p can be set`);
      check("AC19", (await helpOf(page, "max-output-tokens")).includes("although DeepSeek allows 384,000"), `${name}: the help says why 384,000 is not offered`);
      await shoot(page, viewport, "profile-deepseek");
      await page.select(option("reasoning"), "high");
      await page.select(option("thinking"), "off");
      check("AC21", (await disabled(page, "reasoning")) && (await valueOf(page, "reasoning")) === "", `${name}: DeepSeek, thinking off: no level`);
      check("AC21", !(await disabled(page, "temperature")) && (await disabled(page, "top-p")), `${name}: DeepSeek, thinking off: temperature can be set, top_p cannot`);
      await typeInto(page, "temperature", "3");
      await press(page, DIALOG, "Save");
      check("AC21", await until(async () => (await textOf(page, `${DIALOG} [role="alert"]`)).includes("from 0 to 2")), `${name}: the server refuses temperature 3 and says why`);
      await typeInto(page, "temperature", "0.3");
      await page.select('#option-images select', "no");
      const sent = await save(page);
      check("AC21", sent.thinking === "off" && sent.temperature === 0.3 && !("reasoning" in sent) && !("top_p" in sent), `${name}: only what can be set is sent`);
      check("AC21", JSON.stringify(sent.image_marks) === '{"deepseek-flash":"no"}' && sent.default_model === "deepseek-flash", `${name}: the changed mark and the rest of the profile are sent`);

      // ---- The other form keeps these values ----
      await openAi(hub, page);
      await menu(page, "deepseek", "Edit…");
      const edited = await save(page);
      check("AC21", edited.thinking === "off" && edited.temperature === 0.3 && !("image_marks" in edited), `${name}: Edit keeps the values and touches no mark`);
      await openAi(hub, page);
      await options(page, "deepseek");
      check("AC21", (await valueOf(page, "temperature")) === "0.3" && (await textOf(page, "#option-images tbody")).includes("a person, "), `${name}: the saved values are shown, with the person's mark`);
      await page.select('#option-images select', "");
      check("AC21", (await save(page)).image_marks["deepseek-flash"] === null, `${name}: Automatic removes the mark`);

      // ---- A provider the hub knows nothing about ----
      await openAi(hub, page);
      await options(page, "genz-shop");
      const nothing = await Promise.all(["thinking", "reasoning", "max-output-tokens", "temperature", "top-p"].map((k) => disabled(page, k)));
      check("AC21", nothing.every(Boolean), `${name}: unknown provider: only Default can be chosen`);
      check("AC21", (await textOf(page, "#option-images tbody")).includes("Automatic (unknown)"), `${name}: unknown provider: images are unknown`);
      await shoot(page, viewport, "profile-genz");
      const calls = hub.claudeCalls();
      await page.select("#option-try", "reasoning=high");
      check("AC21", (await textOf(page, "#option-test")).includes("costs") && hub.claudeCalls() === calls, `${name}: the button says that a Test costs tokens, and nothing runs before it is pressed`);
      await page.click("#option-test");
      check("AC21", await until(async () => (await textOf(page, "#option-result")).includes("Tried value: accepted"), 30000), `${name}: the Test shows its result`);
      check("AC21", await until(async () => !(await disabled(page, "reasoning"))), `${name}: after "accepted" on every model the value can be chosen`);
      check("AC21", (await listed(page, "reasoning")).join() === ",high", `${name}: only the accepted value is offered`);
      await page.select(option("reasoning"), "high");
      check("AC21", (await helpOf(page, "reasoning")).includes("It may still have no effect."), `${name}: its text says that it may have no effect`);
      await shoot(page, viewport, "profile-test");
      check("AC21", (await save(page)).reasoning === "high", `${name}: the accepted value is saved`);

      // ---- What a reply does not send ----
      const config = path.join(hub.aidlc, "config.json");
      const stored = fs.readFileSync(config, "utf8");
      const changed = JSON.parse(stored);
      changed.ai.active = "deepseek";
      changed.ai.profiles.deepseek.default_model = "my-model";
      fs.writeFileSync(config, JSON.stringify(changed, null, 2));
      await hub.open(page, "/assistant");
      check("AC20", await until(async () => /not sent, because .* my-model/.test(await textOf(page, "#assistant-not-sent"))), `${name}: the Assistant says what is not sent: ${await textOf(page, "#assistant-not-sent")}`);
      check("AC41", !(await scrollsSideways(page)), `${name}: the Assistant does not scroll sideways`);
      await page.screenshot({ path: path.join(out, `profile-not-sent-${width}.png`) });
      fs.writeFileSync(config, stored);
      check("AC21", page.problems.length === 0, `${name}: no script error or policy message ${page.problems.join("; ")}`);
      await page.close();

      const light = await hub.page(width, height, "light");
      await openAi(hub, light);
      await options(light, "machine");
      await shoot(light, viewport, "profile-claude-light");
      await light.close();
    }
  } finally {
    await hub.close();
  }
});

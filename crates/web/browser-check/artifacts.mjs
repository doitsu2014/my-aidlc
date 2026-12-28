// Browser check: what a stage left on the intent page. Its images (AC26, the page of AC27, AC41): four under the report,
// all of them in a dialog, one enlarged, by keyboard alone. Its file (AC30, the page of AC31 and AC32, AC37, AC41): edit,
// what a save resets, and what refuses it. Usage: node artifacts.mjs <screenshot-dir>
// [images or files]. See README.md.
import fs from "node:fs";
import path from "node:path";
import { check, focused, Hub, main, outDir, picture, reportText, scrollsSideways, textOf, until, VIEWPORTS, write, written } from "./fixture.mjs";

const out = outDir();
const DIALOG = '[aria-modal="true"]:not(#sidebar)';
const LARGE = `${DIALOG} .enlarged`;
const HOUR = 3600;

/** Writes `images`, as paths in the stage's proof folder. */
function put(hub, id, stage, images) {
  const folder = path.join(hub.dirOf(id), "proof", stage);
  images.forEach((rel, i) => {
    const file = path.join(folder, rel);
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, picture(i));
  });
  return folder;
}

function seed(hub) {
  // 64 images, 40 of them in subfolders, in a Build that never reported.
  const running = hub.intent("Fix the export button", "build", { repos: ["api"], reports: true });
  hub.runner(running, { state: "running", log: "Taking pictures.\n" });
  const n = (count, name) => Array.from({ length: count }, (_, i) => name(String(i + 1).padStart(2, "0")));
  put(hub, running, "build", [...n(30, (i) => `board/desktop-${i}.png`), ...n(10, (i) => `phone/step/${i}.png`), ...n(24, (i) => `wide-${i}.png`)]);

  // Three from before a return, one too large, one that is no image.
  const returned = hub.intent("Sort the orders", "build", { repos: ["api"], reports: true });
  const folder = put(hub, returned, "build", ["old/board-1.png", "old/board-2.png", "old/board-3.png", "new-1.png", "new-2.png", "full-page.png"]);
  fs.truncateSync(path.join(folder, "full-page.png"), 26 * 1024 * 1024);
  fs.writeFileSync(path.join(folder, "notes.txt"), "sample\n");
  const past = Date.now() / 1000 - HOUR;
  for (const i of [1, 2, 3]) fs.utimesSync(path.join(folder, `old/board-${i}.png`), past, past);
  const file = path.join(hub.dirOf(returned), "state.json");
  const st = JSON.parse(fs.readFileSync(file, "utf8"));
  st.history.push({ at: new Date(Date.now() - (HOUR / 2) * 1000).toISOString(), action: "back", stage: "build", by: "sam", via: "cli", note: "Sort by date" });
  fs.writeFileSync(file, JSON.stringify(st, null, 2));

  const linked = hub.intent("Print the orders", "build", { repos: ["api"], reports: true });
  const links = put(hub, linked, "build", ["real.png"]);
  fs.writeFileSync(path.join(hub.tmp, "outside.png"), picture(1));
  fs.symlinkSync(path.join(hub.tmp, "outside.png"), path.join(links, "link.png"));
  return { running, returned, linked };
}

const openIntent = async (hub, page, id) => {
  await hub.open(page, `/board/intent/${id}`);
  await until(() => page.$("#stage-tab-build:not([disabled])"));
  // A running intent opens on its log.
  await page.click("#stage-tab-build");
  if (!(await until(() => page.$("#gallery-open")))) throw new Error(`no images on ${id}: ${await textOf(page, "#report")}`);
};

/** Presses Tab until the focus is on `id`. */
async function tabTo(page, id) {
  for (let i = 0; i < 80; i++) {
    if ((await focused(page)) === id) return true;
    await page.keyboard.press("Tab");
  }
  return false;
}

const dialogs = (page) => page.$$eval(DIALOG, (all) => all.length);
const loaded = (page, selector) => page.$$eval(selector, (all) => all.length > 0 && all.every((i) => i.complete && i.naturalWidth > 0));
const large = (page) => page.$$eval(DIALOG, (all) => all.at(-1).querySelector("h2").textContent);

async function shoot(hub, id, size, width, height, theme, name, before) {
  const page = await hub.page(width, height, theme);
  await openIntent(hub, page, id);
  await before(page);
  await until(() => loaded(page, ".pic img, .enlarged img"));
  await page.screenshot({ path: path.join(out, `${name}-${size}-${theme}.png`) });
  await page.close();
}

const openAll = async (page) => {
  await page.click("#gallery-open");
  await until(() => page.$(`${DIALOG} .gallery button`));
};

/** AC26: every image is reached and enlarged without a mouse. */
async function keyboard(hub, id, size, width, height) {
  const page = await hub.page(width, height, "dark");
  await openIntent(hub, page, id);
  check("AC26", (await textOf(page, "#report")).includes("No report yet."), `${size}: the card of a running Build opens without a report`);
  check("AC26", (await textOf(page, "#gallery-open")) === "View all 64 images", `${size}: the button names all 64`);
  check("AC26", (await page.$$(".thumbs figure")).length === 4 && !!(await until(() => loaded(page, ".thumbs img"))), `${size}: four small images`);
  check("AC41", !(await scrollsSideways(page)), `${size}: no sideways scroll`);

  check("AC26", await tabTo(page, "gallery-open"), `${size}: Tab reaches the button`);
  await page.keyboard.press("Enter");
  check("AC26", await until(async () => (await focused(page)) === "gallery-current-0"), `${size}: the focus starts on the first image`);
  check("AC41", !(await scrollsSideways(page)), `${size}: no sideways scroll with the dialog`);
  const reached = new Set();
  const cellName = () => page.evaluate(() => document.activeElement.getAttribute("aria-label"));
  for (let from = 0; ; ) {
    const shown = (await page.$$(`${DIALOG} .gallery button`)).length;
    for (; from < shown; from++) {
      reached.add(await cellName());
      if (from + 1 < shown) await page.keyboard.press("ArrowRight");
    }
    if (shown >= 64) break;
    await page.keyboard.press("Tab");
    await page.keyboard.press("Enter");
    if (!(await until(async () => (await focused(page)) === `gallery-current-${shown}`))) throw new Error("Show more did not move the focus");
  }
  check("AC26", reached.size === 64, `${size}: the arrow keys and Show more reach ${reached.size} of 64`);
  check("AC26", (await page.$$eval(`${DIALOG} .gallery [tabindex="0"]`, (all) => all.length)) === 1, `${size}: the grid is one stop of Tab`);

  await page.keyboard.press("Home");
  await page.keyboard.press("Enter");
  check("AC26", await until(async () => (await dialogs(page)) === 2), `${size}: Enter enlarges an image`);
  const seen = new Set();
  for (let i = 0; i < 64; i++) {
    if (!(await until(() => loaded(page, `${LARGE} img`), 8000))) break;
    seen.add(await large(page));
    const before = await large(page);
    await page.keyboard.press("ArrowRight");
    await until(async () => (await large(page)) !== before, 3000);
  }
  check("AC26", seen.size === 64, `${size}: ${seen.size} of 64 are enlarged with the right arrow key`);
  check("AC26", (await textOf(page, `${DIALOG} [role=status]`)) === "1 of 64", `${size}: after the last comes the first`);
  await page.keyboard.press("ArrowLeft");
  check("AC26", await until(async () => (await textOf(page, `${DIALOG} [role=status]`)) === "64 of 64"), `${size}: the left arrow key goes back`);
  await page.keyboard.press("Escape");
  check("AC41", (await until(async () => (await dialogs(page)) === 1)) && !!(await until(async () => (await focused(page)) === "gallery-current-0")), `${size}: Escape closes the image, and the focus is back on it`);
  await page.keyboard.press("Escape");
  check("AC41", (await until(async () => (await dialogs(page)) === 0)) && !!(await until(async () => (await focused(page)) === "gallery-open")), `${size}: Escape closes the list, and the focus is back on the button`);
  check("AC41", page.problems.length === 0, `${size}: no script error or policy message ${page.problems[0] ?? ""}`);
  await page.close();

  for (const theme of ["dark", "light"]) {
    await shoot(hub, id, size, width, height, theme, "gallery-report", async () => {});
    await shoot(hub, id, size, width, height, theme, "gallery", openAll);
  }
  await shoot(hub, id, size, width, height, "dark", "gallery-large", async (p) => {
    await openAll(p);
    await p.click("#gallery-current-0");
    await until(() => p.$(`${LARGE} img`));
  });
}

/** AC27 on the page: old and too large images are named and kept apart. */
async function groups(hub, id, size, width, height) {
  const page = await hub.page(width, height, "dark");
  await openIntent(hub, page, id);
  check("AC27", (await textOf(page, "#stage-tab-build")).includes("2 screenshots"), `${size}: old and too large images are not counted as proof`);
  check("AC27", (await textOf(page, "#gallery-open")) === "View all 6 images", `${size}: the button counts them all`);
  await openAll(page);
  const text = await textOf(page, DIALOG);
  for (const part of ["This run: 2", "From before the last return: 3", "These do not show the current version.", "Too large to show: 1", "full-page.png, 26 MB. The page shows images up to 20 MB. The file is in proof/build/full-page.png.", "1 file not shown: not an image."]) {
    check("AC27", text.includes(part), `${size}: the dialog says "${part}"`);
  }
  await page.click("#gallery-older-0");
  check("AC27", !!(await until(() => loaded(page, `${LARGE} img`))) && (await textOf(page, `${DIALOG} [role=status]`)) === "3 of 5, from before the last return", `${size}: an old image opens and says that it is old`);
  await page.close();
  await shoot(hub, id, size, width, height, "dark", "gallery-older", async (p) => {
    await openAll(p);
    await p.$eval(`${DIALOG} .modal-bd`, (b) => b.scrollTo(0, b.scrollHeight));
  });
}

/** The page asks for a running intent again only when its state changes, so a new image is there when the list opens again. */
async function growing(hub, id) {
  const page = await hub.page(1440, 900);
  await openIntent(hub, page, id);
  await openAll(page);
  put(hub, id, "build", ["zz-new.png"]);
  await page.keyboard.press("Escape");
  await until(async () => (await dialogs(page)) === 0);
  await openAll(page);
  check("AC26", await until(async () => (await textOf(page, DIALOG)).includes("This run: 65")), "an image that was added meanwhile is in the list when it opens again");
  await page.close();
}

async function symlinks(hub, id) {
  const page = await hub.page(1440, 900);
  await openIntent(hub, page, id);
  check("AC27", (await textOf(page, "#gallery-open")) === "View 1 image", "a symlink is not followed");
  await page.close();
}

// ---- The file of a stage ----

const STAGES = ["plan", "design", "build", "test", "deploy", "maintain"];
const FILES = ["intent.md", "spec.md", "plan.md", "test-report.md", "review.md", "maintain.md"];
const fileOf = (hub, id, stage) => path.join(hub.dirOf(id), FILES[STAGES.indexOf(stage)]);
const readFile = (hub, id, stage) => fs.readFileSync(fileOf(hub, id, stage), "utf8");
/** What a save sent: the page asks for nothing else with PUT. */
const saves = (page) => page.posts.filter((p) => p.method === "PUT");

/** An intent at `stage` with the files of all stages before it, that no session works on. */
function files(hub, title, stage, more = {}) {
  const id = hub.intent(title, stage, { repos: ["api", "web"], reports: true, ...more });
  hub.runner(id, { state: "paused" });
  return id;
}

async function openFile(hub, page, id, stage) {
  await hub.open(page, `/board/intent/${id}`);
  if (!(await until(() => page.$(`#stage-tab-${stage}:not([disabled])`)))) throw new Error(`no open card for ${stage}`);
  await page.click(`#stage-tab-${stage}`);
  if (!(await until(() => page.$("#file-edit")))) throw new Error(`no Edit for ${stage}: ${await textOf(page, "#report")}`);
}

/** Opens the editor and types `text` at the end of the file. */
async function edit(page, text) {
  await page.click("#file-edit");
  await until(async () => (await written(page, "file-text")) !== null && page.$eval("#file-text", (e) => !!e.shadowRoot));
  await typeAtEnd(page, text);
}

async function typeAtEnd(page, text) {
  await write(page, "file-text", "");
  const mac = await page.evaluate(() => /Mac/.test(navigator.platform));
  await page.keyboard.down(mac ? "Meta" : "Control");
  await page.keyboard.press(mac ? "ArrowDown" : "End");
  await page.keyboard.up(mac ? "Meta" : "Control");
  await page.keyboard.type(text);
}

async function confirmSave(page) {
  await page.click("#file-save");
  await until(() => page.$("#file-save-confirm"));
  await page.click("#file-save-confirm");
}

const isClosed = (page) => until(async () => !(await page.$("#file-save")));

/** AC30: each of the six files, the last stage first, because a save resets the later ones. */
async function sixFiles(hub) {
  const id = files(hub, "Export the orders", "maintain");
  const template = fs.readFileSync(new URL("../../../assets/templates/maintain.md", import.meta.url), "utf8");
  fs.writeFileSync(fileOf(hub, id, "maintain"), `# Export the orders\n\n${[...template.matchAll(/^## .+$/gm)].map(([h]) => `${h}\n\nSample text.\n`).join("\n")}`);
  const page = await hub.page(1440, 900);
  for (const stage of [...STAGES].reverse()) {
    await openFile(hub, page, id, stage);
    const line = `A person changed the file of ${stage}.`;
    await edit(page, line);
    await confirmSave(page);
    const saved = await isClosed(page);
    if (!saved) console.log(await textOf(page, "#file-problem"));
    await openFile(hub, page, id, stage);
    check("AC30", !!saved && (await textOf(page, "#report")).includes(line) && readFile(hub, id, stage).includes(line), `${stage}: the new text shows after a reload`);
  }
  check("AC30", page.problems.length === 0, `no script error or policy message ${page.problems[0] ?? ""}`);
  await page.close();
}

/** AC37 and AC41: what the dialog says, Cancel, Save and the history, by keyboard alone. */
async function resets(hub, size, width, height) {
  const id = files(hub, `Total the orders ${size}`, "deploy");
  const page = await hub.page(width, height, "dark");
  await openFile(hub, page, id, "design");
  const before = readFile(hub, id, "design");
  check("AC41", await tabTo(page, "file-edit"), `${size}: Tab reaches Edit`);
  await page.keyboard.press("Enter");
  check("AC41", await until(async () => (await focused(page)) === "file-cancel"), `${size}: the focus goes into the editor`);
  await until(() => page.$eval("#file-text", (e) => !!e.shadowRoot));
  await typeAtEnd(page, "Totals have two decimals.");
  check("AC41", await tabTo(page, "file-save"), `${size}: Tab leaves the text and reaches Save`);
  check("AC41", !(await scrollsSideways(page)), `${size}: no sideways scroll with the editor`);
  await page.keyboard.press("Enter");
  await until(() => page.$("#file-consequences"));
  const says = await textOf(page, "#file-consequences");
  check("AC37", says.includes("Design needs approval again.") && says.includes("These stages run again and cost tokens: Build, Test."), `${size}: the dialog lists the stages that will be reset: ${says}`);
  check("AC41", await until(() => page.evaluate((d) => !!document.activeElement.closest(d), DIALOG)), `${size}: the focus is in the dialog`);
  check("AC41", !(await scrollsSideways(page)), `${size}: no sideways scroll with the dialog`);
  check("AC41", await tabTo(page, "file-save-cancel"), `${size}: Tab reaches Cancel`);
  await page.keyboard.press("Enter");
  check("AC37", (await until(async () => (await dialogs(page)) === 0)) && saves(page).length === 0 && readFile(hub, id, "design") === before, `${size}: Cancel sends no request`);
  check("AC41", await until(async () => (await focused(page)) === "file-save"), `${size}: the focus is back on Save`);
  check("AC37", (await written(page, "file-text")).includes("Totals have two decimals."), `${size}: the typed text is still there`);
  await page.keyboard.press("Enter");
  await until(() => page.$("#file-save-confirm"));
  await tabTo(page, "file-save-confirm");
  await page.keyboard.press("Enter");
  check("AC37", (await isClosed(page)) && saves(page).length === 1, `${size}: Save sends one request`);
  await until(async () => (await textOf(page, "#stage-tab-design")).includes("ready"));
  await page.waitForNetworkIdle();
  check("AC41", (await focused(page)) === "file-edit", `${size}: the focus is back on Edit, it is on "${await focused(page)}"`);
  await page.click("#tab-history");
  const entry = await until(() => page.$eval('[data-action="edit"][data-stage="design"]', (e) => e.textContent).catch(() => null));
  check("AC37", !!entry && entry.includes("sam") && entry.includes("spec.md edited. Reset: Build, Test."), `${size}: the history says who edited which file and what was reset: ${entry}`);
  check("AC41", page.problems.length === 0, `${size}: no script error or policy message ${page.problems[0] ?? ""}`);
  await page.close();
}

/** AC31 and AC32 on the page: each refusal keeps the typed text and the file. */
async function refused(hub, size, width, height) {
  const typed = "My own line.";
  const page = await hub.page(width, height, "dark");
  const kept = async () => (await written(page, "file-text"))?.includes(typed);
  const problem = () => until(() => textOf(page, "#file-problem"));

  const running = files(hub, `Round the orders ${size}`, "test");
  await openFile(hub, page, running, "build");
  await edit(page, typed);
  hub.runner(running, { state: "running", log: "Testing.\n" });
  const before = readFile(hub, running, "build");
  await confirmSave(page);
  check("AC32", (await problem())?.includes("A session of this intent may be working.") && (await kept()), `${size}: a save during a session is refused, and the typed text stays`);
  check("AC32", readFile(hub, running, "build") === before, `${size}: and the file is as it was`);
  check("AC32", !!(await until(() => page.$("#file-read-only"))) && (await kept()) && (await page.$eval("#file-save", (b) => b.disabled)), `${size}: the editor is read-only, with the typed text`);
  check("AC41", !(await scrollsSideways(page)), `${size}: no sideways scroll when it is read-only`);

  const changed = files(hub, `Group the orders ${size}`, "test");
  for (const take of [false, true]) {
    await openFile(hub, page, changed, "build");
    await edit(page, typed);
    const theirs = `${reportText("build", "Group the orders")}\nWritten by someone else${take ? " again" : ""}.\n`;
    fs.writeFileSync(fileOf(hub, changed, "build"), theirs);
    await confirmSave(page);
    check("AC32", (await problem())?.includes("plan.md changed after you opened it.") && (await kept()), `${size}: a save over a changed file is refused, and the typed text stays`);
    check("AC32", (await textOf(page, "#file-mine")).includes(typed) && (await textOf(page, "#file-theirs")) === theirs, `${size}: the page shows both versions`);
    check("AC32", readFile(hub, changed, "build") === theirs, `${size}: and the file is the other version`);
    check("AC41", !(await scrollsSideways(page)), `${size}: no sideways scroll with both versions`);
    if (take) page.once("dialog", (d) => d.accept());
    await page.click(take ? "#file-take" : "#file-keep");
    await until(async () => !(await page.$("#file-problem")));
    if (take) check("AC32", await until(async () => !(await kept())), `${size}: the version in the file can be taken`);
    await confirmSave(page);
    check("AC32", !!(await isClosed(page)) && readFile(hub, changed, "build").includes(take ? "someone else again" : typed), `${size}: ${take ? "that version" : "the kept text"} can be saved`);
  }

  await openFile(hub, page, changed, "build");
  const heading = /^## Risks[^\n]*$/m;
  fs.writeFileSync(fileOf(hub, changed, "build"), readFile(hub, changed, "build").replace(heading, "Risks"));
  await openFile(hub, page, changed, "build");
  await edit(page, typed);
  await confirmSave(page);
  check("AC31", (await problem())?.includes("Risks") && (await kept()), `${size}: a missing heading is named, and the typed text stays: ${await textOf(page, "#file-problem")}`);
  await page.close();
}

/** Typed text is not lost without a question: by a link, by Back, or by a reload. */
async function leaving(hub, size, width, height) {
  const page = await hub.page(width, height, "dark");
  const id = files(hub, `Pack the orders ${size}`, "test");
  const asked = [];
  let answer = "dismiss";
  page.on("dialog", (d) => {
    if (d.type() !== "confirm") return;
    asked.push(d.message());
    return d[answer]();
  });
  const here = `/board/intent/${id}`;
  const at = () => new URL(page.url()).pathname;
  const board = () => page.evaluate(() => [...document.querySelectorAll("main a, header a")].find((a) => a.textContent.trim() === "Board").click());
  const settled = () => new Promise((r) => setTimeout(r, 500));
  const build = async () => {
    await until(() => page.$("#stage-tab-build:not([disabled])"));
    await page.click("#stage-tab-build");
    await until(() => page.$("#file-edit"));
  };
  // From one intent to the other inside the app, with a link as the pages have them.
  const first = files(hub, `Wrap the orders ${size}`, "test");
  await openFile(hub, page, first, "build");
  await page.evaluate((to) => {
    const a = Object.assign(document.createElement("a"), { href: to + location.hash });
    document.querySelector("main").append(a);
    a.click();
    a.remove();
  }, here);
  check("AC32", await until(() => at() === here), `${size}: a link leads to another intent`);
  await until(async () => (await textOf(page, "main")).includes(`Pack the orders ${size}`));
  await build();
  await edit(page, "My own line.");
  const kept = async () => at() === here && !!(await written(page, "file-text"))?.includes("My own line.");
  await board();
  await settled();
  check("AC32", asked.length === 1 && asked[0] === "Drop your changes to plan.md?" && (await kept()), `${size}: a link asks once, and Cancel keeps the text`);
  await page.evaluate(() => history.back());
  await until(() => asked.length === 2);
  await settled();
  check("AC32", asked.length === 2 && (await kept()), `${size}: Back asks once, and Cancel keeps the page and the text`);
  await page.reload({ waitUntil: "networkidle0" });
  check("AC32", page.unloads === 1, `${size}: a reload asks`);
  await build();
  await edit(page, "Another line.");
  answer = "accept";
  await board();
  check("AC32", (await until(() => at() === "/board")) && asked.length === 3, `${size}: OK drops the text and opens the link`);
  await openFile(hub, page, id, "build");
  await page.click("#file-edit");
  await until(() => page.$("#file-save"));
  await board();
  check("AC32", (await until(() => at() === "/board")) && asked.length === 3 && page.unloads === 1, `${size}: without a change nothing asks`);
  check("AC41", page.problems.length === 0, `${size}: no script error or policy message on the way ${page.problems[0] ?? ""}`);
  await page.close();
}

/** Pictures of the editor in each state. */
async function editorPictures(hub, size, width, height) {
  const at = async (theme, name, title, before, stage = "build") => {
    const page = await hub.page(width, height, theme);
    const id = files(hub, title, "test");
    await openFile(hub, page, id, stage);
    await edit(page, "My own line.");
    await before(page, id);
    await page.$eval(name === "edit-plan" || name === "edit-read-only" ? "#report" : "body", (e) => e.scrollIntoView());
    await page.screenshot({ path: path.join(out, `${name}-${size}-${theme}.png`) });
    await page.close();
  };
  for (const theme of ["dark", "light"]) await at(theme, "edit-plan", "Sort the invoices", async () => {});
  await at("dark", "edit-resets", "Print the invoices", async (page) => {
    await page.click("#file-save");
    await until(() => page.$("#file-consequences"));
  }, "design");
  const problem = async (page) => {
    await confirmSave(page);
    await until(() => page.$("#file-problem"));
    await page.$eval("#file-problem", (e) => e.scrollIntoView({ block: "start" }));
  };
  await at("dark", "edit-changed", "Export the invoices", async (page, id) => {
    fs.appendFileSync(fileOf(hub, id, "build"), "\nWritten by someone else.\n");
    await problem(page);
  });
  await at("dark", "edit-read-only", "Merge the invoices", async (page, id) => {
    hub.runner(id, { state: "running", log: "Testing.\n" });
    await problem(page);
    await until(() => page.$("#file-read-only"));
  });
  const missing = files(hub, "Split the invoices", "test");
  fs.writeFileSync(fileOf(hub, missing, "build"), readFile(hub, missing, "build").replace(/^## Risks/m, "Risks"));
  const page = await hub.page(width, height, "dark");
  await openFile(hub, page, missing, "build");
  await edit(page, "My own line.");
  await problem(page);
  await page.screenshot({ path: path.join(out, `edit-missing-heading-${size}-dark.png`) });
  await page.close();
}

const ONLY = process.argv[3] ?? "";

await main(async () => {
  const hub = new Hub();
  try {
    const { running, returned, linked } = seed(hub);
    await hub.serve();
    if (ONLY !== "images") {
      await sixFiles(hub);
      for (const [size, width, height] of VIEWPORTS) {
        await resets(hub, size, width, height);
        await refused(hub, size, width, height);
        await leaving(hub, size, width, height);
        await editorPictures(hub, size, width, height);
      }
    }
    if (ONLY === "files") return;
    for (const [size, width, height] of VIEWPORTS) {
      await keyboard(hub, running, size, width, height);
      await groups(hub, returned, size, width, height);
    }
    await growing(hub, running);
    await symlinks(hub, linked);
  } finally {
    await hub.close();
  }
});

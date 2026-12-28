// Browser check: the images of a stage on the intent page (AC26, the page of AC27, AC41): four under the report, all of
// them in a dialog, one enlarged, by keyboard alone. Usage: node artifacts.mjs <screenshot-dir>. See README.md.
import fs from "node:fs";
import path from "node:path";
import { check, focused, Hub, main, outDir, picture, scrollsSideways, textOf, until, VIEWPORTS } from "./fixture.mjs";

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

/** An open dialog stays while the session adds an image. */
async function growing(hub, id) {
  const page = await hub.page(1440, 900);
  await openIntent(hub, page, id);
  await openAll(page);
  await page.focus("#gallery-current-5");
  put(hub, id, "build", ["zz-new.png"]);
  check("AC26", await until(async () => (await textOf(page, DIALOG)).includes("This run: 65"), 30000), "an image that is added meanwhile appears in the open list");
  check("AC26", (await focused(page)) === "gallery-current-5", "and the focus stays");
  await page.close();
}

async function symlinks(hub, id) {
  const page = await hub.page(1440, 900);
  await openIntent(hub, page, id);
  check("AC27", (await textOf(page, "#gallery-open")) === "View 1 image", "a symlink is not followed");
  await page.close();
}

await main(async () => {
  const hub = new Hub();
  try {
    const { running, returned, linked } = seed(hub);
    await hub.serve();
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

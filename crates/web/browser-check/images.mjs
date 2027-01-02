// Browser check: images in a message of the Assistant and in the description of a task, and what the pages say when the
// model does not see them (AC1, AC4, AC9, AC10, AC12, AC15). Usage: node images.mjs <screenshot-dir>. See README.md.
import fs from "node:fs";
import path from "node:path";
import { check, focused, Hub, main, outDir, pick, press, scrollsSideways, textOf, until, VIEWPORTS } from "./fixture.mjs";

const out = outDir();
const LOG = ".chat-log";
const FORM = ".chat-form";
const DIALOG = '[role="dialog"].modal';
const NOTICE = 'Messages, memory, images and what Claude reads on this machine go to the AI provider of profile "machine" as they are. This page hides the secrets that the hub knows; Terminal view does not.';
const TASK_NOTICE = "The AI sees them when it works on this task. They go to the AI provider unmasked. They are deleted with the task.";
const MODEL = "sample-model-1";

const has = (page, selector, text) => until(async () => (await textOf(page, selector)).includes(text));
/** The pictures below `root` that are drawn: their names and sizes. */
const drawn = (page, root) =>
  page.$$eval(`${root} img`, (all) => all.filter((i) => i.complete && i.naturalWidth > 0).map((i) => ({ name: i.alt, width: i.naturalWidth, height: i.naturalHeight })));
const shows = (page, root, n) => until(async () => (await drawn(page, root)).length === n);
const names = async (page, root) => (await drawn(page, root)).map((i) => i.name).join();
const field = (page) => page.$eval("#assistant-text", (e) => e.value);

/** Sample pictures in a folder, drawn by the browser: a board with a few cards, as `kind`. */
async function pictures(hub) {
  const folder = path.join(hub.tmp, "pictures");
  fs.mkdirSync(folder);
  const page = await hub.browser.newPage();
  const draw = async (name, width, height, kind = "image/png") => {
    const data = await page.evaluate((width, height, kind) => {
      const canvas = Object.assign(document.createElement("canvas"), { width, height });
      const c = canvas.getContext("2d");
      const box = (color, x, y, w, h) => ((c.fillStyle = color), c.fillRect(x * width, y * height, w * width, h * height));
      box("#182231", 0, 0, 1, 1);
      for (const x of [0.05, 0.37, 0.69]) for (const y of [0.1, 0.4, 0.7]) box("#2f4260", x, y, 0.26, 0.22);
      box("#2dd4a8", 0.37, 0.1, 0.4, 0.3);
      return canvas.toDataURL(kind).split(",")[1];
    }, width, height, kind);
    fs.writeFileSync(path.join(folder, name), Buffer.from(data, "base64"));
  };
  await draw("board.png", 800, 500);
  await draw("phone.png", 375, 700);
  await draw("photo.jpg", 1200, 800, "image/jpeg");
  await draw("wide.png", 5000, 2000);
  await draw("tall.png", 900, 6000);
  for (let i = 2; i <= 11; i++) await draw(`shot-${i}.png`, 600, 400);
  await page.close();
  fs.writeFileSync(path.join(folder, "logo.svg"), '<svg xmlns="http://www.w3.org/2000/svg"><path d="M0 0h9v9z"/></svg>');
  // The size is looked at before the picture is.
  fs.writeFileSync(path.join(folder, "scan.png"), Buffer.concat([fs.readFileSync(path.join(folder, "board.png")), Buffer.alloc(7.2 * 1024 * 1024)]));
  return (...all) => all.map((name) => path.join(folder, name));
}

/** Pastes a file into the focused element, as the browser does for a copied picture. */
const paste = (page, file, text = "") =>
  page.evaluate((name, data, text) => {
    const bytes = Uint8Array.from(atob(data), (c) => c.charCodeAt(0));
    const clipboardData = new DataTransfer();
    clipboardData.items.add(new File([bytes], name, { type: "image/png" }));
    if (text) clipboardData.setData("text/plain", text);
    let at = document.activeElement;
    while (at.shadowRoot?.activeElement) at = at.shadowRoot.activeElement;
    at.dispatchEvent(new ClipboardEvent("paste", { clipboardData, bubbles: true, composed: true, cancelable: true }));
  }, path.basename(file), fs.readFileSync(file).toString("base64"), text);

/** The machine's login with one model, which is marked yes, no or not at all. */
const model = (hub, mark) =>
  hub.ai(() => ({ active: "machine", profiles: { machine: { kind: "machine", default_model: MODEL, models: { opus: MODEL, sonnet: MODEL, haiku: MODEL }, image_marks: mark ? { [MODEL]: { value: mark, by: "sam", at: "2026-12-28T09:00:00Z" } } : {} } } }));

/** AC1, AC9, AC10, AC15: the Assistant. */
async function assistant({ hub, page, name, file, shot }) {
  const calls = () => hub.chatCalls();
  /** How many images the hub's note on a message names. */
  const named = (call) => (call.note.match(/\.(png|jpg|webp)\b/g) ?? []).length;
  const idle = () => until(() => page.$eval(LOG, (e) => e.ariaBusy === "false"));
  hub.ai(() => null);
  await hub.noChats();
  await hub.live();
  await hub.open(page, "/assistant");
  await page.waitForSelector("#assistant-text");
  await has(page, "#assistant-notice", "machine");
  check("AC15", (await textOf(page, "#assistant-notice")) === NOTICE, `${name}: the notice of the Assistant`);

  // ---- Add, remove, send ----
  // The page moves the focus to the field while it loads: the button has to keep it.
  await until(async () => {
    await page.focus("#assistant-add");
    await new Promise((r) => setTimeout(r, 300));
    return (await focused(page)) === "assistant-add";
  });
  // Chrome reports a file picker only once it was told to, and a busy page can take a key before that. It answers this
  // session in order, so after the question it was told.
  const opened = page.waitForFileChooser();
  const onButton = (await focused(page)) === "assistant-add";
  const [chooser] = await Promise.all([opened, page.keyboard.press("Enter")]);
  check("AC41", onButton && chooser.isMultiple(), `${name}: "Add images" opens the file picker with the keyboard`);
  await chooser.cancel();
  await page.focus("#assistant-text");
  await page.keyboard.type("What is wrong with this board?");
  await paste(page, ...file("board.png"));
  check("AC1", await shows(page, FORM, 1), `${name}: a pasted PNG shows`);
  await pick(page, "#assistant-images", ...file("photo.jpg"));
  check("AC1", (await shows(page, FORM, 2)) && (await names(page, FORM)) === "board.png,photo.jpg", `${name}: a picked JPEG shows beside it`);
  await page.focus('[aria-label="Remove photo.jpg"]');
  await page.keyboard.press("Enter");
  check("AC1", (await shows(page, FORM, 1)) && (await focused(page)) === "assistant-text", `${name}: one is removed with the keyboard, and the focus goes to the field`);
  await page.click('[aria-label="Remove board.png"]');
  check("AC1", await shows(page, FORM, 0), `${name}: and the other`);
  await paste(page, ...file("board.png"), "Copied words");
  await pick(page, "#assistant-images", ...file("board.png"));
  check("AC1", (await shows(page, FORM, 1)) && !(await page.$("#assistant-refused")), `${name}: copied text with a picture of it adds no image; the same file can be picked again`);
  await pick(page, "#assistant-images", ...file("photo.jpg"));
  await shows(page, FORM, 2);
  await page.focus("#assistant-text");
  await page.keyboard.press("Enter");
  check("AC1", await has(page, LOG, "I see 2 images."), `${name}: the reply uses them`);
  await idle();
  check("AC10", named(calls().at(-1)) === 2, `${name}: Claude is told where both are`);
  check("AC1", (await shows(page, `${LOG} .msg-me`, 2)) && (await shows(page, FORM, 0)), `${name}: they are in the message, and the field is empty`);
  check("AC11", await has(page, `${LOG} .msg-me`, "Claude opened the images."), `${name}: and the page says that Claude opened them`);

  await hub.open(page, "/assistant");
  check("AC1", await shows(page, `${LOG} .msg-me`, 2), `${name}: they show after a reload`);
  await hub.stop();
  await hub.serve();
  await hub.open(page, "/assistant");
  check("AC1", (await shows(page, `${LOG} .msg-me`, 2)) && (await names(page, `${LOG} .msg-me`)) === "board.png,photo.jpg", `${name}: and after a restart of the hub`);
  await hub.live({ chat: (await hub.api("/api/assistant")).body.chats[0].id });
  await until(() => page.$eval("#assistant-text", (e) => !e.disabled));

  await page.focus("#assistant-text");
  await page.keyboard.type("Compare these two with the board above.");
  await pick(page, "#assistant-images", ...file("phone.png", "wide.png"));
  await shows(page, FORM, 2);
  const wide = (await drawn(page, FORM)).at(-1);
  check("AC9", wide.width === 2000 && wide.height === 800, `${name}: a picture of 5000x2000 is uploaded as ${wide.width}x${wide.height}`);
  check("AC9", await has(page, `${FORM} .img-notes`, "wide.png was made smaller, to 2000x800."), `${name}: with a note`);
  check("AC41", !(await scrollsSideways(page)), `${name}: the page does not scroll sideways`);
  await shot("assistant-images", true);

  // ---- Refused files ----
  await page.click('[aria-label="Remove wide.png"]');
  await shows(page, FORM, 1);
  await pick(page, "#assistant-images", ...file("logo.svg", "scan.png", "shot-2.png", "shot-3.png", "shot-4.png", "shot-5.png", "shot-6.png"));
  const refused = "#assistant-refused";
  await has(page, refused, "files were not added");
  const told = await textOf(page, refused);
  check("AC9", told.startsWith("3 files were not added."), `${name}: three files are refused`);
  check("AC9", told.includes("logo.svg: only PNG, JPEG and WebP can be added."), `${name}: the SVG by its type`);
  check("AC9", told.includes("scan.png: 7.3 MB. One image can be 5 MB at most."), `${name}: the large file by its size`);
  check("AC9", told.includes("shot-6.png: a message can have 5 images at most."), `${name}: the sixth by the number`);
  check("AC9", (await field(page)).startsWith("Compare these two") && (await shows(page, FORM, 5)), `${name}: the text and five images stay`);
  await shot("assistant-refused");
  await page.click('[aria-label="Remove shot-5.png"]');
  await pick(page, "#assistant-images", ...file("tall.png"));
  check("AC9", await has(page, `${FORM} .img-notes`, "Small text may be unreadable. Crop the image instead."), `${name}: a very tall picture has a warning`);

  // ---- A model that is not known to see images ----
  for (const [mark, why] of [[null, `It is not known whether ${MODEL} sees images.`], ["no", `${MODEL} cannot see images.`]]) {
    const what = `${name}, mark ${mark ?? "unknown"}`;
    await hub.noChats();
    model(hub, mark);
    await hub.live();
    await hub.open(page, "/assistant");
    await page.waitForSelector("#assistant-text");
    const before = calls().length;
    await page.focus("#assistant-text");
    await page.keyboard.type("What is wrong with this board?");
    await pick(page, "#assistant-images", ...file("phone.png", "photo.jpg"));
    await shows(page, FORM, 2);
    await page.click("#assistant-send");
    check("AC10", (await has(page, "#assistant-problem", "Not sent.")) && (await textOf(page, "#assistant-problem")).includes(why), `${what}: the page names the model`);
    check("AC10", (await field(page)) === "What is wrong with this board?" && (await shows(page, FORM, 2)), `${what}: the text and the images stay`);
    check("AC10", calls().length === before && !(await page.$(".msg")), `${what}: Claude gets nothing, and no message is stored`);
    check("AC10", (await page.$eval("#assistant-problem a", (a) => new URL(a.href).pathname)) === "/settings", `${what}: with a link to the profile`);
    if (!mark) await shot("assistant-unknown-model");
    check("AC10", (await page.$eval("#assistant-problem a", (a) => a.target)) === "_blank", `${what}: which opens beside the message`);
    const failing = await page.hold("/api/assistant/messages", "POST");
    await press(page, "#assistant-problem", "Send without images");
    await until(() => failing.held.length === 1);
    await failing.fail();
    failing.stop();
    check("AC10", (await has(page, "#assistant-problem", "It is not known whether your message was sent")) && !(await textOf(page, "#assistant-problem")).includes("Not sent") && (await field(page)) === "What is wrong with this board?" && (await shows(page, FORM, 2)), `${what}: when the hub fails at that send, the page does not say "Not sent", and the text and the images come back`);
    await page.click("#assistant-send");
    await has(page, "#assistant-problem", "Not sent.");
    hub.chatMayEnd(true);
    await press(page, "#assistant-problem", "Send without images");
    check("AC10", await has(page, LOG, "10,000 rows"), `${what}: "Send without images" gets a reply`);
    await idle();
    const last = calls().at(-1);
    check("AC10", calls().length === before + 1 && named(last) === 0 && last.text === "What is wrong with this board?", `${what}: to the text only`);
    check("AC10", (await shows(page, FORM, 0)) && (await field(page)) === "" && !(await page.$("#assistant-problem")), `${what}: and the field is empty`);
  }

  // ---- The chat holds images, and the model changed ----
  await hub.noChats();
  model(hub, "yes");
  await hub.live();
  await hub.open(page, "/assistant");
  await page.waitForSelector("#assistant-text");
  await pick(page, "#assistant-images", ...file("board.png"));
  await shows(page, FORM, 1);
  await page.click("#assistant-send");
  check("AC1", (await has(page, LOG, "I see 1 image.")) && named(calls().at(-1)) === 1, `${name}: an image without text is a message`);
  await idle();
  await page.focus("#assistant-text");
  await page.keyboard.type("Ignore this one.");
  await pick(page, "#assistant-images", ...file("phone.png"));
  await shows(page, FORM, 1);
  await page.click("#assistant-send");
  check("AC11", await until(() => page.$$eval(`${LOG} .msg-me`, (all) => all.at(-1).textContent.includes("did not open"))), `${name}: an image that Claude did not open is named`);
}

/** AC4, AC9, AC15: the description of a task. Returns the id of a task with an image. */
async function description({ hub, page, name, file, shot }) {
  const text = () => page.evaluate(() => document.querySelector(".desc [data-dtech-editor]")?.shadowRoot?.querySelector(".cm-content")?.innerText ?? "");
  const editor = () => until(() => page.evaluate(() => {
    const content = document.querySelector(".desc [data-dtech-editor]:not([hidden])")?.shadowRoot?.querySelector(".cm-content");
    content?.focus();
    return !!content;
  }));
  const all = [];
  const listen = (r) => all.push(r.url());
  page.on("request", listen);
  await hub.open(page, "/board");
  await press(page, "main", "+ New task");
  await editor();
  await page.keyboard.type("The export button is cut off on a phone.\n\n");
  await paste(page, ...file("phone.png"));
  check("AC4", await until(async () => /!\[phone\.png\]\(hub-image:[0-9a-f]{32}\)/.test(await text())), `${name}: a pasted image is in the text of a new task`);
  await page.keyboard.type("\n![far](https://example.invalid/far.png)\n");
  await has(page, "#description-notice", "1 of 10");
  check("AC15", (await textOf(page, "#description-notice")) === `1 of 10 images. ${TASK_NOTICE}`, `${name}: the notice of the description`);
  await press(page, ".desc-bar", "Preview");
  check("AC4", (await shows(page, "#description-preview", 1)) && (await has(page, "#description-preview", "Image: far")), `${name}: Preview shows it, and only the name of the other one`);
  await page.type(`${DIALOG} input`, "Fix the export button on the phone");
  const submit = `${DIALOG} button[type=submit]`;
  const upload = await page.hold("/api/images/task", "POST");
  await pick(page, "#description-images", ...file("board.png"));
  await until(() => upload.held.length === 1);
  const tasks = () => page.posts.filter((p) => p.path === "/api/tasks").length;
  await page.focus(`${DIALOG} input`);
  await page.keyboard.press("Enter");
  check("AC4", (await page.$eval(submit, (b) => b.disabled)) && tasks() === 0, `${name}: the task is not saved while an image is added`);
  await upload.fail();
  upload.stop();
  check("AC4", (await has(page, "#description-refused", "board.png")) && (await until(() => page.$eval(submit, (b) => !b.disabled))), `${name}: and can be saved once the hub answered`);
  await press(page, DIALOG, "Create task");
  await until(() => page.url().includes("/board/task/"));
  const id = new URL(page.url()).pathname.split("/").at(-1);

  const edit = async () => {
    await hub.open(page, `/board/task/${id}`);
    await page.waitForSelector("#task-more");
    await page.click("#task-more");
    await press(page, "[role=menu]", "Edit");
    await editor();
  };
  await edit();
  check("AC4", (await has(page, "#description-notice", "1 of 10")) && (await text()).includes("hub-image:"), `${name}: after a reload it is in the text`);
  const second = await page.hold("/api/images/task", "POST");
  await pick(page, "#description-images", ...file("board.png"));
  await until(() => second.held.length === 1);
  check("AC4", await page.$eval(submit, (b) => b.disabled), `${name}: an existing task is not saved while an image is added`);
  await second.release();
  await has(page, "#description-notice", "2 of 10");
  check("AC41", !(await scrollsSideways(page)), `${name}: the form does not scroll sideways`);
  await shot("task-images", true);
  await press(page, ".desc-bar", "Preview");
  check("AC4", await shows(page, "#description-preview", 2), `${name}: a picked image is added to an existing task`);
  await shot("task-images-preview", true);
  await press(page, DIALOG, "Save");
  await until(async () => !(await page.$(DIALOG)));
  await edit();
  await press(page, ".desc-bar", "Preview");
  check("AC4", (await shows(page, "#description-preview", 2)) && (await names(page, "#description-preview")).split(",").sort().join() === "board.png,phone.png", `${name}: both show after it was saved and loaded again`);
  check("AC4", !all.some((u) => u.includes("example.invalid")), `${name}: the https image was never asked for`);

  await press(page, ".desc-bar", "Write");
  const more = Array.from({ length: 9 }, (_, i) => `shot-${i + 2}.png`);
  await pick(page, "#description-images", ...file("logo.svg", ...more));
  check("AC9", await has(page, "#description-refused", "shot-10.png: a description can have 10 images at most."), `${name}: the eleventh image is refused by its name`);
  check("AC9", (await textOf(page, "#description-refused")).includes("logo.svg: only PNG") && (await has(page, "#description-notice", "10 of 10")), `${name}: with the SVG, and ten stay`);
  page.off("request", listen);
  return id;
}

/** AC12: the warning of the intent page. */
async function warning({ hub, page, name, task, shot }) {
  const id = hub.intent(`Wrap the export button ${name}`, "build", { task, repos: ["api"], reports: true });
  const box = "#task-images-unseen";
  for (const [mark, words] of [
    ["no", `The AI does not see the 2 images of this task. Build runs on ${MODEL}, which cannot see images.`],
    [null, `The AI may not see the 2 images of this task. It is not known whether ${MODEL} can see images.`],
  ]) {
    model(hub, mark);
    await hub.open(page, `/board/intent/${id}`);
    check("AC12", await has(page, box, words), `${name}, mark ${mark ?? "unknown"}: the intent page warns`);
    if (mark) await shot("intent-image-warning");
  }
  model(hub, "yes");
  await hub.open(page, `/board/intent/${id}`);
  await page.waitForSelector("#status h2");
  check("AC12", !(await page.$(box)), `${name}, mark yes: no warning`);
}

await main(async () => {
  const hub = new Hub();
  try {
    await hub.serve();
    const file = await pictures(hub);
    for (const [name, width, height] of VIEWPORTS) {
      const page = await hub.page(width, height, "dark");
      const save = (what) => page.screenshot({ path: path.join(out, `${what}.png`) });
      /** One picture, in dark; with `light` one more. */
      const shot = async (what, light) => {
        await save(`${what}-${width}`);
        if (!light) return;
        const theme = (t) => page.evaluate((t) => (document.documentElement.dataset.theme = t), t);
        await theme("light");
        await save(`${what}-${width}-light`);
        await theme("dark");
      };
      const all = { hub, page, name, file, shot };
      await assistant(all);
      const task = await description(all);
      await warning({ ...all, task });
      check("AC41", page.problems.length === 0, `${name}: no script error or policy message ${page.problems.join("; ")}`);
      await page.close();
    }
  } finally {
    await hub.close();
  }
});

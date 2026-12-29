// Browser check: Settings, Updates in every state, the link in the sidebar, the keyboard, and a hub that goes away and
// comes back (AC20, AC25, AC26). The hub is a real one with a made-up release server on 127.0.0.1, which only a debug
// build asks. Usage: node updates.mjs <screenshot-dir>. NEXT_RELEASE=<folder> also installs a real next version, made by
// `../tests/update/build-next.sh`; without it "Updated" is a canned answer. See README.md.
import { createHash } from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { check, focused, Hub, main, outDir, scrollsSideways, textOf, until } from "./fixture.mjs";

const out = outDir();
const SIZES = [[1280, 800], [375, 812]];
const PANEL = "#settings-panel";
const NEXT = process.env.NEXT_RELEASE;
const NEW = NEXT ? "99.0.0" : "98.0.0";
const TARGETS = { "linux x64": "x86_64-unknown-linux-musl", "darwin arm64": "aarch64-apple-darwin", "darwin x64": "x86_64-apple-darwin" };
const ARCHIVE = `dtech-aidlc-${NEW}-${TARGETS[`${process.platform} ${process.arch}`]}.tar.gz`;
const FILES = ["SHA256SUMS", ARCHIVE];

/** The release server. `latest` is its answer to a check; downloads wait while `held` is a list. */
class Releases {
  constructor() {
    this.held = null;
    this.good = false;
    this.server = http.createServer((q, r) => {
      if (q.url === "/latest") {
        const { status = 200, version, files = [] } = this.latest;
        r.writeHead(status, { "Content-Type": "application/json" }).end(JSON.stringify({ tag_name: `v${version}`, assets: files.map((name) => ({ name })) }));
      } else if (this.held) this.held.push(() => this.file(q.url, r));
      else this.file(q.url, r);
    });
  }

  file(url, r) {
    const name = path.basename(url);
    if (this.good) return void r.end(fs.readFileSync(path.join(NEXT, name)));
    const wrong = createHash("sha256").update("another file").digest("hex");
    r.end(name === "SHA256SUMS" ? `${wrong}  ${ARCHIVE}\n` : "damaged");
  }

  release() {
    const held = this.held;
    this.held = null;
    held.forEach((answer) => answer());
  }

  async start() {
    await new Promise((r) => this.server.listen(0, "127.0.0.1", r));
    return `http://127.0.0.1:${this.server.address().port}`;
  }
}

await main(async () => {
  const hub = new Hub();
  const releases = new Releases();
  try {
    const env = { DTECH_AIDLC_UPDATE_SOURCE: await releases.start() };
    const running = hub.cli(["--version"]).split(" ").pop();
    const bin = hub.installed();
    const intent = hub.intent("Export report", "build");
    const says = (page, text, limit) => until(async () => (await textOf(page, PANEL)).includes(text), limit);
    const open = (page) => hub.open(page, "/settings", "updates");
    const shot = async (page, state, width) => {
      // A picture of a tab in the background never comes.
      await page.bringToFront();
      await page.screenshot({ path: path.join(out, `settings-updates-${state}-${width}.png`), fullPage: true });
    };

    const pages = [];
    const everySize = async (run) => {
      for (const [width, height] of SIZES) {
        const page = (pages[width] ??= await hub.page(width, height));
        await page.bringToFront();
        await run(page, width);
      }
    };
    /** Looks at one state: its words, the width, the policy, and a picture. */
    const look = async (page, width, state, words, note = "") => {
      const missing = [];
      for (const text of words) if (!(await says(page, text))) missing.push(text);
      check("AC26", missing.length === 0, `${width} ${state}: says so in words${note} ${missing.length ? `missing: ${missing.join(" | ")}; page: ${await textOf(page, PANEL)}` : ""}`);
      check("AC26", !(await scrollsSideways(page)), `${width} ${state}: no sideways scroll`);
      check("AC26", page.problems.length === 0, `${width} ${state}: no script error or policy message ${page.problems.join("; ")}`);
      await shot(page, state, width);
    };
    const checkNow = async (page) => {
      await page.bringToFront();
      await page.focus("#update-check");
      await page.keyboard.press("Enter");
    };
    /** Presses Update by keyboard only, starting at the section's tab. */
    const pressUpdate = async (page, what) => {
      await page.bringToFront();
      await page.waitForSelector("#update-install");
      await page.focus("#tab-updates");
      for (let i = 0; i < 6 && (await focused(page)) !== "update-install"; i++) await page.keyboard.press("Tab");
      const reached = (await focused(page)) === "update-install";
      await page.keyboard.press("Enter");
      check("AC26", reached && (await until(async () => (await focused(page)) === "update-state")), `${what}: Tab reaches Update, Enter presses it, and the focus goes to the result`);
    };
    /** Opens the page in both sizes until the hub's own first check is over. */
    const state = (name, words) => everySize(async (page, width) => {
      await open(page);
      await look(page, width, name, words);
    });

    // ---- What a check finds ----
    releases.latest = { version: running, files: [] };
    await hub.serve({ bin, env });
    await state("up-to-date", [`This hub: ${running}`, "You have the latest version. Checked today, ", "Check now"]);
    check("AC20", !(await pages[1280].$("#update-link")), "no link in the sidebar without a newer version");

    releases.latest = { status: 503 };
    await checkNow(pages[1280]);
    await says(pages[1280], "The check failed");
    await state("check-failed", ["The check failed: GitHub answered with status 503. The hub keeps working. Last good check: today, "]);

    releases.latest = { version: NEW, files: [FILES[1]] };
    await checkNow(pages[1280]);
    await says(pages[1280], "not ready yet");
    await state("not-ready", [`Version ${NEW} is published, but its files are not ready yet.`]);

    releases.latest = { version: NEW, files: FILES };
    await checkNow(pages[1280]);
    await says(pages[1280], "is available");
    await state("available", [`Version ${NEW} is available.`, "Release notes", `Update to ${NEW}`]);

    // ---- The link in the sidebar ----
    await everySize(async (page, width) => {
      for (const from of ["/board", "/settings"]) {
        await hub.open(page, from);
        if (width < 1024) await page.click("#nav-open");
        await page.waitForSelector("#update-link", { visible: true });
        // The drawer slides in.
        await until(() => page.$eval("#sidebar", (s) => s.getBoundingClientRect().left >= 0));
        if (from === "/board") await page.screenshot({ path: path.join(out, `sidebar-update-${width}.png`) });
        await page.focus("#update-link");
        await page.keyboard.press("Enter");
        const isOpen = await until(() => page.$eval("#tab-updates", (t) => t.getAttribute("aria-selected") === "true").catch(() => false));
        check("AC20", isOpen && (await says(page, "is available")), `${width}: the sidebar link on ${from} opens Updates`);
      }
    });

    // ---- Refused, updating, a hub that goes away, failed ----
    hub.runner(intent, { state: "running" });
    await everySize(async (page, width) => {
      await open(page);
      await pressUpdate(page, `${width} refused`);
      await look(page, width, "refused", ["Not updated.", 'A session is running: "Export report" (build).', `Update to ${NEW}`]);
    });
    hub.runner(intent, { state: "paused" });

    releases.held = [];
    await open(pages[1280]);
    await pressUpdate(pages[1280], "1280 updating");
    await everySize(async (page, width) => {
      if (width !== 1280) await open(page);
      await look(page, width, "updating", [`Updating to ${NEW}: downloading (step 1 of 5)`, "New sessions and commands wait until this ends."]);
      check("AC26", (await page.$eval("progress", (p) => p.getAttribute("aria-label"))) === "Update progress" && !(await page.$("#update-install")), `${width} updating: a named progress bar and no button`);
    });
    const port = new URL(hub.origin).port;
    await hub.stop();
    await everySize(async (page, width) => {
      check("AC26", await says(page, "The hub does not answer. This page reconnects by itself."), `${width}: the page says that the hub is away`);
      check("AC26", !(await scrollsSideways(page)), `${width} reconnecting: no sideways scroll`);
      await shot(page, "reconnecting", width);
    });
    releases.held = null;
    const sent = pages[1280].sent.length;
    await hub.serve({ bin, env, port });
    check("AC26", (await says(pages[1280], `Update to ${NEW}`)) && pages[1280].sent.length > sent && !(await pages[1280].$("#update-trouble")), "1280: the page reconnects without a reload or a new sign-in");

    await pressUpdate(pages[1280], "1280 failed");
    await says(pages[1280], "failed.");
    await state("failed", [`The update to ${NEW} failed. Version ${running} is still running.`, "The download does not match its checksum. Press Update to try again.", `Update to ${NEW}`]);

    // ---- Updated ----
    const updated = [`Updated to ${NEW}.`, "Restart open Claude Code sessions, and run dtech-aidlc install in each project.", "Reload this page"];
    if (NEXT) {
      releases.good = true;
      const pid = hub.server.pid;
      await open(pages[375]);
      await open(pages[1280]);
      await pressUpdate(pages[1280], "1280 updated");
      await says(pages[1280], "Updated to", 120000);
      await everySize((page, width) => (width === 1280 ? null : checkNow(page)));
      await everySize((page, width) => look(page, width, "updated", updated));
      check("AC21", hub.server.pid === pid && hub.server.exitCode === null, "the process is the same");
    } else {
      await everySize(async (page, width) => {
        const stop = await page.change("/api/update", (v) => ({ ...v, running: NEW, news: "up_to_date", latest: null, update: { state: "done", to: NEW } }));
        await open(page);
        await look(page, width, "updated", updated, " (canned answer)");
        stop();
      });
    }
    await hub.stop();

    // ---- Installs without a button ----
    const docker = { ...env, DTECH_AIDLC_INSTALL: "docker", AIDLC_PORT: "7499", AIDLC_HUB_DIR: "/repos/my hub" };
    await hub.serve({ env: docker });
    const command = `AIDLC_PORT=7499 AIDLC_HUB_DIR='/repos/my hub' AIDLC_VERSION=${NEW} docker compose -f deploy/compose.yaml up -d --pull always`;
    const words = [`Version ${NEW} is available.`, "This hub runs in Docker", "AIDLC_REPOS", "docker inspect", "Copy command", "Data in the volumes stays."];
    await state("docker", process.arch === "x64" ? [...words, command] : [...words, "deploy/compose.build.yaml"]);
    check("AC25", !(await pages[1280].$("#update-install")), "Docker: no Update button");
    await hub.stop();

    // The real update replaced the programs.
    hub.installed();
    fs.rmSync(path.join(bin, "dtech-aidlc-mcp"));
    await hub.serve({ bin, env });
    await state("other", [`Version ${NEW} is available.`, "This hub cannot update itself.", "Update by hand"]);
  } finally {
    await hub.close();
    releases.server.closeAllConnections();
    releases.server.close();
  }
});

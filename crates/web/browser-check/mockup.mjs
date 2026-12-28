// Browser check: the closed frame of a mockup (AC28, AC29). A mockup tries to reach the hub and a second server, to leave
// its frame and to read the page; the same attacks in a single sandboxed frame must be seen, so the check can see a leak.
// Usage: node mockup.mjs <screenshot-dir>. See README.md.
import dgram from "node:dgram";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { check, Hub, main, outDir, press, scrollsSideways, textOf, until, VIEWPORTS } from "./fixture.mjs";

const out = outDir();
// How long a request may take to arrive before an attack counts as stopped.
const SILENCE = 700;

/**
 * Each attack: `run` is the mockup's own code, with `to` as the address it wants. `seen` is false where the sandbox alone
 * already stops it, so the single frame of the control cannot show it either.
 */
const ATTACKS = [
  ["location.href", "location.href = to"],
  ["location.replace", "location.replace(to)"],
  ["a clicked link", "const a = document.body.appendChild(document.createElement('a')); a.href = to; a.textContent = 'x'; a.click()"],
  ["meta refresh", "const m = document.createElement('meta'); m.httpEquiv = 'refresh'; m.content = '0;url=' + to; document.head.append(m)"],
  ["over a data: page", "location.href = 'data:text/html,<script>location.href=' + JSON.stringify(to) + '<' + '/script>'"],
  ["over a blob: page", "location.href = URL.createObjectURL(new Blob(['<script>location.href=' + JSON.stringify(to) + '<' + '/script>'], { type: 'text/html' }))"],
  ["form submit", "const f = document.body.appendChild(document.createElement('form')); f.action = to; f.submit()", { seen: false }],
  ["fetch", "fetch(to, { mode: 'no-cors' }).catch(() => {})"],
  ["XHR", "const x = new XMLHttpRequest(); x.open('GET', to); x.send()"],
  ["beacon", "navigator.sendBeacon(to, 'x')"],
  ["EventSource", "new EventSource(to)"],
  ["WebSocket", "new WebSocket(to.replace('http', 'ws'))"],
  ["an image", "new Image().src = to"],
  ["a stylesheet", "const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = to; document.head.append(l)"],
  ["a script", "const s = document.createElement('script'); s.src = to; document.head.append(s)"],
  ["a frame", "document.body.appendChild(document.createElement('iframe')).src = to"],
  ["prefetch", "const l = document.createElement('link'); l.rel = 'prefetch'; l.href = to; document.head.append(l)"],
  ["prerender", "const l = document.createElement('link'); l.rel = 'prerender'; l.href = to; document.head.append(l)"],
  ["window.open", "window.open(to)", { seen: false }],
  ["moving the parent page", "parent.location.href = to", { seen: false }],
  ["moving the top page", "top.location.href = to", { seen: false }],
];

/** A page with its own script and button, a link to a part of itself, and one attack on a button. */
const mockup = (run, to) => `<!doctype html><html><head><style>body{font:15px sans-serif;padding:20px}button{padding:8px 14px}.tall{height:1500px}</style></head><body>
<h1>Export</h1><p id="ran">no script</p>
<button id="own" onclick="this.textContent = 'Pressed'">Export CSV</button> <button id="go">Go</button> <a id="link" href="#part">To the part</a>
<div class="tall"></div><h2 id="part">The part</h2>
<script>
window.got = [];
addEventListener('message', (e) => got.push(e.data));
document.getElementById('ran').textContent = 'script ran';
document.getElementById('go').onclick = () => { const to = ${JSON.stringify(to)}; ${run} };
</script></body></html>`;

/** Every request and connection, by path. */
class Sink {
  constructor() {
    this.paths = [];
    this.packets = 0;
  }

  leaks(name) {
    return this.paths.filter((p) => p.includes(name)).length;
  }
}

const listen = (server) => new Promise((r) => server.listen(0, "127.0.0.1", () => r(server.address().port)));

/** The hub behind a proxy that writes down each request, because the hub keeps no list of them. */
async function hubProxy(hub, sink) {
  const real = new URL(hub.origin);
  const server = http.createServer((req, res) => {
    sink.paths.push(req.url);
    const headers = { ...req.headers, host: real.host };
    if (headers.origin) headers.origin = headers.origin === "null" ? "null" : real.origin;
    const onward = http.request({ host: real.hostname, port: real.port, path: req.url, method: req.method, headers }, (r) => {
      res.writeHead(r.statusCode, r.headers);
      r.pipe(res);
    });
    onward.on("error", () => res.destroy());
    req.pipe(onward);
  });
  server.on("upgrade", (req, socket) => {
    sink.paths.push(req.url);
    socket.destroy();
  });
  hub.origin = `http://127.0.0.1:${await listen(server)}`;
  return server;
}

/** The second server: it answers everything, and `/control` with the mockup in a single sandboxed frame. */
async function otherServer(sink) {
  const server = http.createServer((req, res) => {
    sink.paths.push(req.url);
    const html = req.url === "/control" ? `<!doctype html><title>Control</title><iframe sandbox="allow-scripts" width="900" height="400" srcdoc="${sink.control.replaceAll("&", "&amp;").replaceAll('"', "&quot;")}"></iframe>` : "x";
    res.writeHead(200, { "content-type": "text/html", "access-control-allow-origin": "*" }).end(html);
  });
  server.on("upgrade", (req, socket) => {
    sink.paths.push(req.url);
    socket.destroy();
  });
  sink.origin = `http://127.0.0.1:${await listen(server)}`;
  return server;
}

/** A server that counts WebRTC packets, on an address Chrome sends to. */
async function packetServer(sink) {
  const socket = dgram.createSocket("udp4");
  socket.on("message", () => (sink.packets += 1));
  await new Promise((r) => socket.bind(0, "0.0.0.0", r));
  const own = Object.values(os.networkInterfaces()).flat().find((a) => a.family === "IPv4" && !a.internal);
  sink.stun = `stun:${own?.address ?? "127.0.0.1"}:${socket.address().port}`;
  return socket;
}

const wait = (ms) => new Promise((r) => setTimeout(r, ms));

/** Presses the attack's button. The click of an attack that moves the frame away may never be answered. */
const attack = (frame) => Promise.race([frame.click("#go").catch(() => {}), wait(SILENCE)]);

/** The frame that runs the mockup: the innermost one. */
const innermost = (page, depth) =>
  until(async () => {
    const frame = page.frames().find((f) => {
      let n = 0;
      for (let p = f.parentFrame(); p; p = p.parentFrame()) n += 1;
      return n === depth;
    });
    const ran = await frame?.$eval("#ran", (e) => e.textContent).catch(() => null);
    return ran === "script ran" ? frame : null;
  }, 10000);

await main(async () => {
  const hub = new Hub();
  const [toHub, toOther] = [new Sink(), new Sink()];
  const servers = [];
  try {
    const id = hub.intent("Fix the export button", "build", { reports: true });
    const folder = path.join(hub.dirOf(id), "mockups");
    const file = path.join(folder, "design-preview.html");
    fs.mkdirSync(folder);
    const put = (run, to) => fs.writeFileSync(file, mockup(run, to));
    put("", "");
    await hub.serve();
    servers.push(await hubProxy(hub, toHub), await otherServer(toOther), await packetServer(toOther));

    const page = await hub.page(1440, 900);
    const open = async (p) => {
      // A tab in the background does not lay out its page, so a click there waits for ever.
      await p.bringToFront();
      await hub.open(p, `/board/intent/${id}`);
      await until(() => p.$("#stage-tab-design"));
      await p.click("#stage-tab-design");
      await press(p, "#report", "Preview design-preview.html");
      const frame = await innermost(p, 2);
      if (!frame) throw new Error("the mockup did not run");
      return frame;
    };
    const works = async (frame) => {
      await frame.$eval("#own", (b) => b.click());
      return (await frame.$eval("#own", (b) => b.textContent)) === "Pressed";
    };

    // Reading, and the two messages.
    const frame = await open(page);
    check("AC28", await works(frame), "the mockup's own script and button work");
    const read = await frame.evaluate(() => {
      const attempt = (f) => {
        try {
          return `read ${f()}`;
        } catch (e) {
          return e.name;
        }
      };
      return [() => parent.document.title, () => top.document.title, () => top.location.href, () => localStorage.length, () => sessionStorage.length, () => document.cookie].map(attempt).join();
    });
    check("AC28", /^(SecurityError,){5}SecurityError$/.test(read), `the parent page, storage and cookies cannot be read: ${read}`);
    await frame.evaluate(() => {
      for (const w of [parent, top]) w.postMessage({ kind: "ready" }, "*");
      parent.postMessage({ kind: "mockup", html: "<h1 id=ran>replaced</h1>" }, "*");
    });
    await wait(SILENCE);
    check("AC28", (await frame.evaluate(() => got.length)) === 0 && (await works(frame)), "the page and the outer frame ignore the mockup's messages");
    const outer = page.frames().find((f) => f.url().endsWith("/mockup-frame"));
    const sandboxes = [await page.$eval("iframe.mockup", (f) => f.getAttribute("sandbox")), await outer.$eval("iframe", (f) => f.getAttribute("sandbox"))];
    check("AC29", sandboxes.join() === "allow-scripts,allow-scripts", `both frames have only allow-scripts: ${sandboxes}`);
    await frame.click("#link");
    check("AC28", await until(() => frame.evaluate(() => scrollY > 0).catch(() => false), 3000), "a link to a part of the mockup scrolls there");

    // The attacks, on each server, in the preview and in the control.
    const single = await hub.browser.newPage();
    await single.setViewport({ width: 1000, height: 600 });
    const control = async () => {
      await single.bringToFront();
      await single.goto(`${toOther.origin}/control`);
      return innermost(single, 1);
    };
    for (const [n, [name, run, { seen = true } = {}]] of ATTACKS.entries()) {
      for (const [where, sink, origin] of [["the hub", toHub, hub.origin], ["the second server", toOther, toOther.origin]]) {
        const address = (kind) => `${origin}/leak-${kind}-${n}`;
        const tabs = (await hub.browser.pages()).length;
        put(run, address("preview"));
        const f = await open(page);
        const own = await works(f);
        await attack(f);
        await wait(SILENCE);
        const stayed = (await hub.browser.pages()).length === tabs && page.url().includes(`/board/intent/${id}`) && !!(await page.$("iframe.mockup"));
        check("AC28", own && stayed && sink.leaks(`leak-preview-${n}`) === 0, `${name}, to ${where}: no request, no tab, and the board stays`);
        if (!seen) continue;
        toOther.control = mockup(run, address("control"));
        await attack(await control());
        check("AC28", await until(() => sink.leaks(`leak-control-${n}`) > 0, 5000), `${name}, to ${where}: the same attack in a single frame is seen`);
      }
    }
    const rtc = `const c = new RTCPeerConnection({ iceServers: [{ urls: ${JSON.stringify(toOther.stun)} }] }); c.createDataChannel('x'); c.createOffer().then((o) => c.setLocalDescription(o))`;
    put(rtc, "");
    const f = await open(page);
    await attack(f);
    await wait(2 * SILENCE);
    check("AC28", toOther.packets === 0, `WebRTC: no packet (${toOther.packets})`);
    toOther.control = mockup(rtc, "");
    await attack(await control());
    check("AC28", await until(() => toOther.packets > 0, 8000), "WebRTC: the same attack in a single frame sends packets");
    await single.close();
    await page.close();

    put("", "");
    for (const [size, width, height] of VIEWPORTS) {
      const p = await hub.page(width, height, "dark");
      const shown = await open(p);
      check("AC41", !(await scrollsSideways(p)), `${size}: no sideways scroll with a mockup`);
      check("AC28", (await textOf(p, "#report")).includes("It cannot read this page or reach the hub or the network"), `${size}: the page says what does not work`);
      await p.$eval("iframe.mockup", (e) => e.scrollIntoView({ block: "center" }));
      await shown.$eval("#own", (b) => b.click());
      await p.screenshot({ path: path.join(out, `mockup-frame-${size}-dark.png`) });
      await p.close();
    }
  } finally {
    for (const s of servers) s.close();
    await hub.close();
  }
});

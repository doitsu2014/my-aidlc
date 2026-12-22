// Browser check: the logo on every hub page (AC30), in both themes, at 1440 px and in the open 375 px drawer.
// Usage: node logo.mjs <screenshot-dir>. See README.md.
import path from "node:path";
import { check, Hub, main, outDir, until, VIEWPORTS } from "./fixture.mjs";

const out = outDir();

/** How wide the logo is drawn, or why a person does not see it. */
const look = (page) =>
  page.evaluate(() => {
    const logo = document.querySelector("#sidebar svg.logo");
    if (!logo) return "missing";
    const box = logo.getBoundingClientRect();
    if (!logo.checkVisibility({ visibilityProperty: true, opacityProperty: true })) return "hidden";
    if (box.left < 0 || box.top < 0 || box.right > innerWidth || box.bottom > innerHeight) return "off screen";
    const at = [0.3, 0.5, 0.7].flatMap((x) => [0.3, 0.5, 0.7].map((y) => document.elementFromPoint(box.left + box.width * x, box.top + box.height * y)));
    if (!at.every((e) => logo.contains(e))) return "covered";
    const drawn = [...logo.querySelectorAll("rect, circle, ellipse, path, line")].filter((s) => s.getBoundingClientRect().width > 0);
    return drawn.length > 30 ? box.width : `only ${drawn.length} shapes`;
  });

await main(async () => {
  const hub = new Hub();
  try {
    hub.cli(["task", "new", "Clean up the orders page"]);
    const id = hub.intent("Fix the login loop", "build");
    const routes = ["/", "/monitor", "/settings", "/board", "/board/task/t-0001", `/board/intent/${id}`, "/board/extensions"];
    await hub.serve();
    for (const [name, width, height] of VIEWPORTS) {
      const page = await hub.page(width, height);
      const openDrawer = async () => {
        if (width >= 1024) return;
        await page.click("#nav-open");
        // The drawer slides in.
        await until(() => page.$eval("#sidebar", (s) => s.getBoundingClientRect().left === 0));
      };
      for (const theme of ["dark", "light"]) {
        await hub.open(page, "/monitor");
        await openDrawer();
        await page.click(`#theme-${theme}`);
        for (const route of routes) {
          await hub.open(page, route);
          await openDrawer();
          const shown = await page.$eval("html", (h) => (h.dataset.theme === "light" ? "light" : "dark"));
          const seen = await look(page);
          check("AC30", shown === theme && seen >= 24, `${name} ${theme} ${route.replace(id, "<id>")}: the logo is visible, ${seen} px`);
          if (route === "/monitor") await page.screenshot({ path: path.join(out, `logo-${name}-${theme}.png`) });
        }
      }
      check("AC30", page.problems.length === 0, `${name}: no policy message or script error ${page.problems.join("; ")}`);
      await page.close();
    }
  } finally {
    await hub.close();
  }
});

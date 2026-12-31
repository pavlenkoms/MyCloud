import { chromium } from "playwright";
import assert from "node:assert/strict";
const browser = await chromium.launch({ channel: "chrome", headless: true });
const page = await browser.newPage({ viewport: { width: 1150, height: 620 } });
page.setDefaultTimeout(12000);
const errors = [];
page.on("pageerror", (err) => errors.push(err.message));
try {
  await page.addInitScript(() => {
    const real = window.fetch;
    window.traces = [];
    window.fetch = async (url, options) => {
      if (url === "/api/thumbs") {
        const paths = JSON.parse(options.body).map((i) => i.path);
        if (paths.some((p) => p.startsWith("previews/"))) {
          const top = document
            .querySelector("main")
            .getBoundingClientRect().top;
          const bottom = document
            .querySelector("#pager")
            .getBoundingClientRect().top;
          const order = [[], [], []];
          for (const img of document.querySelectorAll(
            "#list img[data-preview]",
          )) {
            if (img.classList.contains("ready") || img.hidden) continue;
            const rect = img.parentElement.getBoundingClientRect();
            order[rect.bottom <= top ? 2 : rect.top >= bottom ? 1 : 0].push(
              JSON.parse(img.dataset.preview).path,
            );
          }
          const phase = order.findIndex((g) => g.length);
          const trace = {
            paths,
            phase,
            eligible: order[phase],
            canceled: false,
          };
          window.traces.push(trace);
          options.signal.addEventListener("abort", () => {
            trace.canceled = true;
          });
          // Stop the first wave to force a scroll during outstanding work.
          if (!window.release)
            await new Promise((resolve) => {
              const timer = setInterval(() => {
                if (window.release || options.signal.aborted) {
                  clearInterval(timer);
                  resolve();
                }
              }, 15);
            });
        }
      }
      return real(url, options);
    };
  });
  await page.goto(process.argv[2]);
  await page.fill("#pass", process.argv[3]);
  await page.click("#login .primary");
  await page.click('.name[title="previews"]');
  await page.waitForFunction(() => window.traces.length > 0);
  await page.evaluate(() => (document.querySelector("main").scrollTop = 3400));
  await page.waitForFunction(
    () =>
      window.traces.some((t) => t.canceled) &&
      window.traces.some((t) => t.paths.some((p) => p.includes("p05"))),
  );
  await page.evaluate(() => (window.release = true));
  const full = () =>
    page.waitForFunction(
      () => document.querySelectorAll("#list img.ready").length === 100,
    );
  await full();
  const traces = await page.evaluate(() =>
    window.traces.filter((t) => !t.canceled),
  );
  for (const t of traces)
    assert.ok(
      t.paths.every((p) => t.eligible.includes(p)),
      JSON.stringify(t),
    );
  assert.deepEqual([...new Set(traces.map((t) => t.phase))], [0, 1, 2]);
  assert.equal(new Set(traces.flatMap((t) => t.paths)).size, 100);
  assert.ok(!traces.flatMap((t) => t.paths).includes("previews/p100.jpg"));
  await page.evaluate(() => (window.traces = []));
  await page.click("#layout");
  await page.click('[data-sort="name"]');
  await page.waitForFunction(
    () => document.querySelector(".name")?.title === "previews/p100.jpg",
  );
  await full();
  const descending = await page.evaluate(() =>
    window.traces.filter((t) => !t.canceled).flatMap((t) => t.paths),
  );
  assert.deepEqual(
    descending,
    Array.from(
      { length: 100 },
      (_, i) => "previews/p" + String(100 - i).padStart(3, "0") + ".jpg",
    ),
  );
  await page.click("#next");
  await page.waitForFunction(
    () => document.querySelectorAll("#list img.ready").length === 1,
  );
  assert.equal(
    await page.locator(".name").getAttribute("title"),
    "previews/p000.jpg",
  );
  assert.deepEqual(errors, []);
  console.log(
    "Visible first, scroll reprioritization, tail then wrap, descending grid and page boundary OK",
  );
} finally {
  await browser.close();
}

import { chromium } from "playwright";
import assert from "node:assert/strict";
const browser = await chromium.launch({ channel: "chrome", headless: true });
const page = await browser.newPage({ viewport: { width: 1150, height: 620 } });
page.setDefaultTimeout(12000);
const errors = [];
const requests = [];
page.on("request", (r) => {
  const url = new URL(r.url());
  if (url.pathname === "/api/thumbs")
    requests.push(...r.postDataJSON().map((f) => f.path));
  if (url.pathname === "/api/thumb")
    requests.push(url.searchParams.get("path"));
  if (
    url.pathname === "/api/files" &&
    url.searchParams.get("path") === "previews"
  )
    requests.push("offset=" + url.searchParams.get("offset"));
});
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
          if (window.partial && window.traces.length === 1) {
            // Expose one complete, real server frame, then stall the stream.
            const bytes = await (await real(url, options)).arrayBuffer();
            const header = new DataView(bytes);
            window.painted = paths[header.getUint8(0)];
            return new Response(
              new ReadableStream({
                start(controller) {
                  controller.enqueue(
                    new Uint8Array(bytes, 0, 7 + header.getUint32(3)),
                  );
                  options.signal.addEventListener("abort", () =>
                    controller.error(options.signal.reason),
                  );
                },
              }),
            );
          }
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
  const filename = (n) => "previews/p" + String(n).padStart(3, "0") + ".jpg";
  const loaded = (n) =>
    page.waitForFunction(
      (n) => document.querySelectorAll("#list img.ready").length === n,
      n,
    );
  async function checkOrder(desc) {
    await page.waitForFunction(() => window.traces.length > 0);
    if (!desc) {
      // Move only the first item of a four-frame stream out of view.
      await page.evaluate(() => {
        const main = document.querySelector("main");
        const box = document
          .querySelector("#list img[data-preview]")
          .parentElement.getBoundingClientRect();
        main.scrollTop += box.bottom - main.getBoundingClientRect().top + 2;
      });
      await page.waitForFunction(
        () =>
          window.traces[0].canceled &&
          window.traces.some(
            (t) => !t.canceled && t.paths[0] === "previews/p001.jpg",
          ),
      );
    }
    await page.evaluate(() => {
      const main = document.querySelector("main");
      main.scrollTop = (main.scrollHeight - main.clientHeight) / 2;
    });
    await page.waitForFunction(() =>
      window.traces.some(
        (t) => !t.canceled && t.paths.some((p) => /p0[45]/.test(p)),
      ),
    );
    await page.evaluate(() => (window.release = true));
    await loaded(100);
    const all = await page.evaluate(() => window.traces);
    const traces = all.filter((t) => !t.canceled);
    const paths = traces.flatMap((t) => t.paths);
    const order = Array.from({ length: 100 }, (_, i) =>
      filename(desc ? 100 - i : i),
    );
    for (const t of traces) {
      assert.ok(
        t.paths.length <= 4 && t.paths.every((p) => t.eligible.includes(p)),
        JSON.stringify(t),
      );
    }
    assert.deepEqual([...new Set(traces.map((t) => t.phase))], [0, 1, 2]);
    const start = order.indexOf(paths[0]);
    assert.ok(start > 0);
    assert.deepEqual(paths, [...order.slice(start), ...order.slice(0, start)]);
    const excluded = filename(desc ? 0 : 100);
    assert.ok(!all.some((t) => t.paths.includes(excluded)));
    assert.ok(!requests.includes(excluded) && !requests.includes("offset=100"));
    console.log(
      JSON.stringify({
        desc,
        first: paths[0],
        last: paths.at(-1),
        phases: [0, 1, 2].map(
          (n) =>
            traces.filter((t) => t.phase === n).flatMap((t) => t.paths).length,
        ),
        canceled: all.length - traces.length,
        excluded,
      }),
    );
    requests.length = 0;
    await page.click("#next");
    await loaded(1);
    assert.deepEqual(requests, ["offset=100", excluded]);
    assert.equal(await page.locator(".name").getAttribute("title"), excluded);
  }
  await checkOrder(false);
  await page.evaluate(() => {
    window.release = false;
    window.traces = [];
  });
  await page.click("#prev");
  await page.waitForFunction(() => window.traces.length > 0);
  // Sort while requests are outstanding. Cancellation precedes the debounce.
  assert(
    await page.evaluate(() => {
      document.querySelector('[data-sort="name"]').click();
      const canceled = window.traces.every((t) => t.canceled);
      window.traces = [];
      return canceled;
    }),
  );
  requests.length = 0;
  await page.click("#layout");
  await page.waitForFunction(
    () => document.querySelector(".name")?.title === "previews/p100.jpg",
  );
  await checkOrder(true);
  await page.evaluate(() => {
    window.partial = true;
    window.release = false;
    window.traces = [];
  });
  requests.length = 0;
  await page.click("#prev");
  await loaded(1);
  await page.waitForFunction(
    () =>
      window.painted &&
      document.querySelectorAll("#list img.ready").length === 1,
  );
  await page.evaluate(() => {
    const main = document.querySelector("main");
    main.scrollTop = main.scrollHeight / 2;
  });
  await page.waitForFunction(() => window.traces[0].canceled);
  await page.evaluate(() => (window.release = true));
  await loaded(100);
  const painted = await page.evaluate(() => window.painted);
  assert.equal(requests.filter((path) => path === painted).length, 1);
  assert(!requests.includes(filename(0)));
  await page.click("#next");
  await page.waitForFunction(
    () => document.querySelector(".name")?.title === "previews/p000.jpg",
  );
  await page.click(".name");
  await page.getByText("Дата съёмки неизвестна", { exact: true }).waitFor();
  assert.deepEqual(errors, []);
  console.log(
    "Visible first, scroll reprioritization, tail then wrap, descending grid and page boundary OK",
  );
} finally {
  await browser.close();
}

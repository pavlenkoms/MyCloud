import { chromium } from "playwright";
import assert from "node:assert/strict";
const browser = await chromium.launch({ channel: "chrome" });
const page = await browser.newPage({ viewport: { width: 1150, height: 620 } });
const errors = [];
page.on("pageerror", (err) => errors.push(err));
page.setDefaultTimeout(6000);
const name = (i) => "large/" + String(i).padStart(5, "0") + ".txt";
async function scan(start, step = 1) {
  const result = await page.evaluate(async () => {
    const main = document.querySelector("main"),
      list = document.querySelector("#list");
    const seen = new Set();
    let peak = 0,
      nodes = 0;
    const frame = () =>
      new Promise((resolve) =>
        requestAnimationFrame(() => requestAnimationFrame(resolve)),
      );
    main.scrollTop = 0;
    await frame();
    const height = list.offsetHeight;
    if (
      !list.classList.contains("grid") &&
      getComputedStyle(list).gridTemplateColumns.includes(" ")
    )
      throw Error("list retained grid columns");
    for (;;) {
      const names = Array.from(list.querySelectorAll(".name"), (n) => n.title);
      if (
        names.length !== new Set(names).size ||
        height !== list.offsetHeight ||
        !names.length
      )
        throw Error("duplicate or unstable layout");
      peak = Math.max(peak, names.length);
      nodes = Math.max(nodes, list.querySelectorAll("*").length);
      for (const n of names) seen.add(n);
      const before = main.scrollTop;
      main.scrollTop += Math.floor(main.clientHeight * 0.65);
      if (main.scrollTop === before) break;
      await frame();
    }
    return {
      names: [...seen],
      peak,
      nodes,
      overflow: main.scrollWidth - main.clientWidth,
    };
  });
  console.log(start, step, result.peak, result.nodes, result.overflow);
  assert.deepEqual(
    result.names,
    Array.from({ length: 100 }, (_, i) => name(start + step * i)),
  );
  assert.ok(result.peak <= 40 && result.nodes <= 700 && result.overflow <= 1);
}
try {
  await page.goto(process.argv[2]);
  await page.fill("#pass", process.argv[3]);
  await page.click("#login button[type=submit],#login button:not([id])");
  await page.click('.name[title="large"]');
  await page.getByText("1–100 из 100000", { exact: true }).waitFor();
  const first = page.locator("#list .name").first();
  await first.focus();
  await page.keyboard.press("End");
  assert.equal(
    await page.evaluate(() => document.activeElement.title),
    name(99),
  );
  await page.keyboard.press("ArrowUp");
  assert.equal(
    await page.evaluate(() => document.activeElement.title),
    name(98),
  );
  await page.locator("main").evaluate((m) => (m.scrollTop = 0));
  await page.waitForSelector('[data-index="0"]');
  assert.equal(
    await page.evaluate(() => document.activeElement.title),
    name(98),
  );
  await page.keyboard.press("Home");
  await page.check("#all");
  await page.getByText("Выбрано: 100", { exact: true }).waitFor();
  await page.getByText("785 Б", { exact: true }).waitFor();
  await scan(0);
  assert.ok(await page.isChecked('[data-index="99"] input'));
  await page.uncheck('[data-index="99"] input');
  await page.getByText("Выбрано: 99", { exact: true }).waitFor();
  await page.click("#next");
  await page.getByText("101–200 из 100000", { exact: true }).waitFor();
  assert.ok(await page.isHidden("#bulk"));
  await scan(100);
  await page.fill("#pageNumber", "501");
  await page.press("#pageNumber", "Enter");
  await page.getByText("50001–50100 из 100000", { exact: true }).waitFor();
  await page.click("#layout");
  await first.focus();
  const columns = await page
    .locator("#list")
    .evaluate(
      (list) => getComputedStyle(list).gridTemplateColumns.split(" ").length,
    );
  await page.keyboard.press("ArrowDown");
  assert.equal(
    await page.evaluate(() => document.activeElement.title),
    name(50000 + columns),
  );
  await page.keyboard.press("ArrowRight");
  assert.equal(
    await page.evaluate(() => document.activeElement.title),
    name(50001 + columns),
  );
  await page.keyboard.press("Home");
  await page.locator("#layout").focus();
  await scan(50000);
  await page.click('[data-sort="name"]');
  await page.waitForSelector('[title="large/99999.txt"]');
  await scan(99999, -1);
  await page.setViewportSize({ width: 390, height: 770 });
  await page.click('[aria-label="Страница 1000"]');
  await page.getByText("99901–100000 из 100000", { exact: true }).waitFor();
  await scan(99, -1);
  await page.click("#layout");
  await scan(99, -1);
  assert.deepEqual(errors, []);
} finally {
  await browser.close();
}

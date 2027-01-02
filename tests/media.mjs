import { chromium } from "playwright";
import assert from "node:assert/strict";
const browser = await chromium.launch({ channel: "chrome", headless: true });
const page = await browser.newPage();
page.setDefaultTimeout(6000);
const errors = [];
page.on("pageerror", (err) => errors.push(err));
try {
  await page.goto(process.argv[2]);
  await page.fill("#pass", process.argv[3]);
  await page.click("#login button[type=submit],#login button:not([id])");
  await page.waitForFunction(
    () => document.querySelectorAll(".filePreview img.ready").length === 2,
  );
  assert.equal(await page.locator(".movie img.ready").count(), 1);
  const thumb = page.locator('.name[title="pic.jpg"] img');
  assert.equal((await thumb.boundingBox()).width, 44);
  await page.click("#layout");
  assert.ok((await thumb.boundingBox()).width > 100);
  await page.click("#layout");
  await thumb.click();
  await page.getByText("Снято 17.04.2025 в 12:45", { exact: true }).waitFor();
  await page.keyboard.press("Escape");
  await page.click('.name[title="pages"]');
  await page.getByText("1–100 из 905", { exact: true }).waitFor();
  await page.setViewportSize({ width: 1150, height: 430 });
  const scroll = await page.evaluate(() => {
    const side = document.querySelector("aside"),
      main = document.querySelector("main");
    main.scrollTop = 850;
    const before = side.scrollTop;
    side.scrollTop = 100;
    return [before, side.scrollTop, main.scrollTop, window.scrollY];
  });
  assert.deepEqual(scroll, [0, 100, 850, 0]);
  await page.click('[aria-label="Страница 3"]');
  await page.getByText("201–300 из 905", { exact: true }).waitFor();
  assert.equal(await page.locator("main").evaluate((m) => m.scrollTop), 0);
  assert.equal(await page.locator("aside").evaluate((m) => m.scrollTop), 100);
  await page.fill("#pageNumber", "10");
  await page.press("#pageNumber", "Enter");
  await page.getByText("901–905 из 905", { exact: true }).waitFor();
  assert.equal(await page.locator("#list .row").count(), 5);
  assert.equal(await page.isDisabled("#next"), true);
  await page.setViewportSize({ width: 390, height: 770 });
  assert.ok(
    await page.locator("main").evaluate((m) => m.clientWidth >= m.scrollWidth),
  );
  await page.click('[aria-label="Страница 1"]');
  await page.getByText("1–100 из 905", { exact: true }).waitFor();
  await page.fill("#search", "doc080");
  await page.getByText("1–10 из 10", { exact: true }).waitFor();
  assert.equal(await page.isHidden("#pagination"), true);
  console.log(
    "File and grid thumbnails, independent scrolling, pagination, mobile and filters OK",
  );
  await page.setViewportSize({ width: 1280, height: 720 });
  await page.click('[data-view="photos"]');
  await page.waitForFunction(
    () =>
      document.querySelectorAll(".tile img").length === 2 &&
      [...document.querySelectorAll(".tile img")].every((i) => i.naturalWidth),
  );
  const photo = page.locator('.tile[title="pic.jpg"]');
  const width = (await photo.boundingBox()).width;
  await page.locator("#density").press("End");
  assert.notEqual((await photo.boundingBox()).width, width);
  await page.hover('.tile[title="clip.mp4"]');
  await page.waitForFunction(
    () => document.querySelector(".tile video")?.currentTime > 0,
  );
  await photo.click();
  await page.waitForFunction(
    () => document.querySelector("article img")?.naturalWidth,
  );
  await page.getByText("Снято 17.04.2025 в 12:45", { exact: true }).waitFor();
  await page.keyboard.press("ArrowRight");
  assert.equal(await page.locator("#viewer .capture").count(), 0);
  await page.waitForFunction(
    () => document.querySelector("article video")?.readyState >= 2,
  );
  await page.keyboard.press("Escape");
  await page.locator("#viewer").waitFor({ state: "hidden" });
  await page.fill("#taken", "2025-04-17");
  await page.waitForFunction(
    () => document.querySelectorAll(".tile").length === 1,
  );
  await page.fill("#search", "paris");
  await page.click("#mapToggle");
  await page.locator("#map button[title*=Paris]").waitFor();
  await page.evaluate(async () => {
    (await import("/app.js")).registerViewer("image/jpeg", () => {
      const p = document.createElement("p");
      p.textContent = "custom";
      return p;
    });
  });
  await page.click("#map button");
  await page.getByText("custom", { exact: true }).waitFor();
  assert.deepEqual(errors, []);
  console.log(
    "Gallery, density, hover, viewer, date, place, map and MIME plugin OK",
  );
} finally {
  await browser.close();
}

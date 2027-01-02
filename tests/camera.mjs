import { chromium } from "playwright";
import assert from "node:assert/strict";
const browser = await chromium.launch({ channel: "chrome" });
const page = await browser.newPage();
const errors = [];
page.on("pageerror", (err) => errors.push(err));
page.setDefaultTimeout(15000);
try {
  await page.goto(process.argv[2]);
  await page.fill("#pass", process.argv[3]);
  await page.click("#login button[type=submit],#login button:not([id])");
  await page.click('.name[title="photo.dng"] img.ready');
  await page.waitForFunction(
    () => document.querySelector("article img")?.naturalHeight === 480,
  );
  assert.match(await page.getAttribute("article img", "src"), /\/api\/thumb\?/);
  await page.keyboard.press("Escape");
  await page.locator("#viewer").waitFor({ state: "hidden" });
  await page.setViewportSize({ width: 390, height: 770 });
  await page.click('[data-view="photos"]');
  await page.click('.tile[title="rotated.heif"]');
  await page.waitForFunction(
    () => document.querySelector("article img")?.naturalWidth === 270,
  );
  await page.keyboard.press("Escape");
  await page.locator("#viewer").waitFor({ state: "hidden" });
  await page.click('.tile[title="unknown.cr3"]');
  await page
    .getByText("Предпросмотр недоступен. Скачайте оригинал для открытия.")
    .waitFor();
  const download = page.waitForEvent("download");
  await page.click("#viewer a");
  assert.equal((await download).suggestedFilename(), "unknown.cr3");
  assert.deepEqual(errors, []);
  console.log("Chrome file and gallery previews, mobile fallback download OK");
} finally {
  await browser.close();
}

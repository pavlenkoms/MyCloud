import { chromium } from "playwright";
import assert from "node:assert/strict";
const browser = await chromium.launch({ channel: "chrome" });
const page = await browser.newPage({ viewport: { width: 1150, height: 620 } });
const errors = [];
page.on("pageerror", (err) => errors.push(err));
page.setDefaultTimeout(10000);
try {
  await page.goto(process.argv[2]);
  await page.fill("#pass", process.argv[3]);
  await page.click("#login button[type=submit],#login button:not([id])");
  await page.click('[data-view="photos"]');
  const clip = page.locator('.windowed .tile[title="new.mp4"]');
  await clip.hover();
  await page.waitForFunction(
    () => document.querySelector(".tile video")?.currentTime > 0,
  );
  const player = await clip.locator("video").elementHandle();
  const main = page.locator("main");
  await main.evaluate((m) => (m.scrollTop = m.scrollHeight));
  await clip.waitFor({ state: "detached" });
  assert.ok(await player.evaluate((v) => !v.hasAttribute("src")));
  await page.waitForFunction(
    () => document.querySelector('[data-index="99"] img.ready')?.naturalWidth,
  );
  await main.evaluate((m) => (m.scrollTop = 0));
  await clip.waitFor();
  await page.locator("#density").press("End");
  await clip.focus();
  await page.keyboard.press("End");
  assert.equal(
    await page.evaluate(() => document.activeElement.dataset.index),
    "99",
  );
  await page.waitForFunction(
    () => document.querySelector('[data-index="99"] img.ready')?.naturalWidth,
  );
  await page.keyboard.press("Home");
  await clip.hover();
  await page.waitForFunction(
    () => document.querySelector(".tile video")?.currentTime > 0,
  );
  assert.deepEqual(errors, []);
  console.log(
    "Virtual gallery resize, poster reuse, hover release and replay OK",
  );
} finally {
  await browser.close();
}

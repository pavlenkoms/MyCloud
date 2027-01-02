import { chromium } from "playwright";
import assert from "node:assert/strict";
const browser = await chromium.launch({ channel: "chrome" });
const page = await browser.newPage();
page.setDefaultTimeout(10000);
const errors = [];
page.on("pageerror", (err) => errors.push(err));
try {
  await page.goto(process.argv[2]);
  await page.fill("#pass", process.argv[3]);
  await page.click("#login button[type=submit],#login button:not([id])");
  await page.click("#dupeOpen");
  const source = page.getByRole("button", { name: "archive/source.txt" });
  await source.waitFor();
  assert.equal(await page.locator("#dupeResults section").count(), 2);
  assert.ok(
    !(await page.locator("#dupeResults").innerText()).includes("different"),
  );
  await source.click();
  await page.locator("#viewer iframe").waitFor();
  await page.keyboard.press("Escape");
  await page.locator("#viewer").waitFor({ state: "hidden" });
  await page.click("#dupeStart");
  await source.waitFor();
  await page.click("#dupeClose");
  await page.setViewportSize({ width: 390, height: 770 });
  await page.click("#dupeOpen");
  await source.waitFor();
  assert.ok(
    await page
      .locator("#duplicates")
      .evaluate((d) => d.scrollWidth <= d.clientWidth + 1),
  );
  assert.equal(await page.locator("#dupeResults a").count(), 4);
  assert.equal(
    await page.getByRole("button", { name: "Удалить", exact: true }).count(),
    0,
  );
  await page.getByRole("button", { name: "Очистить список" }).click();
  await page.getByRole("button", { name: "Начать поиск" }).waitFor();
  assert.equal(await page.locator("#dupeResults section").count(), 0);
  await page.click("#dupeStart");
  await page.click("#dupeClose");
  await page.click("#dupeOpen");
  await source.waitFor();
  await page.click("#dupeClose");
  assert.deepEqual(errors, []);
  console.log(
    "Chrome duplicate review, preview, rescan, mobile and no delete action OK",
  );
} finally {
  await browser.close();
}

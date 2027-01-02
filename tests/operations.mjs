import { chromium } from "playwright";
import assert from "node:assert/strict";
const browser = await chromium.launch({ channel: "chrome" });
try {
  const page = await browser.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.setDefaultTimeout(7500);
  const click = (name) =>
    page.getByRole("button", { name, exact: true }).click();
  await page.goto(process.argv[2]);
  await page.fill("#username", "admin");
  await page.fill("#pass", "fake-test-password");
  await click("Войти");
  await click("Учётная запись");
  await page.route("**/api/operations", async (route) => {
    const response = await route.fetch();
    const data = await response.json();
    data.samples = [
      { at: data.now - 10, cpu: 1, rss: 8000, io: null, queue: 0 },
    ];
    await route.fulfill({ response, json: data });
  });
  await click("Состояние сервера");
  await page.getByText("Нет свежих данных").waitFor();
  assert.equal(
    await page
      .locator(".metricChart strong")
      .filter({ hasText: "Нет данных" })
      .count(),
    2,
  );
  assert.equal(await page.locator("canvas").count(), 5);
  await page.route("**/api/index-retry", async (route) => {
    const response = await route.fetch();
    const duplicate = await route.fetch();
    assert.equal(response.status(), 202);
    assert.equal(duplicate.status(), 409);
    await route.fulfill({ response });
  });
  await click("Повторить индексацию");
  await page.getByText("Повтор поставлен в очередь").waitFor();
  await page.setViewportSize({ width: 375, height: 720 });
  await click("Старее");
  await page.getByText("Стр. 2").waitFor();
  await click("Новее");
  await page.getByText("Стр. 1").waitFor();
  await page.getByText("Индексатор · Ожидание").waitFor();
  assert(
    await page
      .locator("#modal")
      .evaluate((e) => e.scrollWidth <= e.clientWidth),
  );
  assert.deepEqual(errors, []);
  console.log(
    "Chrome stale samples, missing disk, real failed scan retry, duplicate rejection, mobile audit paging OK",
  );
} finally {
  await browser.close();
}

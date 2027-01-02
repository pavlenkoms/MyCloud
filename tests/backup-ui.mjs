import { chromium } from "playwright";
import assert from "node:assert/strict";
const browser = await chromium.launch({ channel: "chrome" });
try {
  const page = await browser.newPage();
  page.setDefaultTimeout(6000);
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  const click = (name) =>
    page.getByRole("button", { name, exact: true }).click();
  async function login(name) {
    await page.goto(process.argv[2]);
    await page.fill("#username", name);
    await page.fill("#pass", "fake-test-password");
    await click("Войти");
    await click("Учётная запись");
  }
  async function editor() {
    await click("Резервное копирование");
    await page.locator(".backupPanel").waitFor();
    assert(
      await page
        .locator("#modal")
        .evaluate((e) => e.scrollWidth <= e.clientWidth),
    );
  }
  await login("admin");
  await editor();
  const utc = page.getByLabel("Ежедневно, UTC");
  const toggle = page.getByRole("switch");
  assert.equal(await utc.inputValue(), "04:30");
  await toggle.check();
  await page.locator("#modal .primary").click();
  assert(
    await page
      .getByLabel("Папка для резервных копий")
      .evaluate((e) => !e.validity.valid),
  );
  await toggle.uncheck();
  const mode = page.getByLabel("Инкрементные копии");
  assert.equal(await mode.isChecked(), false);
  await mode.check();
  await utc.fill("02:15");
  await page.getByLabel("Лимит простоя").fill("180");
  await page.getByLabel("Свободный резерв").fill("2");
  const path = page.getByLabel("Папка для резервных копий");
  await path.fill("/absent/target");
  await page.locator("#modal .primary").click();
  await page.locator(".backupPanel small").waitFor();
  await path.fill("");
  await page.locator("#modal .primary").click();
  await page.waitForSelector("#modal", { state: "hidden" });
  await page.reload();
  await page.setViewportSize({ width: 375, height: 720 });
  await click("Учётная запись");
  await editor();
  assert.equal(await utc.inputValue(), "02:15");
  assert.equal(await toggle.isChecked(), false);
  assert.equal(await mode.isChecked(), true);
  assert.equal(await page.getByLabel("Свободный резерв").inputValue(), "2");
  await page.getByLabel("Всего попыток").fill("99");
  await page.locator("#modal button[value=cancel]").click();
  await page.waitForSelector("#modal", { state: "hidden" });
  await page.context().clearCookies();
  await login("alice");
  await page.getByText("Сменить пароль", { exact: true }).waitFor();
  assert.equal(
    await page.getByText("Резервное копирование", { exact: true }).count(),
    0,
  );
  assert.deepEqual(errors, []);
  console.log(
    "Desktop and mobile backup GUI, save, reopen, cancel, validation and role visibility OK",
  );
} finally {
  await browser.close();
}

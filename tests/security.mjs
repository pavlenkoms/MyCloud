import { chromium } from "playwright";
import assert from "node:assert/strict";
const browser = await chromium.launch({ channel: "chrome" });
try {
  const page = await browser.newPage();
  page.setDefaultTimeout(8000);
  const click = (name) =>
    page.getByRole("button", { name, exact: true }).click();
  await page.goto(process.argv[2]);
  await page.fill("#username", "browser");
  await page.fill("#pass", "fake-test-password");
  await click("Войти");
  await click("Учётная запись");
  await click("Коды и устройства");
  await click("Выпустить 10 кодов");
  await page.getByLabel("Текущий пароль").fill("fake-test-password");
  await click("Подтвердить");
  const area = page.locator("#modal textarea");
  const codes = (await area.inputValue()).split("\n");
  assert.equal(codes.length, 10);
  // The dialog becomes hidden before its queued close event clears the codes.
  await page.locator("#modal").evaluate((dialog) => {
    dialog.addEventListener("close", () => (dialog.dataset.closed = "yes"), {
      once: true,
    });
  });
  await page.keyboard.press("Escape");
  await page.locator("#modal").waitFor({ state: "hidden" });
  await page.locator('#modal[data-closed="yes"]').waitFor({ state: "attached" });
  assert.ok((await area.inputValue()) === "", "Recovery codes still present");
  await page.click("#logout");
  await page.setViewportSize({ width: 390, height: 780 });
  await click("Забыли пароль?");
  const fields = page.locator("#fields input");
  for (const [i, value] of [
    "browser",
    codes[0],
    "",
    "new-password-user",
    "new-password-user",
  ].entries())
    await fields.nth(i).fill(value);
  await click("Сбросить пароль");
  await page.getByText(/Пароль изменён/).waitFor();
  await page.fill("#pass", "new-password-user");
  await click("Войти");
  await click("Учётная запись");
  await click("Коды и устройства");
  await page.getByText(/Осталось резервных кодов: 0/).waitFor();
  console.log("Desktop issuance, clear on close, mobile reset and login OK");
} finally {
  await browser.close();
}

import { chromium } from "playwright";
const browser = await chromium.launch({ channel: "chrome" });
try {
  const page = await browser.newPage();
  page.setDefaultTimeout(5000);
  const click = (name) =>
    page.getByRole("button", { name, exact: true }).click();
  async function login(password) {
    await page.fill("#username", "bob");
    await page.fill("#pass", password);
    await click("Войти");
    await click("Учётная запись");
    await click("Сменить пароль");
  }
  await page.goto(process.argv[2]);
  await login("fake-test-password");
  const next = "new-password-fixture";
  await page.getByLabel("Текущий пароль").fill("fake-test-password");
  await page.getByLabel("Новый пароль (").fill(next);
  const repeat = page.getByLabel("Повторите новый пароль");
  await repeat.fill("different");
  await page.locator("#modal .primary").click();
  await page.getByText("Пароли не совпадают").waitFor();
  await repeat.fill(next);
  await repeat.press("Enter");
  await page.waitForSelector("#gate");
  await login(next);
  await page.locator("#modal button[value=cancel]").click();
  await page.waitForSelector("#modal", { state: "hidden" });
  console.log("Password UI and re-login OK");
} finally {
  await browser.close();
}

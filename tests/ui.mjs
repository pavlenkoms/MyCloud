import { chromium } from "playwright";
import assert from "node:assert/strict";
const browser = await chromium.launch({ channel: "chrome", headless: true });
const page = await browser.newPage();
const errors = [];
page.on("pageerror", (err) => errors.push(err));
page.setDefaultTimeout(5000);
const click = (label) =>
  page.getByRole("button", { name: label, exact: true }).click();
const row = (name) => page.locator("#list .row").filter({ hasText: name });
const menu = async (name, item) => {
  await row(name).click({ button: "right" });
  await page.locator("#menu").getByText(item, { exact: true }).click();
};
try {
  await page.goto(process.argv[2]);
  await page.fill("#pass", "test-fixture-only");
  await click("Войти");
  await click("Учётная запись");
  await click("Выпустить токен WebDAV");
  await page.fill("#fields input", "test-client");
  await click("Выпустить");
  const token = await page.inputValue("#fields textarea");
  assert.equal(token.split(".").length, 3);
  await page.locator("#modal").getByText("Закрыть").click();
  await click("Учётная запись");
  await click("Отозвать · test-client");
  await page.getByText("Доступ отозван", { exact: true }).waitFor();
  await page.reload();
  await click("Новая папка");
  await page.fill("#fields input", "Тест");
  await click("Создать");
  await row("Тест").locator(".name").click();
  await page.locator("#crumb").getByText("Тест").waitFor();
  const upload = async (content) => {
    const previous = await row("hello.txt").elementHandles();
    const done = page.waitForResponse(
      (r) => r.url().includes("/api/files?") && r.request().method() === "PUT",
    );
    await page.setInputFiles("#picker", {
      name: "hello.txt",
      mimeType: "text/plain",
      buffer: Buffer.from(content),
    });
    assert.ok((await done).ok());
    if (previous.length)
      await page.waitForFunction((el) => !el.isConnected, previous[0]);
    await row("hello.txt").waitFor();
  };
  await upload("hello");
  await upload("world");
  await menu("hello.txt", "Версии");
  await page.locator("#fields button").first().click();
  await page.locator("#modal").waitFor({ state: "hidden" });
  assert.equal(
    await page.evaluate(() =>
      fetch("/api/content?path=Тест/hello.txt").then((r) => r.text()),
    ),
    "hello",
  );
  await row("hello.txt").locator(".name").click();
  await page.locator("#viewer iframe").waitFor();
  await page.keyboard.press("Escape");
  await page.locator("#viewer").waitFor({ state: "hidden" });
  await menu("hello.txt", "Поделиться");
  await click("Создать");
  await page.getByText("Ссылка на файл", { exact: true }).waitFor();
  const url = await page.inputValue("#fields input");
  const anon = await browser.newContext();
  assert.equal(await (await anon.request.get(url)).text(), "hello");
  await page.locator("#modal").getByText("Закрыть").click();
  await click("Общие");
  await menu("hello.txt", "Отозвать ссылку");
  await row("hello.txt").waitFor({ state: "detached" });
  assert.equal((await anon.request.get(url)).status(), 404);
  await click("Все файлы");
  await row("Тест").locator(".name").click();
  await row("hello.txt").locator("input").check();
  await page
    .locator('#bulk [data-plugin="size"]')
    .getByText("5 Б", { exact: true })
    .waitFor();
  await page.locator("#bulk").getByText("Удалить").click();
  await page.locator("#modal .primary").click();
  await row("hello.txt").waitFor({ state: "detached" });
  await click("Корзина");
  await menu("hello.txt", "Восстановить");
  await row("hello.txt").waitFor({ state: "detached" });
  await click("Все файлы");
  await menu("Тест", "Публичная ссылка");
  const duration = page.getByLabel("Срок действия");
  assert.equal(await duration.inputValue(), "86400");
  await duration.selectOption({ label: "Бессрочно" });
  const issued = page.waitForResponse(
    (r) => r.url().includes("/api/share?") && r.request().method() === "POST",
  );
  await click("Создать");
  await page.getByText("Ссылка на папку", { exact: true }).waitFor();
  assert.equal((await (await issued).json()).expires, null);
  const folderUrl = await page.inputValue("#fields input");
  await page.locator("#modal").getByText("Закрыть").click();
  const shared = await anon.newPage();
  await shared.goto(folderUrl);
  await shared.getByRole("heading", { name: "Тест" }).waitFor();
  const download = shared.waitForEvent("download");
  await shared.getByText("hello.txt", { exact: true }).click();
  assert.equal((await download).suggestedFilename(), "hello.txt");
  await shared.close();
  await menu("Тест", "Запрос файлов");
  await click("Создать");
  await page.getByText("Ссылка для загрузки", { exact: true }).waitFor();
  const requestUrl = await page.inputValue("#fields input");
  await page.locator("#modal").getByText("Закрыть").click();
  assert.equal((await anon.request.get(folderUrl)).status(), 404);
  const guest = await anon.newPage();
  await guest.goto(requestUrl);
  await guest.setInputFiles("#file", {
    name: "sent.txt",
    mimeType: "text/plain",
    buffer: Buffer.from("submitted"),
  });
  await guest.getByRole("button", { name: "Отправить" }).click();
  await guest.getByText("Файл отправлен").waitFor({ timeout: 5000 });
  assert.equal(await guest.locator("#list").count(), 0);
  await row("Тест").locator(".name").click();
  await row("sent.txt").waitFor();
  await page.setInputFiles(
    "#picker",
    Array.from({ length: 12 }, (_, i) => ({
      name: "parallel-" + i + ".txt",
      mimeType: "text/plain",
      buffer: Buffer.from(String(i)),
    })),
  );
  await row("parallel-11.txt").waitFor();
  assert.equal(
    await page.locator("#list .row").filter({ hasText: "parallel-" }).count(),
    12,
  );
  await anon.close();
  assert.deepEqual(errors, []);
  console.log("Chrome E2E passed");
} catch (err) {
  console.error(await page.locator("body").innerText());
  throw err;
} finally {
  await browser.close();
}

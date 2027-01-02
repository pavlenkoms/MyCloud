import { chromium } from "playwright";
import assert from "node:assert/strict";
const browser = await chromium.launch({ channel: "chrome" });
try {
  const page = await browser.newPage();
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  page.setDefaultTimeout(6000);
  const control = (name) => page.getByRole("button", { name, exact: true });
  const click = (name) => control(name).click();
  async function login(name) {
    await page.context().clearCookies();
    await page.goto(process.argv[2]);
    await page.fill("#username", name);
    await page.fill("#pass", "fake-test-password");
    await click("Войти");
    await click("Учётная запись");
    await control("Сменить пароль").waitFor();
  }
  const title = "Администрирование";
  await page.goto(process.argv[2]);
  await page.locator("#username").waitFor();
  assert.equal(
    await page.evaluate(async () => (await fetch("/api/users")).status),
    401,
  );
  assert.equal(await control(title).count(), 0);
  await login("alice");
  assert.equal(await control(title).count(), 0);
  assert.equal(
    await page.evaluate(async () => (await fetch("/api/groups")).status),
    403,
  );
  await login("admin");
  await click(title);
  const rows = page.locator(".adminDirectory li");
  await rows.filter({ hasText: "alice" }).waitFor();
  assert.equal(await rows.count(), 8);
  await click("Далее");
  await rows.filter({ hasText: "person9" }).waitFor();
  assert.equal(await rows.count(), 5);
  await click("Назад");
  await rows.filter({ hasText: "alice" }).waitFor();
  page.on("dialog", (dialog) => dialog.accept());
  async function editQuota(value, expected) {
    await rows.filter({ hasText: "alice" }).getByRole("button").click();
    await page.getByLabel("Квота в байтах").fill(value);
    await click("Сохранить квоту");
    await page.locator(".quotaInfo").filter({ hasText: expected }).waitFor();
    assert(
      await page
        .locator("#modal")
        .evaluate((e) => e.scrollWidth <= e.clientWidth),
    );
    await click("Пользователи");
  }
  await editQuota("1024", "из 1 КБ");
  await page.setViewportSize({ width: 375, height: 720 });
  await editQuota("", "без ограничений");
  await click("Группы");
  await rows.filter({ hasText: "staff" }).waitFor();
  assert(
    await page
      .locator("#modal")
      .evaluate((e) => e.scrollWidth <= e.clientWidth),
  );
  await rows.filter({ hasText: "staff" }).getByRole("button").click();
  await click("Исключить");
  await page.getByText("Нет участников").waitFor();
  await page.getByLabel("Логин участника").fill("alice");
  await click("Добавить");
  await rows.filter({ hasText: "alice" }).waitFor();
  await click("Пользователи");
  await rows.filter({ hasText: "alice" }).getByRole("button").click();
  await click("Назначить администратором");
  await click("Снять права администратора");
  await control("Назначить администратором").waitFor();
  await page.getByText(/Токены WebDAV · 1/).waitFor();
  const terminate = page.getByRole("button", {
    name: "Завершить",
    exact: true,
  });
  const count = await terminate.count();
  assert(count >= 2);
  await terminate.first().click();
  await page
    .getByText(new RegExp("Веб-сеансы · " + (count - 1) + " "))
    .waitFor();
  assert.equal(await terminate.count(), count - 1);
  assert(
    await page
      .locator("#modal")
      .evaluate((e) => e.scrollWidth <= e.clientWidth),
  );
  const owner = await browser.newContext();
  const ownerLogin = await owner.request.post(process.argv[2] + "/api/login", {
    headers: {
      "X-Cloud": "1",
      Authorization:
        "Basic " + Buffer.from("admin:fake-test-password").toString("base64"),
    },
  });
  const { csrf } = await ownerLogin.json();
  await login("manager");
  await click(title);
  await rows.filter({ hasText: "alice" }).waitFor();
  const demote = await owner.request.patch(process.argv[2] + "/api/users", {
    headers: { "X-Cloud": "1", "X-CSRF-Token": csrf },
    data: { id: 3, admin: false },
  });
  assert.equal(demote.status(), 204);
  await owner.close();
  await click("Далее");
  await rows.filter({ hasText: "Недостаточно прав" }).waitFor();
  assert.equal(await rows.count(), 1);
  await page.keyboard.press("Escape");
  await click("Учётная запись");
  await control("Сменить пароль").waitFor();
  for (const label of [title, "Создать пользователя", "Членство в группе"])
    assert.equal(await control(label).count(), 0);
  assert.deepEqual(errors, []);
  console.log(
    "Chrome anonymous, normal, admin, pagination, mobile and live demotion OK",
  );
} finally {
  await browser.close();
}

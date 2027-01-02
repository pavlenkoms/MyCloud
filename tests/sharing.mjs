import { chromium } from "playwright";
import assert from "node:assert/strict";
const browser = await chromium.launch({ channel: "chrome" });
async function login(name) {
  const page = await browser.newPage();
  page.setDefaultTimeout(5000);
  await page.goto(process.argv[2]);
  await page.fill("#username", name);
  await page.fill("#pass", "fake-test-password");
  await page.getByRole("button", { name: "Войти", exact: true }).click();
  await page.waitForSelector("#shell");
  return page;
}
try {
  const admin = await login("admin");
  const archive = admin.locator("#list .row").filter({ hasText: "archive" });
  await archive.getByTitle("Доступ по ссылке").waitFor();
  for (const [type, target, user] of [
    ["user", "alice", "alice"],
    ["group", "team", "bob"],
  ]) {
    await admin
      .locator("#list .row")
      .filter({ hasText: "archive" })
      .getByTitle("Действия")
      .click();
    await admin
      .locator("#menu")
      .getByText("Управление доступом", { exact: true })
      .click();
    await admin.getByLabel("Кому открыть доступ").selectOption(type);
    await admin.getByPlaceholder("Логин или имя группы").fill(target);
    assert.equal(
      await admin.locator("#fields select").last().locator("option").count(),
      1,
    );
    const response = admin.waitForResponse(
      (r) =>
        r.url().includes("/api/grants?") && r.request().method() === "POST",
    );
    await admin.locator("#modal .primary").click();
    assert.equal((await response).status(), 200);
    await archive
      .getByTitle(type === "user" ? "Доступ пользователям" : "Доступ группам")
      .waitFor();
    const recipient = await login(user);
    await recipient.locator("#nav [data-view=received]").click();
    const incoming = recipient
      .locator("#list .row")
      .filter({ hasText: "archive" });
    await incoming
      .getByTitle(type === "user" ? "Личный доступ" : "Доступ через группу")
      .waitFor();
    assert.equal(await incoming.locator(".shareIndicators i").count(), 1);
    await recipient
      .locator("#list .row .name")
      .filter({ hasText: "archive" })
      .click();
    await recipient
      .locator("#list .name")
      .filter({ hasText: "sample.txt" })
      .waitFor();
    assert(await recipient.locator("#upload").isDisabled());
    await recipient.close();
  }
  for (const mode of ["list", "grid"]) {
    if (mode === "grid") await admin.click("#layout");
    assert.equal(await archive.locator(".shareIndicators i").count(), 3);
    for (const badge of await archive.locator(".shareIndicators svg").all()) {
      const box = await badge.boundingBox();
      assert.equal(box.width, 23);
    }
  }
  await admin.click("#nav [data-view=shared]");
  const resource = admin.locator(".resource").filter({ hasText: "/archive" });
  await resource.getByText("Группа team", { exact: true }).waitFor();
  assert.equal(await resource.locator(".accessLine").count(), 3);
  await admin.selectOption("#shareKind", "user");
  await admin.fill("#search", "alice");
  await admin.locator("#count").getByText("из 1", { exact: false }).waitFor();
  await admin.setViewportSize({ width: 390, height: 820 });
  assert(await resource.evaluate((e) => e.scrollWidth <= e.clientWidth));
  await admin.setViewportSize({ width: 1280, height: 800 });
  await admin.fill("#search", "");
  await admin.selectOption("#shareKind", "group");
  const team = admin.locator(".resource").filter({ hasText: "/team" });
  await team.getByText("Изменить", { exact: true }).click();
  await admin.selectOption("#fields select", "3");
  await admin.click("#modal .primary");
  await team.getByText("Чтение и изменение", { exact: true }).waitFor();
  await admin.click("#nav [data-view='']");
  await archive.getByTitle("Доступ по ссылке").waitFor();
  const csrf = (
    await (await admin.request.get(process.argv[2] + "/api/session")).json()
  ).csrf;
  const temporary = await admin.request.post(
    process.argv[2] + "/api/share?path=archive",
    {
      headers: { "X-Cloud": "1", "X-CSRF-Token": csrf },
      data: { seconds: 3 },
    },
  );
  assert.equal(temporary.status(), 200);
  await admin.reload();
  const link = archive.getByTitle("Доступ по ссылке");
  await link.waitFor();
  await link.waitFor({ state: "detached" });
  assert.equal(await archive.locator(".shareIndicators i").count(), 2);
  console.log(
    "Expired link cleared without affecting user and group badges OK",
  );
  await admin.click("#nav [data-view=shared]");
  await resource.getByText("Отозвать все доступы").click();
  await admin.click("#modal .primary");
  await resource.waitFor({ state: "detached" });
  await team.waitFor();
  console.log("Chrome sharing center, mobile, edit and scoped revoke OK");
  console.log("Chrome user and group folder sharing OK");
} finally {
  await browser.close();
}

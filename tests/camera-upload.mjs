import { chromium, devices } from "playwright";
import { readFileSync } from "node:fs";
import assert from "node:assert/strict";

const [, , url, dir] = process.argv;
const password = readFileSync(0, "utf8");
let browser,
  page,
  attempts = 0,
  lostChunk = false,
  lostReceipt = false,
  expired = false;
const errors = [];
async function launch() {
  browser = await chromium.launchPersistentContext(dir + "/profile", {
    ...devices["Pixel 7"],
    channel: "chrome",
    headless: true,
  });
  page = browser.pages()[0];
  page.setDefaultTimeout(12000);
  page.on("pageerror", (err) => errors.push(err.message));
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "connection", {
      value: Object.assign(new EventTarget(), { type: "cellular" }),
    });
    navigator.getBattery = async () => ({ charging: !!window.power });
  });
  await page.route("**/api/uploads**", async (route) => {
    attempts++;

    const req = route.request();
    if (req.method() === "PATCH" && !lostChunk) {
      lostChunk = true;
      assert.equal((await route.fetch()).status(), 200);
      return route.abort();
    }
    if (req.method() === "GET" && lostChunk && !expired) {
      expired = true;
      return route.fulfill({ status: 404, body: "" });
    }
    if (req.url().endsWith("/complete") && !lostReceipt) {
      lostReceipt = true;
      assert.equal((await route.fetch()).status(), 200);
      return route.abort();
    }
    await route.continue();
  });
  await page.goto(url);
}
async function login(user) {
  await page.fill("#username", user);
  await page.fill("#pass", password);
  await page.click("#login button.primary");
  await page.waitForSelector("#cameraOpen");
}
async function open() {
  await page
    .locator("#list .row")
    .filter({ hasText: "DCIM" })
    .locator(".name")
    .click();
  await page.locator("#crumb").getByText("DCIM").waitFor();
  await page.click("#cameraOpen");
  assert.equal(await page.textContent("#cameraPath"), "/DCIM");
}
const status = async (text) =>
  page.locator("#cameraStatus").filter({ hasText: text }).waitFor();
const photos = [dir + "/0/IMG.jpg", dir + "/1/IMG.jpg"];
try {
  await launch();
  await login("admin");
  await open();
  await status("Выключено");
  assert(await page.isHidden("#cameraActions"));
  await page.click("#cameraEnable");
  await status("Включено");
  await browser.setOffline(true);
  await page.setInputFiles("#cameraLens", photos[0]);
  await status("Нет сети");
  await page.setInputFiles("#cameraFiles", photos);
  await status("В очереди: 2");
  await browser.setOffline(false);
  await status("Wi-Fi");
  assert.equal(attempts, 0);
  await page.evaluate(() => {
    navigator.connection.type = "wifi";
    navigator.connection.dispatchEvent(new Event("change"));
  });
  await status("Зарядка");
  assert.equal(attempts, 0);
  await page.click("#cameraPause");
  await status("Выключено");
  await page.click("#cameraEnable");
  await status("Зарядка");
  // Revoke the actual web session while queued. No cookie recovery by the client.
  await page.evaluate(async () => {
    const headers = { "X-Cloud": "1" };
    const { csrf } = await (await fetch("/api/session", { headers })).json();
    await fetch("/api/logout", {
      method: "POST",
      headers: { ...headers, "X-CSRF-Token": csrf },
    });
    window.power = true;
    dispatchEvent(new Event("online"));
  });
  await status("Войдите заново");
  assert.equal(attempts, 1);
  await browser.close();
  await launch();
  await login("alice");
  await page.click("#cameraOpen");
  await status("В очереди: 0");
  await page.click("#cameraClose");
  await page.click("#logout");
  await login("admin");
  await page.click("#cameraOpen");
  await status("В очереди: 0");
  await page.click("#cameraEnable");
  await status("Включено");
  await page.click("#cameraClose");
  await open();
  await status("В очереди: 2");
  await page.click("#cameraEnable");
  await status("Wi-Fi");
  await page.evaluate(() => {
    navigator.connection.type = "wifi";
    window.power = true;
    dispatchEvent(new Event("online"));
  });
  await page
    .locator("#cameraStatus")
    .filter({ hasText: "В очереди: 0 · Готово" })
    .waitFor({ timeout: 30000 });
  assert(lostChunk && expired && lostReceipt);
  const duplicate = page.waitForResponse((r) => r.status() === 412);
  await page.setInputFiles("#cameraFiles", photos);
  await duplicate;
  await status("В очереди: 0 · Готово");
  assert.deepEqual(errors, []);
  console.log(
    "Chrome Pixel 7 emulation, offline picker, simulated policies, restart, revoked session, retry, lost responses and duplicate OK",
  );
} catch (e) {
  console.error(
    await page.textContent("#cameraStatus", { timeout: 500 }).catch(() => ""),
    errors,
  );
  throw e;
} finally {
  await browser?.close();
}

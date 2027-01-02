import { chromium } from "playwright";
import assert from "node:assert/strict";
const browser = await chromium.launch({ channel: "chrome" });
const page = await browser.newPage({ timezoneId: "America/Los_Angeles" });
const errors = [],
  requests = [];
page.on("pageerror", (err) => errors.push(err));
page.on("request", (r) => {
  if (r.url().includes("/api/metadata?")) requests.push(r.url());
});
page.setDefaultTimeout(10000);
try {
  await page.goto(process.argv[2]);
  await page.fill("#pass", process.argv[3]);
  await page.click("#login button[type=submit],#login button:not([id])");
  await page.click('.name[title="a.jpg"]');
  await page.getByText("Снято 29.02.2024 в 00:01", { exact: true }).waitFor();
  assert.equal(requests.length, 0);
  await page.click("#photoInfo");
  const panel = page.locator("#photoDetails");
  for (const text of [
    "Acme One",
    "LensCo 35mm F2",
    "29.02.2024 · 00:01:02",
    "+05:45",
    "-12.500000, -45.250000",
  ])
    await panel.getByText(text, { exact: true }).waitFor();
  await page.keyboard.press("ArrowRight");
  await panel.getByText("Неизвестно", { exact: true }).waitFor();
  assert.ok(!(await panel.innerText()).includes("-12.500000"));
  await page.keyboard.press("ArrowRight");
  await page.getByText("Дата съёмки неизвестна", { exact: true }).waitFor();
  await page.setViewportSize({ width: 390, height: 770 });
  await page.keyboard.press("ArrowLeft");
  await panel.getByText("29.02.2024 · 00:01:02", { exact: true }).waitFor();
  assert.ok(
    await page
      .locator("#viewer")
      .evaluate((v) => v.scrollWidth <= v.clientWidth + 1),
  );
  assert.ok(
    await page
      .locator("article img")
      .evaluate((img) => img.getBoundingClientRect().height > 50),
  );
  await page.click("#photoInfo");
  assert.equal(await panel.textContent(), "");
  await page.click("#photoInfo");
  await panel.getByText("Acme One").waitFor();
  // Hold a GPS-bearing reply until the next image has loaded.
  let resume;
  const delayed = new Promise((resolve) => (resume = resolve));
  let received;
  const ready = new Promise((resolve) => (received = resolve));
  await page.route(
    "**/api/metadata?**",
    async (route) => {
      const response = await route.fetch();
      received();
      await delayed;
      await route.fulfill({ response }).catch(() => {});
    },
    { times: 1 },
  );
  await page.keyboard.press("ArrowLeft");
  await ready;
  await page.keyboard.press("ArrowRight");
  await panel.getByText("Неизвестно", { exact: true }).waitFor();
  resume();
  await page.waitForFunction(() =>
    document.querySelector("#viewer span").textContent.startsWith("b.jpg"),
  );
  assert.ok(!(await panel.innerText()).includes("-12.500000"));
  await page.keyboard.press("Escape");
  await page.waitForFunction(
    () => !document.querySelector("#photoDetails").textContent,
  );
  assert.deepEqual(errors, []);
  console.log(
    "Desktop and mobile camera clock, offset, lens, GPS and details clearing OK",
  );
} finally {
  await browser.close();
}

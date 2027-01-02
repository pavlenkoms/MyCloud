// Three independent Chrome launches. Each uses the same temporary origin and profile.
import { chromium, devices } from "playwright";
import { readFileSync } from "node:fs";
import assert from "node:assert/strict";

const [, , url, dir, phase] = process.argv;
const context = await chromium.launchPersistentContext(dir + "/profile", {
  ...devices["Pixel 7"],
  channel: "chrome",
  headless: true,
});
const page = context.pages()[0];
page.setDefaultTimeout(15000);
const errors = [],
  events = [];
page.on("pageerror", (e) => errors.push(e.message));
let interrupted = false;
try {
  await page.route("**/api/uploads**", async (route) => {
    const req = route.request();
    const method = req.method();
    const complete = req.url().endsWith("/complete");
    events.push(
      complete
        ? "finish"
        : method === "PATCH"
          ? "patch " + req.headers()["upload-offset"]
          : method,
    );
    if (
      (phase === "chunk" && method === "PATCH") ||
      (phase === "commit" && complete)
    ) {
      // Wait until the writer has acknowledged the operation, then discard the response.
      const res = await route.fetch();
      const state = await res.json();
      assert.equal(res.status(), 200);
      assert.equal(state.complete, complete);
      if (!complete) assert.equal(state.offset, 1048576);
      interrupted = true;
      return route.abort();
    }
    await route.continue();
  });
  await page.goto(url);
  await page.fill("#username", "mobile");
  await page.fill("#pass", readFileSync(0, "utf8"));
  await page.click("#login .primary");
  await page.waitForSelector("#cameraOpen");
  if (phase === "chunk") {
    await page
      .locator("#list .row")
      .filter({ hasText: "DCIM" })
      .locator(".name")
      .click();
    await page.locator("#crumb").getByText("DCIM").waitFor();
    await page.click("#cameraOpen");
    await page
      .locator("#cameraStatus")
      .filter({ hasText: "Выключено" })
      .waitFor();
    await page.uncheck("#cameraWifi");
    await page.uncheck("#cameraPower");
    await page.click("#cameraEnable");
    await page.waitForSelector("#cameraActions");
    await page.setInputFiles("#cameraFiles", dir + "/fixture.jpg");
  }
  if (phase === "receipt") {
    // Inspect only the temporary test profile. The app must remove both records on its own.
    await page.waitForFunction(async () => {
      const dbs = await indexedDB.databases();
      const entry = dbs.find((d) => d.name.includes("camera-v1"));
      if (!entry) return false;
      return new Promise((resolve, reject) => {
        const req = indexedDB.open(entry.name);
        req.onsuccess = () => {
          const db = req.result;
          const tx = db.transaction(["jobs", "bytes"]);
          const jobs = tx.objectStore("jobs").count(),
            bytes = tx.objectStore("bytes").count();
          tx.oncomplete = () => {
            db.close();
            resolve(jobs.result === 0 && bytes.result === 0);
          };
          tx.onabort = () => reject(tx.error);
        };
        req.onerror = () => reject(req.error);
      });
    });
    assert.deepEqual(events, ["GET"]);
  } else {
    const end = Date.now() + 15000;
    while (!interrupted && Date.now() < end) await page.waitForTimeout(50);
    assert(interrupted);
    assert.deepEqual(
      events,
      phase === "chunk"
        ? ["POST", "patch 0"]
        : ["GET", "patch 1048576", "finish"],
    );
  }
  assert.deepEqual(errors, []);
  console.log(phase, events.join(", "));
} finally {
  await context.close();
}

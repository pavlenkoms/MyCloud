import { chromium } from "playwright";
import { writeFileSync, unlinkSync } from "node:fs";
import assert from "node:assert/strict";

const browser = await chromium.launch({ channel: "chrome" });
const [, , base, password, slow] = process.argv;
try {
  for (const mobile of [false, true]) {
    const page = await browser.newPage({
      isMobile: mobile,
      hasTouch: mobile,
      viewport: mobile
        ? { width: 390, height: 780 }
        : { width: 1280, height: 800 },
    });
    page.setDefaultTimeout(9000);
    await page.goto(base);
    await page.fill("#pass", password);
    await page.click("#login button[type=submit],#login button:not([id])");
    const movie = page.locator('.name[title="movie.mp4"]');
    await movie.waitFor();
    const idle = (active) =>
      page.waitForFunction(
        async (n) =>
          (await (await fetch("/api/metrics")).json()).playback.active === n,
        active,
      );
    await idle(0);
    const start = Date.now();
    await movie.click();
    const video = page.locator("article video");
    await video.evaluate(
      (v) =>
        new Promise((resolve, reject) => {
          v.requestVideoFrameCallback(() => resolve(true));
          v.play().catch(reject);
        }),
    );
    console.log(
      mobile ? "Mobile" : "Desktop",
      "click to first frame ms",
      Date.now() - start,
    );
    await video.evaluate((v) => (v.currentTime = 2));
    await page.waitForFunction(() => {
      const v = document.querySelector("article video");
      return !v.seeking && v.currentTime >= 2;
    });
    await page.click("#convert");
    await page.waitForFunction(() => {
      const v = document.querySelector("article video");
      return v.src.includes("transcode") && v.currentTime > 0;
    });
    await page.click("#close");
    await page.locator("article video").waitFor({ state: "detached" });
    writeFileSync(slow, "");
    for (const action of ["#right", "#close"]) {
      await movie.click();
      const old = await video.elementHandle();
      await page.click("#convert");
      await idle(1);
      await page.click(action);
      await idle(0);
      assert(await old.evaluate((v) => v.paused && !v.hasAttribute("src")));
      if (action === "#right") await page.click("#close");
    }
    unlinkSync(slow);
    await page.locator('.name[title="broken.mp4"]').click();
    await page.getByText(/Браузер не смог/).waitFor();
    await page.click("#convert");
    await page.getByText(/Не удалось преобразовать/).waitFor();
    await page.close();
  }
} finally {
  await browser.close();
}

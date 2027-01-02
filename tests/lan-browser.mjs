// Exercise the deployed certificate without bypassing browser trust.
// The rehearsal uses a temporary account and loopback SSH forwarding.
import { chromium } from "playwright";
import { spawn, execFileSync } from "node:child_process";
import { once } from "node:events";
import { randomBytes, randomInt } from "node:crypto";
import assert from "node:assert/strict";

const live = process.argv.includes("--live");
const port = live ? 8788 : randomInt(42000, 55000);
const host = "mycloud.home.arpa";
const url = "https://" + host + ":" + port;
const pass = randomBytes(32).toString("hex");
let ssh, browser, exit;
try {
  if (!live) {
    const command = `cd /mnt/storage/disk1/my_cloud_gen2 && python3 -c '
import os,subprocess,sys,tempfile,signal,select
from pathlib import Path
base=Path.cwd()
tls=base/"tls-m10"
with tempfile.TemporaryDirectory() as work:
    env=dict(os.environ,CLOUD_DATA=work+"/data",CLOUD_LISTEN="127.0.0.1:${port}",CLOUD_PASSWORD=sys.stdin.readline().strip(),
        CLOUD_TLS_CERT=str(tls/"mycloud.home.arpa.crt"),CLOUD_TLS_KEY=str(tls/"server.key"))
    p=subprocess.Popen([base/"current/cloud-server"],env=env,cwd=work,stdin=subprocess.DEVNULL,stderr=subprocess.PIPE,stdout=subprocess.DEVNULL,text=True)
    try:
        for line in p.stderr:
            if "address=" in line:
                print("ready",flush=True)
                select.select([sys.stdin],[],[],90)
                break
        else: raise RuntimeError("no TLS listener")
    finally:
        if p.poll() is None: p.send_signal(signal.SIGINT)
        p.wait(timeout=12)
'`;
    ssh = spawn(
      "ssh",
      [
        "-T",
        "-o",
        "BatchMode=yes",
        "-o",
        "ExitOnForwardFailure=yes",
        "-L",
        `127.0.0.1:${port}:127.0.0.1:${port}`,
        "mini-server",
        command,
      ],
      { stdio: ["pipe", "pipe", "inherit"] },
    );
    exit = once(ssh, "exit");
    ssh.stdin.write(pass + "\n");
    const ready = await Promise.race([once(ssh.stdout, "data"), exit]);
    assert.equal(String(ready[0]).trim(), "ready");
  }
  browser = await chromium.launch({
    channel: "chrome",
    args: live ? [] : [`--host-resolver-rules=MAP ${host} 127.0.0.1`],
  });
  const page = await browser.newPage();
  page.setDefaultTimeout(12000);
  const response = await page.goto(url);
  assert.equal(response.status(), 200);
  assert.equal(new URL(page.url()).origin, url);
  await page.locator("#login").waitFor();
  assert(await page.evaluate(() => window.isSecureContext));
  const details = await response.securityDetails();
  console.log("Chrome", details.protocol, details.issuer, url);
  if (!live) {
    await page.fill("#pass", pass);
    await page.click("#login .primary");
    await page.locator("#account").waitFor();
    const cookie = (await page.context().cookies()).find(
      (c) => c.name === "session",
    );
    assert(cookie?.secure && cookie.httpOnly && cookie.sameSite === "Strict");
    const result = await page.evaluate(async () => {
      const r = await fetch("/remote.php/dav/files/admin/", {
        method: "PROPFIND",
        headers: { Depth: "0", "X-Cloud": "1" },
      });
      return r.status;
    });
    assert.equal(result, 207);
    console.log(
      "Isolated browser login, Secure HttpOnly Strict cookie and DAV 207 OK",
    );
    const click = (name) =>
      page.getByRole("button", { name, exact: true }).click();
    await click("Учётная запись");
    await click("Настроить 2FA");
    const secret = await page.locator("#fields code").textContent();
    const otp = (offset) =>
      execFileSync(
        "python3",
        [
          "-B",
          "-c",
          "import sys; sys.path.insert(0,'tests'); import auth; print(auth.otp(sys.stdin.read(),int(sys.argv[1])))",
          String(offset),
        ],
        { input: secret, encoding: "utf8" },
      ).trim();
    await page.locator("#fields input").fill(otp(-1));
    await click("Подтвердить");
    await page.locator("#login").waitFor();
    await page.fill("#pass", pass);
    await page.fill("#otp", otp(0));
    await page.click("#login .primary");
    await click("Учётная запись");
    await click("Коды и устройства");
    await click("Доверять этому браузеру");
    await page.getByLabel("Название устройства").fill("Synthetic browser");
    await page.getByLabel("Текущий пароль").fill(pass);
    await page.getByLabel("Новый код из приложения").fill(otp(1));
    await click("Подтвердить");
    await page.getByText("Настройки сохранены").waitFor();
    const trust = async () =>
      (await page.context().cookies()).find(
        (c) => c.name === "__Host-mycloud-trust",
      );
    const device = await trust();
    assert(device?.secure && device.httpOnly && device.sameSite === "Strict");
    await page.context().clearCookies({ name: "session" });
    await page.reload();
    await page.locator("#login").waitFor();
    await page.fill("#pass", pass);
    await page.click("#login .primary");
    await page.click("#logout");
    await page.locator("#login").waitFor();
    assert(!(await trust()));
    console.log("Chrome 2FA enrollment, trusted sign-in and logout OK");
  }
} finally {
  if (browser) await browser.close();
  if (ssh) {
    ssh.stdin.end();
    await exit;
  }
}

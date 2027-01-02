// IndexedDB is origin-scoped. Keep account databases separate and key every job by folder and digest.
const $ = (id) => document.getElementById("camera" + id);
const MiB = 1024 * 1024;

function database(name) {
  return new Promise((resolve, reject) => {
    const req = indexedDB.open(name, 1);
    req.onupgradeneeded = () => {
      for (const store of ["settings", "jobs", "bytes"])
        req.result.createObjectStore(store);
    };
    req.onerror = () => reject(req.error);
    req.onsuccess = () => resolve(req.result);
  });
}

async function transaction(client, stores, action, write = false) {
  const db = await client.db;
  return new Promise((resolve, reject) => {
    const tx = db.transaction(stores, write ? "readwrite" : "readonly", {
      durability: "strict",
    });
    tx.onabort = () => reject(tx.error);
    const req = action(...stores.map((s) => tx.objectStore(s)));
    tx.oncomplete = () => resolve(req?.result);
  });
}
const read = (c, store, key) => transaction(c, [store], (s) => s.get(key));
const settings = (c) => read(c, "settings", "active");
const range = (folder) => IDBKeyRange.bound([folder], [folder, []]);
const pending = (c, folder) =>
  transaction(c, ["jobs"], (s) => s.count(range(folder)));
async function digest(bytes) {
  const sum = await crypto.subtle.digest("SHA-256", bytes);
  return Array.from(new Uint8Array(sum), (n) =>
    n.toString(16).padStart(2, "0"),
  ).join("");
}

function extension(bytes) {
  const head = new Uint8Array(bytes, 0, Math.min(16, bytes.byteLength));
  const tag = String.fromCharCode(...head);
  if (head[0] === 255 && head[1] === 216) return "jpg";
  if (tag.slice(1, 4) === "PNG") return "png";
  if (tag.startsWith("GIF8")) return "gif";
  if (tag.slice(8, 12) === "WEBP") return "webp";
  if (tag.slice(4, 8) === "ftyp") {
    const brand = tag.slice(8, 12);
    if (["avif", "avis"].includes(brand)) return "avif";
    if (["heic", "heix", "hevc", "hevx", "mif1"].includes(brand)) return "heic";
  }
  throw Error("Нужен JPEG, PNG, GIF, WebP, HEIC или AVIF");
}

async function policy(config) {
  if (!navigator.onLine) return "Нет сети";
  if (document.hidden) return "Вкладка не активна";
  if (config.wifi && navigator.connection?.type !== "wifi")
    return "Wi-Fi не подтверждён";
  if (config.power) {
    const battery = await navigator.getBattery?.().catch(() => null);
    if (!battery?.charging) return "Зарядка не подтверждена";
  }
  return "";
}

export function cameraUpload() {
  let client,
    folder,
    timer,
    importing = false;
  const panel = $("Panel");
  function status(c, path, msg) {
    if (client === c && folder === path) $("Status").textContent = msg;
  }
  function stop() {
    clearTimeout(timer);
    client?.request?.abort();
    client?.db.then((db) => db.close()).catch(() => {});
    client = null;
    panel.close();
  }
  function schedule(delay = 0) {
    clearTimeout(timer);
    if (client && !client.blocked) timer = setTimeout(() => run(client), delay);
  }
  async function display(c, path, msg) {
    const count = await pending(c, path);
    status(c, path, "В очереди: " + count + " · " + msg);
  }
  async function send(
    c,
    config,
    url,
    method = "GET",
    body,
    headers = {},
    compareSize,
  ) {
    const reason = await policy(config);
    if (reason) throw Object.assign(Error(reason), { waiting: true });
    if ((await settings(c))?.id !== config.id || client !== c)
      throw Error("Пауза");
    const controller = new AbortController();
    c.request = controller;
    const timeout = setTimeout(() => controller.abort(), 45000);
    try {
      const r = await fetch("/api/" + url, {
        method,
        body,
        signal: controller.signal,
        cache: "no-store",
        redirect: "error",
        headers: {
          "X-Cloud": "1",
          "X-Camera-Uid": c.uid,
          "X-CSRF-Token": c.csrf,
          ...headers,
        },
      });
      if (!r.ok) {
        const messages = {
          401: "Войдите заново",
          403: "Проверьте доступ и войдите заново",
          404: "Проверьте папку",
          409: "Повторная проверка",
          412: "Имя занято",
          422: "Ошибка контрольной суммы",
          507: "Недостаточно места или квоты",
        };
        throw Object.assign(
          Error(messages[r.status] || "Ошибка сервера " + r.status),
          { code: r.status },
        );
      }
      if (url.startsWith("content?")) {
        if (Number(r.headers.get("Content-Length")) !== compareSize) {
          await r.body?.cancel();
          throw Error("Имя занято другим файлом");
        }
        return digest(await r.arrayBuffer());
      }
      return await r.json();
    } finally {
      clearTimeout(timeout);
      c.request = null;
    }
  }

  async function transfer(c, config, key) {
    const [path, sha256] = key;
    const job = await read(c, "jobs", key);
    const query =
      "?" +
      new URLSearchParams({
        path: (path ? path + "/" : "") + sha256 + "." + job.ext,
      });
    const save = () => transaction(c, ["jobs"], (s) => s.put(job, key), true);
    try {
      let state;
      if (job.upload)
        state = await send(c, config, "uploads", "GET", undefined, {
          "Upload-Id": job.upload,
        });
      else {
        state = await send(
          c,
          config,
          "uploads" + query,
          "POST",
          JSON.stringify({
            camera_uid: c.uid,
            revision: "absent",
            size: job.size,
            sha256,
          }),
        );
        job.upload = state.upload;
        await save();
      }
      if (!state.complete) {
        const headers = { "Upload-Id": job.upload };
        const blob = await read(c, "bytes", key);
        while (state.offset < job.size) {
          const offset = state.offset;
          await display(
            c,
            path,
            "Отправка " + Math.floor((100 * offset) / job.size) + " %",
          );
          state = await send(
            c,
            config,
            "uploads",
            "PATCH",
            blob.slice(offset, offset + MiB),
            { ...headers, "Upload-Offset": String(offset) },
          );
          if (state.offset <= offset) throw Error("Ошибка смещения");
        }
        state = await send(
          c,
          config,
          "uploads/complete",
          "POST",
          undefined,
          headers,
        );
        if (!state.complete) throw Error("Нет подтверждения");
      }
    } catch (e) {
      if (job.upload && [404, 409, 412, 422].includes(e.code)) {
        delete job.upload;
        await save();
      }
      if (e.code !== 412) throw e;
      // A file with the expected name is insufficient proof of a duplicate.
      if (
        (await send(
          c,
          config,
          "content" + query,
          "GET",
          undefined,
          {},
          job.size,
        )) !== sha256
      )
        throw Error("Имя занято другим файлом");
    }
    await transaction(
      c,
      ["jobs", "bytes"],
      (jobs, bytes) => {
        jobs.delete(key);
        bytes.delete(key);
      },
      true,
    );
  }

  async function run(c) {
    if (!c || c.running || c.blocked) return;
    c.running = true;
    let delay = 0,
      config;
    try {
      config = await settings(c);
      if (!config || c !== client) return;
      await navigator.locks.request(
        c.name,
        { ifAvailable: true },
        async (lock) => {
          if (!lock) {
            delay = 5000;
            return;
          }
          while (c === client) {
            // Rotate after a file-specific failure so one conflict cannot starve the folder.
            const after = c.after?.[0] === config.path ? c.after : null;
            const key = await transaction(c, ["jobs"], (s) =>
              s.getKey(
                after
                  ? IDBKeyRange.bound(after, [config.path, []], true)
                  : range(config.path),
              ),
            );
            c.after = null;
            if (!key) {
              if (after) continue;
              break;
            }
            try {
              await transfer(c, config, key);
            } catch (error) {
              if (!error.waiting) c.after = key;
              throw error;
            }
            c.failures = 0;
            await display(c, config.path, "Готово");
          }
        },
      );
    } catch (e) {
      if (!config || client !== c) return;
      if ([401, 403].includes(e.code)) c.blocked = true;
      delay = e.waiting
        ? 5000
        : Math.min(60000, 2000 * 2 ** Math.min(5, c.failures++));
      await display(
        c,
        config.path,
        e.name === "Error" ? e.message : "Повтор после сбоя сети",
      ).catch(() => {});
    } finally {
      c.running = false;
      if (c === client && (delay || c.again)) {
        schedule(c.again ? 0 : delay);
        c.again = false;
      }
    }
  }
  function wake() {
    if (client) client.failures = 0;
    if (client?.running) client.again = true;
    else schedule();
  }
  for (const event of ["online", "offline", "pageshow"])
    window.addEventListener(event, wake);
  document.addEventListener("visibilitychange", wake);
  navigator.connection?.addEventListener("change", wake);

  async function open(path) {
    const c = client;
    folder = path;
    $("Path").textContent = "/" + path;
    $("Status").textContent = "";
    $("Actions").hidden = $("Pause").hidden = true;
    $("Enable").disabled = true;
    panel.showModal();
    if (!c) {
      $("Status").textContent = "Нужен совместимый браузер и HTTPS";
      return;
    }
    try {
      const config = await settings(c);
      const active = config?.path === path;
      $("Wifi").checked = active ? config.wifi : true;
      $("Power").checked = active ? config.power : true;
      $("Actions").hidden = $("Pause").hidden = !active;
      $("Enable").textContent = active ? "Сохранить и повторить" : "Включить";
      $("Enable").disabled = false;
      await display(
        c,
        path,
        active
          ? c.blocked
            ? "Войдите заново"
            : "Включено"
          : config
            ? "Выключено · Активная папка: /" + config.path
            : "Выключено",
      );
      if (active) wake();
    } catch {
      status(c, path, "Хранилище браузера недоступно");
    }
  }
  $("Close").onclick = () => panel.close();
  async function configure(enabled) {
    const c = client,
      path = folder;
    c.request?.abort();
    const config = {
      id: crypto.randomUUID(),
      path,
      wifi: $("Wifi").checked,
      power: $("Power").checked,
    };
    await transaction(
      c,
      ["settings"],
      (s) => (enabled ? s.put(config, "active") : s.delete("active")),
      true,
    );
    if (enabled) navigator.storage?.persist?.().catch(() => {});
    c.blocked = false;
    c.failures = 0;
    await open(path);
  }
  $("Enable").onclick = () => configure(true);
  $("Pause").onclick = () => configure(false);
  $("Shoot").onclick = () => $("Lens").click();
  $("Pick").onclick = () => $("Files").click();
  $("Lens").onchange = $("Files").onchange = async (e) => {
    const files = [...e.target.files];
    e.target.value = "";
    if (importing) return;
    $("Shoot").disabled = $("Pick").disabled = importing = true;
    const c = client,
      path = folder;
    try {
      const config = await settings(c);
      if (config?.path !== path) throw Error("Включите отправку в эту папку");
      for (const file of files) {
        if (!file.size || file.size > 32 * MiB)
          throw Error("Нужен непустой файл до 32 МБ");
        const bytes = await file.arrayBuffer();
        const ext = extension(bytes);
        const key = [path, await digest(bytes)];
        // Copy the actual bytes. A File can reference temporary picker storage.
        await transaction(
          c,
          ["jobs", "bytes"],
          (jobs, data) => {
            const check = jobs.getKey(key);
            check.onsuccess = () => {
              if (check.result) return;
              data.put(new Blob([bytes]), key);
              jobs.put({ size: file.size, ext }, key);
            };
          },
          true,
        );
        await display(c, path, "Сохранено в браузере");
      }
    } catch (err) {
      status(
        c,
        path,
        err.name === "Error"
          ? err.message
          : "Не удалось сохранить фото. Проверьте свободное место",
      );
    } finally {
      $("Shoot").disabled = $("Pick").disabled = importing = false;
      wake();
    }
  };
  return {
    open,
    stop,
    signIn(account) {
      stop();
      if (
        !account.camera_uid ||
        !window.isSecureContext ||
        !navigator.locks ||
        !window.indexedDB
      )
        return;
      const name = JSON.stringify([
        "camera-v1",
        account.camera_uid,
        account.user,
      ]);
      client = {
        name,
        uid: account.camera_uid,
        csrf: account.csrf,
        db: database(name),
        failures: 0,
      };
      schedule();
    },
  };
}

import { cameraUpload } from "/camera-upload.js";
const camera = cameraUpload();

const $ = (s) => document.querySelector(s),
  el = (tag, text, cls) => {
    const e = document.createElement(tag);
    if (text != null) e.textContent = text;
    if (cls) e.className = cls;
    return e;
  };
const paths = {
  folder: "M2 6q0-2 2-2h6l3 3h7q2 0 2 2v9q0 2-2 2H4q-2 0-2-2ZM2 10h20",
  file: "M5 3h9l5 5v13H5ZM14 3v6h5M9 13h6m-6 4h4",
  star: "m12 2 3 6.5 7 1-5 5 1 7-6-3.5-6 3.5 1-7-5-5 7-1Z",
  shared:
    "M9 14l6-4m-6 4 6 4M9 14a3 3 0 1 0-6 0 3 3 0 1 0 6 0M21 7a3 3 0 1 0-6 0 3 3 0 1 0 6 0M21 19a3 3 0 1 0-6 0 3 3 0 1 0 6 0",
  tags: "M3 3h9l9 9-9 9-9-9ZM8 8h.1",
  trash: "M3 6h18M6 6l1 15h10l1-15M9 6V3h6v3m-5 4v7m4-7v7",
  search: "M18 10a8 8 0 1 1-16 0 8 8 0 1 1 16 0m-2 6 6 6",
  upload: "M12 16V3m-5 5 5-5 5 5M3 15v5h18v-5",
  grid: "M3 3h7v7H3Zm11 0h7v7h-7ZM3 14h7v7H3Zm11 0h7v7h-7Z",
  list: "M4 5h16M4 12h16M4 19h16",
  filter: "M3 6h8m4 0h6M3 18h3m4 0h11M11 3h4v6h-4ZM6 15h4v6H6Z",
  shareLink:
    "M10 13a5 5 0 0 0 7.5.5l3-3a5 5 0 0 0-7-7l-1.7 1.7M14 11a5 5 0 0 0-7.5-.5l-3 3a5 5 0 0 0 7 7l1.7-1.7",
  shareUser:
    "M16 8a4 4 0 1 1-8 0 4 4 0 0 1 8 0M4 21v-2a5 5 0 0 1 5-5h6a5 5 0 0 1 5 5v2",
  shareGroup:
    "M13 8a4 4 0 1 1-8 0 4 4 0 0 1 8 0M2 21v-2a5 5 0 0 1 5-5h4a5 5 0 0 1 5 5v2M16 4a4 4 0 0 1 0 8M18 14a5 5 0 0 1 4 5v2",
  more: "M5 12h.2M12 12h.2M19 12h.2",
};
function icon(name) {
  const s = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  s.setAttribute("viewBox", "0 0 24 24");
  s.setAttribute("class", name);
  s.innerHTML =
    '<path fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="' +
    (name === "more" ? 3.5 : 1.75) +
    '" d="' +
    paths[name] +
    '"/>';
  if (name === "folder" || name === "star")
    s.firstChild.removeAttribute("fill");
  return s;
}
function button(label, fn, symbol) {
  const b = el("button", label);
  b.type = "button";
  b.onclick = fn;
  if (symbol) b.prepend(icon(symbol));
  return b;
}
const views = {
  "": "Все файлы",
  favorites: "Избранное",
  shared: "Общие",
  received: "Мне доступны",
  tags: "Теги",
  trash: "Корзина",
  photos: "Фото",
};
let access = null,
  path = "",
  view = "",
  offset = 0,
  sort = "name",
  desc = false,
  rows = [],
  selected = new Set(),
  timer,
  serial = 0;
const query = (o) => "?" + new URLSearchParams(o),
  content = (item, options = {}) =>
    "/api/content" +
    query({ path: item.path, grant: item.grant || 0, ...options });
const date = (t) =>
  new Date(t).toLocaleString("ru", { dateStyle: "medium", timeStyle: "short" });
const size = (n) => {
  const i = Math.min(4, Math.floor(Math.log(Math.max(1, n)) / Math.log(1024)));
  return +(n / 1024 ** i).toFixed(1) + " " + ["Б", "КБ", "МБ", "ГБ", "ТБ"][i];
};
const join = (p, n) => [p, n].filter(Boolean).join("/");
function toast(msg) {
  clearTimeout(timer);
  $("#toast").textContent = msg;
  $("#toast").hidden = false;
  timer = setTimeout(() => ($("#toast").hidden = true), 4200);
}
window.onunhandledrejection = (e) => toast(e.reason.message);
let account;
function signedIn(data) {
  account = data;
  camera.signIn(data);
  $("#identity").textContent = data.user;
  $("#logout b").textContent = data.user[0].toUpperCase();
}
async function api(url, method = "GET", body, headers = {}) {
  const r = await fetch("/api/" + url, {
    method,
    headers: {
      "X-Cloud": "1",
      "X-CSRF-Token": account?.csrf || "",
      ...headers,
    },
    body: JSON.stringify(body),
  });
  if (r.status === 401) {
    camera.stop();
    $("#gate").hidden = false;
    $("#shell").hidden = true;
    $("#pass").focus();
    throw Error("Проверьте логин, пароль и код");
  }
  if (!r.ok)
    throw Error(
      (await r.json().catch(() => ({}))).error || "Ошибка " + r.status,
    );
  if (url === "zip") return r.blob();
  if (r.headers.get("content-type")?.includes("json")) return r.json();
}
api("providers").then((p) => {
  $("#ldapChoice").hidden = !p.ldap;
  $("#oauth").hidden = !p.oauth;
});
$("#login").onsubmit = async (e) => {
  e.preventDefault();
  try {
    const bytes = new TextEncoder().encode(
      $("#username").value + ":" + $("#pass").value,
    );
    signedIn(
      await api($("#ldap").checked ? "ldap" : "login", "POST", null, {
        "X-TOTP": $("#otp").value,
        Authorization: "Basic " + btoa(String.fromCharCode(...bytes)),
      }),
    );
    $("#otp").value = "";
    $("#pass").value = "";
    await load();
  } catch (err) {
    $("#failure").textContent = err.message;
  }
};
$("#logout").onclick = async () => {
  camera.stop();
  await api("logout", "POST");
  location.reload();
};
const filters = $("#filters"),
  menu = $("#menu"),
  modal = $("#modal"),
  fields = $("#fields");
function dialog(title, controls, ok) {
  modal.querySelector("h2").textContent = title;
  fields.replaceChildren(...controls);
  const save = modal.querySelector(".primary");
  save.hidden = !ok;
  save.textContent = ok || "";
  modal.returnValue = "cancel";
  modal.showModal();
  return new Promise(
    (done) => (modal.onclose = () => done(modal.returnValue === "ok")),
  );
}
async function ask(title, value = "", ok = "Сохранить") {
  const input = el("input");
  input.value = value;
  input.autofocus = true;
  const p = dialog(title, [input], ok);
  input.select();
  if (await p) return input.value;
}
function go(v = "", p = "", grant = null) {
  access = grant;
  view = v;
  path = p;
  offset = 0;
  $("#search").value = "";
  $("#taken").value = "";
  $("#shareKind").value = "";
  filters.reset();
  clearTimeout(debounce);
  filters.hidden = v !== "tags";
  load(true);
}
Object.entries(views).forEach(([key, title], i) => {
  const b = button(
    title,
    () => go(key),
    ["folder", "star", "shared", "shared", "tags", "trash", "grid"][i],
  );
  b.dataset.view = key;
  $("#nav").append(b);
});
const dupeDialog = $("#duplicates"),
  dupeResults = $("#dupeResults"),
  dupeStatus = $("#dupeStatus"),
  dupeStart = $("#dupeStart"),
  dupeCancel = $("#dupeCancel"),
  dupeRefresh = $("#dupeRefresh"),
  dupeProgress = $("#dupeProgress");
let dupeFiles = [],
  dupeTimer,
  dupeSerial = 0;
function duplicateGroup(group) {
  const block = el("section");
  const count = group.length;
  const noun = { one: "файл", few: "файла", many: "файлов" }[
    new Intl.PluralRules("ru").select(count)
  ];
  block.append(el("h3", count + " " + noun + " · по " + size(group[0].size)));
  for (const file of group) {
    const row = el("div"),
      name = button(file.path || file.name, () => preview(file), "file"),
      download = el("a", "Скачать");
    if (file.grant) name.append(el("small", "Общий доступ"));
    download.href = content(file, { download: true });
    row.append(name, download);
    block.append(row);
  }
  return block;
}
async function duplicates(method = "GET", offset = 0) {
  clearTimeout(dupeTimer);
  const seq = ++dupeSerial;
  const paging = $("#duplicates footer");
  dupeStart.disabled = dupeCancel.disabled = dupeRefresh.disabled = true;
  dupeFiles = [];
  dupeResults.replaceChildren();
  paging.hidden = true;
  try {
    const data = (await api("duplicates" + query({ offset }), method)) ?? {
      state: "idle",
    };
    if (!dupeDialog.open || seq !== dupeSerial) return;
    const running = data.state === "running",
      done = data.state === "done";
    dupeStart.hidden = running;
    dupeStart.textContent = done ? "Новый поиск" : "Начать поиск";
    dupeCancel.hidden = !running && !done;
    dupeCancel.textContent = running ? "Остановить" : "Очистить список";
    dupeRefresh.hidden = !done;
    dupeProgress.hidden = !running;
    if (running) {
      if (data.total) {
        dupeProgress.max = data.total;
        dupeProgress.value = data.checked;
        dupeStatus.textContent =
          "Проверено файлов: " + data.checked + " из " + data.total;
      } else {
        dupeProgress.removeAttribute("value");
        dupeStatus.textContent = "Сравниваем размеры…";
      }
      dupeTimer = setTimeout(() => duplicates(), 1000);
    } else if (done) {
      dupeFiles = data.groups.flat();
      dupeResults.replaceChildren(...data.groups.map(duplicateGroup));
      dupeResults.scrollTop = 0;
      dupeStatus.textContent =
        (dupeFiles.length
          ? "Файлы с одинаковым содержимым"
          : "Совпадений нет") +
        (data.incomplete
          ? " · Изменённые или недоступные файлы пропущены"
          : "");
      paging.hidden = !offset && data.next == null;
      $("#dupePrev").disabled = !offset;
      $("#dupeNext").disabled = data.next == null;
      $("#dupePrev").onclick = () =>
        duplicates("GET", Math.max(0, offset - 10));
      $("#dupeNext").onclick = () => duplicates("GET", data.next);
    } else {
      dupeStatus.textContent =
        data.state === "limit"
          ? "Недостаточно памяти для всех совпадений."
          : data.state === "failed"
            ? "Поиск не завершён. Повторите попытку."
            : "Поиск работает в фоне. Результаты доступны 30 минут.";
    }
  } catch (err) {
    if (seq !== dupeSerial) return;
    dupeStatus.textContent = err.message;
    dupeProgress.hidden = dupeCancel.hidden = true;
    dupeRefresh.hidden = false;
    if (!$("#gate").hidden) dupeDialog.close();
  } finally {
    if (seq === dupeSerial)
      dupeStart.disabled = dupeCancel.disabled = dupeRefresh.disabled = false;
  }
}
const dupeOpen = button(
  "Дубликаты",
  () => {
    dupeStatus.textContent = "Проверяем состояние…";
    dupeDialog.showModal();
    duplicates();
  },
  "search",
);
dupeOpen.id = "dupeOpen";
$("#nav").append(dupeOpen);
dupeStart.onclick = () => duplicates("POST");
dupeCancel.onclick = () => duplicates("DELETE");
dupeRefresh.onclick = () => duplicates();
$("#dupeClose").onclick = () => dupeDialog.close();
dupeDialog.onclose = () => {
  clearTimeout(dupeTimer);
  ++dupeSerial;
  dupeFiles = [];
  dupeResults.replaceChildren();
  dupeStatus.textContent = "";
};
for (const [id, symbol] of Object.entries({
  upload: "upload",
  folder: "folder",
  searchBox: "search",
  filter: "filter",
  layout: "grid",
}))
  $("#" + id).prepend(icon(symbol));
$("#filter").onclick = () => (filters.hidden = !filters.hidden);
$("#layout").onclick = () => {
  $("#layout").replaceChildren(
    icon($("#list").classList.toggle("grid") ? "list" : "grid"),
  );
  pageWindow?.measure();
};
const pageSize = 100;
function paginate(total) {
  const last = Math.ceil(total / pageSize),
    current = offset / pageSize + 1;
  $("#pagination").hidden = last <= 1;
  if (last <= 1) return;
  function openPage(n) {
    if (!Number.isInteger(n) || n < 1 || n > last || n === current) return;
    clearTimeout(debounce);
    offset = (n - 1) * pageSize;
    load(true);
  }
  $("#prev").disabled = current === 1;
  $("#prev").onclick = () => openPage(current - 1);
  $("#next").disabled = current === last;
  $("#next").onclick = () => openPage(current + 1);
  $("#jump").hidden = last <= 7;
  $("#pageNumber").max = last;
  $("#pageNumber").value = current;
  $("#jump").onsubmit = (e) => {
    e.preventDefault();
    openPage($("#pageNumber").valueAsNumber);
  };
  const pages = $("#pages");
  pages.replaceChildren();
  const first = Math.max(2, Math.min(last - 5, current - 2));
  let previous = 0;
  const visible = new Set([1]);
  for (let n = first; n < Math.min(last, first + 5); n++) visible.add(n);
  visible.add(last);
  for (const n of visible) {
    if (n > previous + 1) pages.append(el("i", "…"));
    previous = n;
    const b = button(String(n), () => openPage(n));
    b.setAttribute("aria-label", "Страница " + n);
    if (n === current) b.setAttribute("aria-current", "page");
    pages.append(b);
  }
}
let debounce;
function refresh() {
  // Stop the old sort or filter immediately, even during the input debounce.
  stopPreviews?.();
  ++serial;
  offset = 0;
  clearTimeout(debounce);
  debounce = setTimeout(() => load(true), 180);
}
$("#search").oninput = refresh;
$("#shareKind").onchange = refresh;
$("#refreshShares").onclick = () => load();
filters.onsubmit = (e) => {
  e.preventDefault();
  refresh();
};
filters.onreset = refresh;
for (const b of document.querySelectorAll("[data-sort]"))
  b.onclick = () => {
    desc = sort === b.dataset.sort && !desc;
    sort = b.dataset.sort;
    refresh();
  };
async function load(resetScroll = false) {
  if (resetScroll) stopPreviews?.();
  const seq = ++serial,
    params = Object.fromEntries(
      [...new FormData(filters)].filter(([, v]) => v),
    );
  if (params.since) params.since = Date.parse(params.since) / 1000;
  const q = $("#search").value;
  let page;
  const gallery = view === "photos";
  const center = view === "shared";
  if (center)
    page = await api(
      "shares" +
        query({ q, kind: $("#shareKind").value, offset, limit: pageSize }),
    );
  else if (gallery)
    page = await api(
      "photos" +
        query({
          q,
          offset,
          limit: pageSize,
          date: $("#taken").value,
          gps: !$("#map").hidden,
        }),
    );
  else if (view === "received" && !access) {
    const visible = (await api("received")).filter((f) =>
      f.name.toLowerCase().includes(q.toLowerCase()),
    );
    page = {
      items: visible.slice(offset, offset + pageSize),
      total: visible.length,
      readonly: true,
    };
  } else
    page = await api(
      "files" +
        query({
          path,
          grant: access?.grant || 0,
          view: access ? "" : q && !view ? "all" : view,
          q,
          sort,
          desc,
          offset,
          limit: pageSize,
          ...params,
        }),
    );
  if (seq !== serial) return;
  if (offset && !page.items.length) {
    offset = page.total
      ? Math.floor((page.total - 1) / pageSize) * pageSize
      : 0;
    return load(true);
  }
  if (resetScroll) $("main").scrollTop = 0;
  $("#shell").hidden = false;
  $("#gate").hidden = true;
  menu.hidden = true;
  for (const b of $("#nav").children)
    b.classList.toggle("active", b.dataset.view === view);
  $("#upload").disabled = $("#folder").disabled =
    (!!view && !access) || page.readonly;
  $("#cameraOpen").hidden = !!view || !!access || page.readonly;
  $("#cameraOpen").onclick = () => camera.open(path);
  $("#crumb").replaceChildren(button(views[view], () => go(view)));
  if (access)
    $("#crumb").append(
      " / ",
      button(access.name, () => go("received", "", access)),
    );
  if (path)
    path.split("/").forEach((part, i, arr) =>
      $("#crumb").append(
        " / ",
        button(part, () =>
          go(access ? "received" : "", arr.slice(0, i + 1).join("/"), access),
        ),
      ),
    );
  if (page.readonly)
    $("#crumb").append(el("small", "Только чтение", "readonly"));
  rows = page.items;
  selected.clear();
  for (const id of ["#filter", "#layout", ".heading", "#upload", "#folder"])
    $(id).hidden = gallery || center;
  $("#shareTools").hidden = !center;
  $("#list").classList.toggle("shareCenter", center);
  $("#search").placeholder = center
    ? "Путь, пользователь или группа"
    : gallery
      ? "Имя файла или город"
      : "Поиск файлов";
  $("#photoTools").hidden = !gallery;
  $("#list").classList.toggle("photos", gallery);
  stopPreviews?.();
  $("#map").replaceChildren();
  badgeTimers.splice(0).forEach(clearTimeout);
  pageWindow?.stop();
  pageWindow = undefined;
  $("#list").replaceChildren();
  if (!center && page.total > 2 * pageSize && rows.length > 40)
    pageWindow = windowRows(rows, gallery);
  else
    $("#list").append(
      ...rows.map((f) =>
        (center ? sharedResource : gallery ? photoCard : row)(f),
      ),
    );
  if (center) {
    const ttl = Math.min(...rows.map((f) => f.sharing.remaining ?? Infinity));
    if (Number.isFinite(ttl))
      badgeTimers.push(
        setTimeout(
          () => {
            if (view === "shared") load();
          },
          Math.min((ttl + 1) * 1000, 2147483647),
        ),
      );
  }
  if (gallery && !$("#map").hidden) pins();
  if (gallery && page.pending) {
    const update = () => {
      if (serial === seq && $("#gate").hidden) {
        if (viewer.open || stopPreviews) setTimeout(update, 1200);
        else load();
      }
    };
    setTimeout(update, 2000);
  }
  selection();
  if (!rows.length) {
    const empty = el("div", null, "empty");
    empty.append(
      icon("folder"),
      el(
        "p",
        center
          ? q || $("#shareKind").value
            ? "Нет совпадений"
            : "Вы пока не открыли доступ к файлам или папкам"
          : q || view || Object.keys(params).length
            ? "Здесь пока нет файлов"
            : "Перетащите файлы сюда или нажмите «Загрузить»",
      ),
    );
    $("#list").append(empty);
  }
  $("#count").textContent =
    (rows.length
      ? offset + 1 + "–" + (offset + rows.length) + " из " + page.total
      : "Нет объектов") + (page.pending ? " · Индексация…" : "");
  paginate(page.total);
  startPreviews();
}
// Only trusted, bundled worker URLs are registered here.
const selectionPlugins = new Map();
function registerSelection(name, url) {
  if (selectionPlugins.has(name)) throw Error("Повторная регистрация модуля");
  const output = el("small");
  output.dataset.plugin = name;
  $("#bulk span").after(output);
  let worker, timer;
  function stop() {
    clearTimeout(timer);
    worker?.terminate();
    worker = null;
  }
  selectionPlugins.set(name, (sizes) => {
    stop();
    output.textContent = "";
    if (!sizes.some((n) => n !== null)) return;
    try {
      const current = new Worker(url);
      worker = current;
      current.onmessage = ({ data }) => {
        if (current !== worker) return;
        if (typeof data === "string") output.textContent = data.slice(0, 100);
        stop();
      };
      current.onerror = (e) => {
        e.preventDefault();
        if (worker === current) stop();
      };
      timer = setTimeout(stop, 2000);
      current.postMessage(sizes);
    } catch {
      stop();
    }
  });
}
registerSelection("size", "/plugins/selection-size.js");
let selectionTimer;
function notifySelection() {
  clearTimeout(selectionTimer);
  selectionTimer = setTimeout(() => {
    const sizes = Array.from(selected, (f) => (f.dir ? null : f.size));
    for (const run of selectionPlugins.values()) run(sizes);
  }, 60);
}

function selection() {
  notifySelection();
  move.disabled = del.disabled = [...selected].some((f) => f.readonly);
  zip.disabled = [...selected].some((f) => f.readonly && f.dir);
  $("#bulk").hidden = !selected.size;
  $("#bulk span").textContent = "Выбрано: " + selected.size;
  $("#all").disabled = !!(
    view === "trash" ||
    view === "received" ||
    !rows.length
  );
  $("#all").checked = !!rows.length && selected.size === rows.length;
  $("#all").indeterminate = selected.size > 0 && selected.size < rows.length;
}
$("#all").onchange = (e) => {
  const checked = e.target.checked;
  selected.clear();
  if (checked) for (const f of rows) if (!f.grant && !f.trash) selected.add(f);
  for (const box of document.querySelectorAll("#list input"))
    box.checked = checked && !box.disabled;
  selection();
};
function openFolder(f) {
  if (f.grant) go("received", f.path, access || f);
  else go("", f.path);
}
function shareIndicators(f, host) {
  const status = f.sharing;
  if (!status) return;
  const badges = el("b", null, "shareIndicators");
  function add(symbol, title) {
    const badge = el("i");
    badge.title = title;
    badge.setAttribute("role", "img");
    badge.setAttribute("aria-label", title);
    badge.append(icon(symbol));
    badges.append(badge);
    return badge;
  }
  if (status.link) {
    const badge = add(
      "shareLink",
      status.request ? "Ссылка для приёма файлов" : "Доступ по ссылке",
    );
    if (status.remaining != null) {
      const expires = status.expiresAt ?? Date.now() + status.remaining * 1000;
      function expire() {
        if (!badge.isConnected) return;
        const left = expires - Date.now();
        if (left > 0) return schedule(left);
        if (view === "shared") {
          load();
          return;
        }
        status.link = false;
        badge.remove();
        if (!badges.childElementCount) badges.remove();
      }
      function schedule(left) {
        const timer = setTimeout(expire, Math.min(left, 2147483647));
        if (status.expiresAt != null) f.badgeTimer = timer;
        else badgeTimers.push(timer);
      }
      schedule(expires - Date.now());
    }
  }
  if (status.user)
    add("shareUser", f.grant ? "Личный доступ" : "Доступ пользователям");
  if (status.group)
    add("shareGroup", f.grant ? "Доступ через группу" : "Доступ группам");
  if (badges.childElementCount) host.append(badges);
}
const badgeTimers = [];
const cameraImage = (f) =>
  ["image/heic", "image/heif", "image/x-raw"].includes(f.mime);
function hasPreview(f) {
  return (
    !f.dir &&
    !f.trash &&
    (cameraImage(f) ||
      /^(image\/(jpeg|png|gif|webp)|video\/(mp4|quicktime|ogg|webm))$/.test(
        f.mime,
      ))
  );
}
function row(f, image) {
  const r = el("div", null, "row"),
    box = el("input");
  box.type = "checkbox";
  box.checked = selected.has(f);
  box.disabled = !!f.trash || !!f.grant;
  box.setAttribute("aria-label", "Выбрать " + f.name);
  box.onchange = () => {
    if (box.checked) selected.add(f);
    else selected.delete(f);
    selection();
  };
  const name = button(
    "",
    () => (f.trash ? restore(f) : f.dir ? openFolder(f) : preview(f)),
    f.dir ? "folder" : "file",
  );
  name.className = "name";
  name.title = f.path;
  if (hasPreview(f)) {
    const frame = el("span", null, "filePreview");
    const img = image ?? thumbnail(f);
    if (img.dataset.video) frame.classList.add("movie");
    frame.append(name.firstChild, img);
    name.prepend(frame);
  }
  const label = el("span", f.name);
  if (f.owner) label.append(el("small", "От " + f.owner));
  if (f.tags.length) label.append(el("small", f.tags.join(" · ")));
  if (f.readonly) label.append(el("small", "Только чтение"));
  name.append(label);
  shareIndicators(f, name);
  const star = button("", () => mark(f, { favorite: !f.favorite }), "star");
  star.title = "Избранное";
  star.classList.toggle("star", f.favorite);
  star.disabled = !!f.trash || f.readonly || !!f.grant;
  const more = button("", (e) => context(e, f), "more");
  more.title = "Действия";
  r.oncontextmenu = (e) => context(e, f);
  r.append(
    box,
    name,
    el("span", date(f.modified)),
    el("span", f.dir ? "—" : size(f.size)),
    star,
    more,
  );
  return r;
}
document.addEventListener("click", () => (menu.hidden = true));
document.onkeydown = (e) => {
  if (e.key === "Escape") menu.hidden = true;
};
async function mark(f, data) {
  await api("files" + query({ path: f.path }), "PATCH", data);
  await load();
}
async function restore(f) {
  await api("restore" + query({ id: f.trash }), "POST");
  await load();
}
async function transfer(files, mode) {
  const to = await ask(
    mode === "copy" ? "Копировать в папку" : "Переместить в папку",
    path || "/",
    "Продолжить",
  );
  if (to == null) return;
  try {
    for (const f of files)
      await api(
        "files/" +
          mode +
          query({
            path: f.path,
            to: join(to.replace(/^\/+|\/+$/g, ""), f.name),
          }),
        "POST",
      );
  } finally {
    await load();
  }
}
async function remove(files) {
  if (
    !(await dialog(
      "Переместить в корзину?",
      [el("span", "Объектов: " + files.length)],
      "Удалить",
    ))
  )
    return;
  try {
    for (const f of files)
      await api("files" + query({ path: f.path }), "DELETE");
  } finally {
    await load();
  }
}
async function versions(f) {
  const list = await api("versions" + query({ path: f.path }));
  await dialog(
    "Предыдущие версии",
    list.length
      ? list.map((v) =>
          button("Восстановить · " + date(v.created * 1000), async () => {
            await api("versions" + query({ path: f.path, id: v.id }), "POST");
            modal.close();
            await load();
          }),
        )
      : [el("p", "Версий пока нет")],
  );
}
function labeled(title, control) {
  const label = el("label", title);
  label.append(control);
  return label;
}
function selectOptions(items) {
  const control = el("select");
  for (const [value, title] of items) control.append(new Option(title, value));
  return control;
}
const levels = [
  [1, "Чтение"],
  [3, "Чтение и изменение"],
  [5, "Чтение и передача доступа"],
  [7, "Изменение и передача доступа"],
];
async function copyActive(f) {
  const { url } = await api("share" + query({ path: f.path }));
  const value = location.origin + url;
  if (navigator.clipboard) {
    try {
      await navigator.clipboard.writeText(value);
      toast("Ссылка скопирована");
      return;
    } catch {}
  }
  const input = el("input");
  input.readOnly = true;
  input.value = value;
  const closed = dialog("Скопируйте ссылку", [input]);
  input.select();
  await closed;
}
async function editGrant(f, entry) {
  const allowed = entry.allowed || (f.readonly ? 1 : 7);
  const rights = selectOptions(levels.filter(([r]) => (r & allowed) === r));
  rights.value = entry.rights;
  if (
    !(await dialog(
      "Изменить права",
      [
        el("strong", f.name),
        labeled(entry.user || "Группа " + entry.group, rights),
        el("p", "Доступы, переданные этим получателем дальше, будут отозваны."),
      ],
      "Сохранить",
    ))
  )
    return;
  if (Number(rights.value) === entry.rights) return;
  await api(
    "grants" + query({ path: f.path, grant: entry.parent || 0 }),
    "POST",
    { user: entry.user, group: entry.group, rights: Number(rights.value) },
  );
  await load();
  toast("Права обновлены");
}
async function revokeResource(f) {
  if (
    !(await dialog(
      "Закрыть доступ к ресурсу?",
      [
        el("strong", "/" + f.path),
        el(
          "p",
          "Ссылка и все права, выданные на этот объект, будут отозваны. Файлы сохранятся. Отдельные разрешения на другие папки и файлы останутся.",
        ),
      ],
      "Отозвать все доступы",
    ))
  )
    return;
  await api("shares" + query({ path: f.path, id: f.id }), "DELETE");
  await load();
  toast("Доступы отозваны");
}
function sharedResource(f) {
  const card = el("section", null, "row resource");
  const head = el("div", null, "resourceHead");
  const title = el("div", null, "resourceTitle");
  title.append(
    el("strong", f.name),
    el("small", f.grant ? "Владелец · " + f.owner : "/" + f.path),
  );
  const manage = button("Управлять", () => permissions(f));
  head.append(icon(f.dir ? "folder" : "file"), title, manage);
  if (!f.grant) {
    const more = button("", (e) => context(e, f), "more");
    more.title = "Действия";
    head.append(more);
    card.oncontextmenu = (e) => context(e, f);
  }
  card.append(head);
  function line(symbol, name, detail, ...actions) {
    const row = el("div", null, "accessLine");
    const text = el("div");
    text.append(el("strong", name), el("small", detail));
    const actionsBox = el("div", null, "accessActions");
    actionsBox.append(...actions);
    row.append(icon(symbol), text, actionsBox);
    card.append(row);
  }
  if (f.link) {
    const l = f.link;
    const label = l.request
      ? "Приём файлов"
      : l.preview
        ? "Только предпросмотр"
        : "Публичная ссылка";
    line(
      "shareLink",
      label,
      [
        l.protected ? "С паролем" : "Без пароля",
        l.expires ? "До " + date(l.expires * 1000) : "Бессрочно",
      ].join(" · "),
      button("Копировать", () => copyActive(f)),
      button("Заменить", () => share(f, l.request)),
      button("Отозвать", () => revokeLink(f)),
    );
  }
  for (const entry of f.entries) {
    const actions = [];
    if (entry.mine && !f.readonly && (entry.allowed || 7) !== 1)
      actions.push(button("Изменить", () => editGrant(f, entry)));
    actions.push(
      button("Отозвать", async () => {
        await api("grants?id=" + entry.id, "DELETE");
        await load();
        toast("Доступ отозван");
      }),
    );
    line(
      entry.user ? "shareUser" : "shareGroup",
      entry.user || "Группа " + entry.group,
      levels.find(([n]) => n === entry.rights)?.[1] +
        (entry.mine ? "" : " · Через " + entry.issuer),
      ...actions,
    );
  }
  if (!f.grant && f.entries.length + Number(!!f.link) > 1) {
    const all = button("Отозвать все доступы", () => revokeResource(f));
    all.className = "revokeAll";
    card.append(all);
  }
  return card;
}
async function revokeLink(f) {
  await api("share" + query({ path: f.path }), "DELETE");
  toast("Ссылка отозвана");
  await load();
}

async function permissions(f) {
  const endpoint = "grants" + query({ path: f.path, grant: f.grant || 0 });
  const entries = await api(endpoint);
  const type = selectOptions([
    ["user", "Пользователь"],
    ["group", "Группа"],
  ]);
  const target = el("input");
  target.placeholder = "Логин или имя группы";
  target.autocomplete = "off";
  const rights = selectOptions(
    levels.filter(([r]) =>
      f.grant ? (f.rights & r) === r : !f.readonly || r === 1,
    ),
  );
  const controls = [
    el("strong", f.name),
    labeled("Кому открыть доступ", type),
    labeled("Логин или имя группы", target),
    labeled("Права", rights),
  ];
  if (f.dir)
    controls.push(
      el("p", "Доступ распространяется на все файлы и вложенные папки."),
    );
  if (!f.grant)
    controls.push(
      button("Публичная ссылка", async () => {
        await closeAccount();
        await share(f);
      }),
    );
  if (entries.length) controls.push(el("strong", "Уже имеют доступ"));
  for (const item of entries) {
    const text =
      (item.user || "Группа " + item.group) +
      " · " +
      levels.find(([n]) => n === item.rights)?.[1];
    controls.push(
      button("Отозвать · " + text, async () => {
        await closeAccount();
        await api("grants?id=" + item.id, "DELETE");
        toast("Доступ отозван");
        await load();
      }),
    );
  }
  if (await dialog("Управление доступом", controls, "Применить")) {
    if (!target.value.trim()) return toast("Укажите получателя");
    await api(endpoint, "POST", {
      [type.value]: target.value.trim(),
      rights: Number(rights.value),
    });
    toast("Права обновлены");
    await load();
  }
}
async function share(f, request = false) {
  const password = el("input");
  password.type = "password";
  password.autocomplete = "new-password";
  password.placeholder = "Необязательно, от 8 символов";
  const seconds = selectOptions([
    [86400, "Сутки"],
    [3600, "1 час"],
    [604800, "7 дней"],
    [2592000, "30 дней"],
    [0, "Бессрочно"],
  ]);
  const controls = [
    el("strong", f.name),
    el(
      "p",
      request
        ? "Гости могут только присылать файлы. Содержимое папки им недоступно."
        : f.dir
          ? "По ссылке без входа можно просматривать папку и скачивать файлы, включая все вложенные папки."
          : "По ссылке можно открыть файл без входа в учётную запись.",
    ),
    el(
      "p",
      "Новая ссылка заменит предыдущую. Для ограничения доступа задайте пароль.",
    ),
    labeled("Срок действия", seconds),
    labeled("Пароль", password),
  ];
  const download = selectOptions([
    ["yes", "Скачивание разрешено"],
    ["no", "Только предпросмотр"],
  ]);
  const max = el("input");
  max.type = "number";
  max.value = "10";
  max.min = 1;
  max.max = 1024;
  const types = el("input");
  types.value = "jpg,jpeg,png,webp,pdf,txt";
  if (request)
    controls.push(
      labeled("Лимит на файл, МиБ", max),
      labeled("Разрешённые расширения", types),
    );
  else if (!f.dir) controls.push(download);
  if (
    !(await dialog(
      request ? "Запрос файлов" : "Публичная ссылка",
      controls,
      "Создать",
    ))
  )
    return;
  const body = {
    password: password.value,
    seconds: Number(seconds.value),
    request,
    no_download: download.value === "no",
  };
  if (request) {
    body.max_bytes = Number(max.value) * 1048576;
    body.types = types.value
      .toLowerCase()
      .split(",")
      .map((t) => t.trim())
      .filter(Boolean);
    if (!body.types.length) return toast("Укажите форматы");
  }
  const { url } = await api("share" + query({ path: f.path }), "POST", body);
  const input = el("input");
  input.readOnly = true;
  input.value = location.origin + url;
  const result = dialog(
    request
      ? "Ссылка для загрузки"
      : f.dir
        ? "Ссылка на папку"
        : "Ссылка на файл",
    [input],
    "Копировать",
  );
  input.select();
  if (await result) {
    if (navigator.clipboard) await navigator.clipboard.writeText(input.value);
    else window.prompt("Скопируйте ссылку", input.value);
  }
  await load();
}
async function replaceShared(f) {
  const input = el("input");
  input.type = "file";
  if (
    !(await dialog("Заменить файл", [el("p", f.name), input], "Загрузить")) ||
    !input.files.length
  )
    return;
  const r = await fetch(
    "/api/files" + query({ path: f.path, grant: f.grant }),
    {
      method: "PUT",
      headers: { "X-Cloud": "1", "X-CSRF-Token": account.csrf },
      body: input.files[0],
    },
  );
  if (!r.ok) throw Error("Не удалось заменить файл");
  await load();
}
function context(e, f) {
  e.preventDefault();
  e.stopPropagation();
  menu.replaceChildren();
  const add = (name, fn) => {
    const action = button(name, fn);
    if (name === "Удалить") action.className = "danger";
    menu.append(action);
  };
  function sharingMenu() {
    add("Управление доступом", () => permissions(f));
    add(f.dir ? "Публичная ссылка" : "Поделиться", () => share(f));
    if (f.sharing?.link) add("Отозвать ссылку", () => revokeLink(f));
  }
  if (view === "shared") {
    sharingMenu();
    if (f.dir && !f.readonly) add("Запрос файлов", () => share(f, true));
  } else if (f.grant) {
    if (f.dir) add("Открыть", () => openFolder(f));
    else {
      add("Скачать", () => location.assign(content(f, { download: true })));
      if (f.rights & 2) add("Заменить файл", () => replaceShared(f));
    }
    if (!f.path && f.rights & 4)
      add("Управление доступом", () => permissions(f));
  } else if (f.readonly) {
    if (f.dir) add("Открыть", () => go("", f.path));
    else add("Скачать", () => location.assign(content(f, { download: true })));
    sharingMenu();
  } else if (f.trash) add("Восстановить", () => restore(f));
  else {
    add(f.dir ? "Скачать ZIP" : "Скачать", () =>
      location.assign(content(f, f.dir ? { zip: true } : { download: true })),
    );
    add("Переименовать", async () => {
      const name = await ask("Новое имя", f.name);
      if (!name || name.includes("/")) return;
      await api(
        "files/move" +
          query({
            path: f.path,
            to: join(f.path.split("/").slice(0, -1).join("/"), name),
          }),
        "POST",
      );
      await load();
    });
    add("Переместить", () => transfer([f], "move"));
    add("Копировать", () => transfer([f], "copy"));
    add("Теги", async () => {
      const tags = await ask("Теги через запятую", f.tags.join(", "));
      if (tags != null)
        await mark(f, {
          tags: tags
            .split(",")
            .map((t) => t.trim())
            .filter(Boolean),
        });
    });
    if (!f.dir) {
      add("Версии", () => versions(f));
    }
    sharingMenu();
    if (f.dir) add("Запрос файлов", () => share(f, true));
    add("Удалить", () => remove([f]));
  }
  menu.hidden = false;
  menu.style.left =
    Math.max(0, Math.min(e.clientX, innerWidth - menu.offsetWidth - 12)) + "px";
  menu.style.top =
    Math.max(0, Math.min(e.clientY, innerHeight - menu.offsetHeight - 12)) +
    "px";
}
const [zip, move, del] = document.querySelectorAll("#bulk button");
zip.onclick = async () => {
  const blob = await api(
    "zip",
    "POST",
    [...selected].map((f) => f.path),
  );
  const a = el("a");
  a.href = URL.createObjectURL(blob);
  a.download = "MyCloud.zip";
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 60000);
};
move.onclick = () => transfer([...selected], "move");
del.onclick = () => remove([...selected]);
$("#folder").onclick = async () => {
  const name = await ask("Новая папка", "", "Создать");
  if (!name || name.includes("/")) return;
  await api(
    "files" + query({ path: join(path, name), grant: access?.grant || 0 }),
    "POST",
  );
  await load();
};
$("#upload").onclick = () => $("#picker").click();
$("#picker").onchange = (e) => upload([...e.target.files]);
document.ondragover = (e) => {
  e.preventDefault();
  if (!$("#upload").disabled) document.body.classList.add("drag");
};
document.ondragleave = () => document.body.classList.remove("drag");
document.ondrop = (e) => {
  e.preventDefault();
  document.body.classList.remove("drag");
  if (!$("#upload").disabled) upload([...e.dataTransfer.files]);
};
async function upload(files) {
  const bar = $("#progress"),
    target = path,
    grant = access?.grant || 0;
  bar.hidden = false;
  bar.value = 0;
  bar.max = files.length || 1;
  try {
    const groups = new Map();
    for (const file of files) {
      if (!groups.has(file.name)) groups.set(file.name, []);
      groups.get(file.name).push(file);
    }
    const waiting = groups.values();
    let progress = 0,
      failed;
    async function worker() {
      for (const group of waiting) {
        for (const file of group) {
          if (failed) return;
          let last = 0;
          const advance = (value) => {
            progress += value - last;
            last = value;
            bar.value = progress;
          };
          try {
            await new Promise((ok, fail) => {
              const xhr = new XMLHttpRequest();
              xhr.open(
                "PUT",
                "/api/files" + query({ path: join(target, file.name), grant }),
              );
              xhr.setRequestHeader("X-Cloud", "1");
              xhr.setRequestHeader("X-CSRF-Token", account.csrf);
              xhr.upload.onprogress = (e) => {
                if (e.lengthComputable) advance(e.loaded / (e.total || 1));
              };
              xhr.onerror = xhr.onabort = () =>
                fail(Error("Ошибка загрузки " + file.name));
              xhr.onload = () =>
                xhr.status === 507
                  ? fail(Error("Превышена квота владельца · " + file.name))
                  : xhr.status >= 200 && xhr.status < 300
                    ? ok()
                    : xhr.onerror();
              xhr.send(file);
            });
            advance(1);
          } catch (e) {
            failed = e;
            return;
          }
        }
      }
    }
    await Promise.all(Array.from({ length: Math.min(groups.size, 4) }, worker));
    if (failed) throw failed;
  } finally {
    bar.hidden = true;
    $("#picker").value = "";
    await load();
  }
}
const viewer = $("#viewer"),
  article = $("article"),
  plugins = new Map();
export function registerViewer(mime, render) {
  plugins.set(mime, render);
}
let current, scale, captureRequest;
const photoInfo = $("#photoInfo"),
  photoDetails = $("#photoDetails");
function toggleDetails(open) {
  photoInfo.setAttribute("aria-expanded", String(open));
  photoDetails.hidden = !open;
  photoDetails.replaceChildren();
}
photoInfo.onclick = () => {
  toggleDetails(photoDetails.hidden);
  const label = $("#viewer .capture");
  if (photoDetails.hidden && label.dataset.loaded) captureRequest?.abort();
  else showCapture(current, label);
};
function renderDetails(data, day, time) {
  const list = el("dl");
  const add = (name, value) =>
    list.append(el("dt", name), el("dd", value || "Нет данных"));
  add("Дата съёмки", day && day + " · " + time);
  add("Смещение от UTC", data.offset || "Неизвестно");
  add("Камера", data.camera);
  add("Объектив", data.lens);
  if (data.gps?.place) add("Рядом с", data.gps.place);
  add(
    "Координаты GPS",
    data.gps &&
      [data.gps.lat, data.gps.lon].map((n) => n.toFixed(6)).join(", "),
  );
  photoDetails.replaceChildren(el("h2", "Сведения о снимке"), list);
}
async function showCapture(f, label) {
  captureRequest?.abort();
  const request = new AbortController();
  captureRequest = request;
  const full = !photoDetails.hidden;
  if (full) photoDetails.replaceChildren(el("p", "Читаем сведения…"));
  try {
    const response = await fetch(mediaUrl(full ? "metadata" : "capture", f), {
      signal: request.signal,
    });
    if (!response.ok) throw Error();
    const data = await response.json();
    if (request.signal.aborted) return;
    // The local camera clock must survive a different browser timezone.
    const stamp = data.captured_at;
    const [date, time] = stamp?.split("T") ?? [];
    const day = date?.split("-").reverse().join(".");
    label.textContent = stamp
      ? "Снято " + day + " в " + time.slice(0, 5)
      : "Дата съёмки неизвестна";
    label.title = stamp?.replace("T", " ") ?? "";
    label.dataset.loaded = "1";
    if (full) renderDetails(data, day, time);
  } catch {
    if (request.signal.aborted) return;
    delete label.dataset.loaded;
    label.textContent = "Дата съёмки недоступна";
    label.title = "";
    if (full) photoDetails.replaceChildren(el("p", "Сведения недоступны"));
  }
}
function releasePlayer() {
  $("#convert").onclick = null;
  for (const player of article.querySelectorAll("video,audio")) {
    player.onerror = null;
    player.onloadeddata = null;
    player.pause();
    player.removeAttribute("src");
    player.load();
  }
}
function preview(f) {
  releasePlayer();
  for (const tile of document.querySelectorAll(".tile:has(video[src])"))
    tile.onpointerleave?.();
  current = f;
  scale = 1;
  const url = content(f),
    type = f.mime.split("/")[0];
  let node = plugins.get(f.mime)?.(url, f);
  if (!node) {
    if (type === "image") node = el("img");
    else if (["audio", "video"].includes(type)) {
      node = el(type);
      node.controls = true;
    } else if (["application/pdf", "text/plain"].includes(f.mime))
      node = el("iframe");
    else node = el("p", "Предпросмотр недоступен. Скачайте файл для открытия.");
    if (cameraImage(f)) {
      node.alt = "Миниатюра " + f.name;
      node.onerror = () =>
        node.replaceWith(
          el("p", "Предпросмотр недоступен. Скачайте оригинал для открытия."),
        );
      node.src = mediaUrl("thumb", f);
    } else node.src = url;
  }
  const convert = $("#convert");
  convert.hidden = node.tagName !== "VIDEO";
  convert.disabled = false;
  article.replaceChildren(node);
  if (!convert.hidden) {
    node.playsInline = true;
    const message = el("p", "", "playbackNotice");
    message.setAttribute("role", "status");
    article.append(message);
    let converting = false;
    node.onerror = () => {
      convert.disabled = false;
      message.textContent = converting
        ? "Не удалось преобразовать видео. Повторите позже или скачайте оригинал."
        : "Браузер не смог открыть видео. Выберите «Совместимый MP4» или скачайте оригинал.";
    };
    node.onloadeddata = () => {
      message.textContent = "";
    };
    convert.onclick = () => {
      converting = true;
      convert.disabled = true;
      message.textContent = "Готовим совместимый MP4…";
      node.src = mediaUrl("transcode", f);
      node.play().catch((error) => {
        if (error.name === "NotAllowedError" && node.isConnected)
          message.textContent = "Нажмите кнопку воспроизведения.";
      });
    };
  }
  captureRequest?.abort();
  photoInfo.hidden = type !== "image";
  if (photoInfo.hidden) toggleDetails(false);
  const info = $("#viewer span");
  info.textContent = f.name + " · " + size(f.size);
  if (type === "image") {
    const label = el("small", "Дата съёмки…", "capture");
    info.append(label);
    showCapture(f, label);
  } else info.append(" · " + date(f.modified));
  $("#viewer a").href = content(f, { download: true });
  if (!viewer.open) viewer.showModal();
}
function step(n) {
  const files = dupeDialog.open ? dupeFiles : rows.filter((f) => !f.dir);
  preview(files[(files.indexOf(current) + n + files.length) % files.length]);
}
$("#left").onclick = () => step(-1);
$("#right").onclick = () => step(1);
$("#close").onclick = () => viewer.close();
viewer.onclose = () => {
  releasePlayer();
  captureRequest?.abort();
  toggleDetails(false);
  article.replaceChildren();
  if (document.fullscreenElement) document.exitFullscreen();
};
$("#full").onclick = () =>
  document.fullscreenElement
    ? document.exitFullscreen()
    : viewer.requestFullscreen();
$("#zoom").onclick = () => {
  scale = scale >= 3 ? 1 : scale + 0.5;
  article.firstChild.style.transform = "scale(" + scale + ")";
};
viewer.onkeydown = (e) => {
  if (e.key === "ArrowRight") step(1);
  if (e.key === "ArrowLeft") step(-1);
};
function closeAccount() {
  return new Promise((resolve) => {
    modal.addEventListener("close", () => resolve(), { once: true });
    modal.close("cancel");
  });
}
async function changePassword() {
  await closeAccount();
  const controls = [];
  function field(title, autocomplete) {
    const label = el("label", title);
    const input = el("input");
    input.type = autocomplete === "one-time-code" ? "text" : "password";
    input.autocomplete = autocomplete;
    input.required = true;
    label.append(input);
    controls.push(label);
    return input;
  }
  const current = field("Текущий пароль", "current-password");
  current.autofocus = true;
  const next = field("Новый пароль (минимум 12 символов)", "new-password");
  next.minLength = 12;
  const repeat = field("Повторите новый пароль", "new-password");
  const otp = account.totp ? field("Код 2FA", "one-time-code") : null;
  if (otp) {
    otp.inputMode = "numeric";
    otp.pattern = "[0-9]{6}";
  }
  const failure = el("strong");
  failure.setAttribute("role", "alert");
  controls.push(
    el(
      "p",
      "Изменится локальный пароль. На всех устройствах потребуется повторный вход. Токены WebDAV продолжат работать. Резервные коды и доверие к устройствам будут отменены.",
    ),
    failure,
  );
  const form = modal.querySelector("form");
  const save = form.querySelector(".primary");
  const cancel = form.querySelector('[value="cancel"]');
  cancel.formNoValidate = true;
  form.onkeydown = (event) => {
    if (event.key === "Enter" && event.target.tagName === "INPUT") {
      event.preventDefault();
      if (!save.disabled) form.requestSubmit(save);
    }
  };
  modal.oncancel = (e) => {
    if (save.disabled) e.preventDefault();
  };
  form.onsubmit = async (e) => {
    if (e.submitter === cancel) return;
    e.preventDefault();
    if (save.disabled) return;
    if (next.value !== repeat.value) {
      failure.textContent = "Пароли не совпадают";
      repeat.select();
      return;
    }
    save.disabled = cancel.disabled = true;
    failure.textContent = "";
    try {
      await api("password", "POST", {
        current_password: current.value,
        new_password: next.value,
        code: otp?.value,
      });
      modal.close("ok");
      location.reload();
    } catch (err) {
      if ($("#shell").hidden) modal.close("cancel");
      failure.textContent = err.message;
    } finally {
      save.disabled = cancel.disabled = false;
    }
  };
  await dialog("Смена пароля", controls, "Сменить пароль");
  form.onsubmit = form.onkeydown = modal.oncancel = null;
  cancel.formNoValidate = false;
  fields.replaceChildren();
}
async function backupSettings() {
  await closeAccount();
  const cfg = await api("backup-settings");
  const form = modal.querySelector("form");
  const save = form.querySelector(".primary");
  const cancel = form.querySelector('[value="cancel"]');
  const panel = el("div", null, "backupPanel");
  const status = el("div", null, "backupStatus");
  const toggle = el("label", "Автоматическое копирование");
  const enabled = el("input");
  enabled.type = "checkbox";
  enabled.setAttribute("role", "switch");
  enabled.checked = cfg.enabled && cfg.timer_active;
  toggle.append(enabled);
  const note = el("p");
  status.append(toggle, note);
  const destination = el("input");
  destination.value = cfg.destination;
  destination.placeholder = "Абсолютный путь на сервере";
  destination.autocomplete = "off";
  destination.maxLength = 1024;
  const pathLabel = el("label", "Папка для резервных копий");
  pathLabel.append(destination);
  const hint = el(
    "p",
    "Выберите существующую личную папку в корне отдельного диска. Оригиналы архива не копируются.",
  );
  const grid = el("div", null, "backupGrid");
  function entry(title, value, min, max) {
    const label = el("label", title);
    const input = el("input");
    input.type = min === undefined ? "time" : "number";
    if (min !== undefined) {
      input.min = min;
      input.max = max;
      input.required = true;
    }
    input.value = value ?? "";
    label.append(input);
    grid.append(label);
    return input;
  }
  const utc = entry("Ежедневно, UTC", cfg.utc);
  const windowSize = entry("Окно запуска, мин", cfg.window_minutes, 1, 720);
  const outage = entry("Лимит простоя, с", cfg.outage_seconds, 1, 3600);
  const gib = 1024 ** 3;
  const initialReserve = String(Number(cfg.reserve_bytes) / gib);
  const reserve = entry(
    "Свободный резерв, ГиБ",
    initialReserve,
    1 / gib,
    2 ** 33,
  );
  reserve.step = "any";
  const attempts = entry("Всего попыток", cfg.max_attempts, 1, 5);
  const retry = entry("Пауза между попытками, мин", cfg.retry_minutes, 1, 120);
  const failure = el("small");
  failure.setAttribute("role", "alert");
  const mode = el("div", null, "backupStatus");
  const modeLabel = el("label", "Инкрементные копии");
  const incremental = el("input");
  incremental.type = "checkbox";
  incremental.checked = cfg.incremental;
  modeLabel.append(incremental);
  mode.append(
    modeLabel,
    el(
      "p",
      "Неизменённые файлы занимают место один раз. Нужна поддержка жёстких ссылок. Проверка может увеличить простой.",
    ),
  );
  panel.append(status, pathLabel, hint, mode, grid, failure);
  function refresh() {
    destination.required = utc.required = outage.required = enabled.checked;
    note.textContent = enabled.checked
      ? "На время копирования сервис остановится. Все веб-сеансы завершатся."
      : "Расписание выключено. Можно сохранить настройки без выбора диска.";
    status.classList.toggle("armed", enabled.checked);
  }
  enabled.onchange = refresh;
  refresh();
  if (cfg.enabled && !cfg.timer_active)
    note.textContent =
      "Таймер не работает. Проверьте настройки перед включением.";
  cancel.formNoValidate = true;
  form.onkeydown = (event) => {
    if (event.key === "Enter" && event.target.tagName === "INPUT") {
      event.preventDefault();
      if (!save.disabled) form.requestSubmit(save);
    }
  };
  modal.oncancel = (e) => {
    if (save.disabled) e.preventDefault();
  };
  form.onsubmit = async (e) => {
    if (e.submitter === cancel) return;
    e.preventDefault();
    if (save.disabled) return;
    failure.textContent = "";
    if (
      enabled.checked &&
      !window.confirm(
        "Включить ежедневное копирование в " +
          utc.value +
          " UTC? Если окно запуска уже открыто, сервис может остановиться в ближайшую минуту.",
      )
    )
      return;
    const body = {
      revision: cfg.revision,
      enabled: enabled.checked,
      incremental: incremental.checked,
      destination: destination.value.trim(),
      utc: utc.value || null,
      outage_seconds: outage.value ? Number(outage.value) : null,
      window_minutes: Number(windowSize.value),
      max_attempts: Number(attempts.value),
      retry_minutes: Number(retry.value),
      reserve_bytes:
        reserve.value === initialReserve
          ? cfg.reserve_bytes
          : String(Math.round(Number(reserve.value) * gib)),
    };
    save.disabled = cancel.disabled = true;
    panel.inert = true;
    try {
      const updated = await api("backup-settings", "PUT", body);
      modal.close("ok");
      toast(
        updated.enabled && updated.timer_active
          ? "Расписание включено"
          : "Настройки сохранены. Расписание выключено",
      );
    } catch (err) {
      if ($("#shell").hidden) modal.close("cancel");
      failure.textContent = err.message;
    } finally {
      panel.inert = false;
      save.disabled = cancel.disabled = false;
    }
  };
  modal.classList.add("backupDialog");
  await dialog("Резервное копирование", [panel], "Сохранить");
  modal.classList.remove("backupDialog");
  form.onsubmit = form.onkeydown = modal.oncancel = null;
  cancel.formNoValidate = false;
  fields.replaceChildren();
}
function quotaInfo(q) {
  const block = el("div", null, "quotaInfo");
  const limit = q.limit === null ? "без ограничений" : "из " + size(q.limit);
  block.append(el("strong", "Файлы · " + size(q.live) + " " + limit));
  if (q.limit !== null) {
    const meter = el("progress");
    meter.max = Math.max(1, q.limit);
    meter.value = q.live;
    meter.setAttribute("aria-label", "Использование квоты");
    block.append(meter);
    if (q.live > q.limit)
      block.append(
        el("small", "Лимит превышен. Доступно только уменьшение объёма."),
      );
  }
  block.append(
    el(
      "span",
      "Вне квоты · версии " +
        (q.versions === null ? "—" : size(q.versions)) +
        " · корзина " +
        size(q.trash),
    ),
  );
  return block;
}
async function adminDirectory() {
  await closeAccount();
  const panel = el("section", null, "adminDirectory");
  const tabs = el("div", null, "directoryTabs");
  const rows = el("ul");
  const pager = el("div", null, "directoryPager");
  const page = el("span");
  page.setAttribute("aria-live", "polite");
  const details = el("div", null, "directoryDetails");
  const failure = el("small");
  failure.setAttribute("role", "alert");
  let resource, cursors, next, selected;
  const previous = button("Назад", () =>
    loadPage(resource, cursors.slice(0, -1), selected),
  );
  const forward = button("Далее", () =>
    loadPage(resource, [...cursors, next], selected),
  );
  const users = button("Пользователи", () => loadPage("users"));
  const groups = button("Группы", () => loadPage("groups"));
  tabs.append(users, groups);
  pager.append(previous, page, forward);
  panel.append(tabs, details, failure, rows, pager);

  function lock() {
    failure.textContent = "";
    for (const b of panel.querySelectorAll("button,input")) b.disabled = true;
  }
  async function change(url, method, body, message, exit = false) {
    if (!window.confirm(message)) return;
    lock();
    try {
      await api(url, method, body);
      if (exit) {
        location.reload();
        return;
      }
      await loadPage(resource, [0], selected);
    } catch (e) {
      await loadPage(resource, cursors, selected);
      failure.textContent = e.message;
    }
  }
  function userDetails(result) {
    const title = el("strong", result.name);
    const role = result.admin
      ? "Снять права администратора"
      : "Назначить администратором";
    const note = result.admin
      ? "Административный доступ прекратится сразу."
      : "Для новых прав потребуется вход с локальным паролем.";
    const toggle = button(role, () =>
      change(
        "users",
        "PATCH",
        { id: selected.id, admin: !result.admin },
        role + " · " + result.name + "? " + note,
        result.name === account.user,
      ),
    );
    const input = el("input");
    input.inputMode = "numeric";
    input.placeholder = "Без ограничений";
    input.setAttribute("aria-label", "Квота в байтах");
    input.value = result.quota.limit ?? "";
    const line = el("div", null, "directoryAdd");
    line.append(
      input,
      button("Сохранить квоту", () => {
        const raw = input.value.trim();
        const bytes = raw === "" ? null : Number(raw);
        if (raw && (!/^\d+$/.test(raw) || !Number.isSafeInteger(bytes))) {
          failure.textContent =
            "Укажите целое число байт от 0 до 9007199254740991";
          return;
        }
        return change(
          "quota",
          "PUT",
          { id: selected.id, bytes },
          "Квота для " +
            result.name +
            " · " +
            (bytes === null ? "без ограничений" : bytes + " Б") +
            "?",
        );
      }),
    );
    details.append(
      title,
      quotaInfo(result.quota),
      el("span", "Лимит в байтах · пустое поле снимает ограничение"),
      line,
      toggle,
      el(
        "p",
        "Веб-сеансы · " +
          result.total +
          "   /   Токены WebDAV · " +
          result.dav_tokens,
      ),
    );
  }
  function groupDetails() {
    const form = el("div", null, "directoryAdd");
    const input = el("input");
    input.placeholder = "Логин участника";
    input.setAttribute("aria-label", input.placeholder);
    input.maxLength = 64;
    const add = button("Добавить", () => {
      const user = input.value.trim();
      if (user)
        change(
          "groups",
          "POST",
          { group: selected.name, user },
          "Добавить " + user + " в группу " + selected.name + "?",
        );
      else input.focus();
    });
    input.onkeydown = (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        add.click();
      }
    };
    form.append(input, add);
    details.append(el("strong", "Участники · " + selected.name), form);
  }
  function sessionRow(entry, row) {
    const time = (t) => new Date(t * 1000).toLocaleString("ru-RU");
    const label =
      (entry.current ? "Этот сеанс" : "Веб-сеанс") +
      " · " +
      entry.id.slice(0, 8);
    const info = el("div");
    info.append(
      el("strong", label),
      el("span", "Вход " + time(entry.created)),
      el("span", "До " + time(entry.expires)),
    );
    const end = button("Завершить", () =>
      change(
        "sessions",
        "DELETE",
        { uid: selected.id, session: entry.id },
        "Завершить сеанс " +
          selected.name +
          " · " +
          entry.id.slice(0, 8) +
          "? Остальные сеансы и токены WebDAV сохранятся.",
        entry.current,
      ),
    );
    row.append(info, end);
  }
  function directoryRow(entry, row) {
    const group = resource === "groups";
    const item = button(
      entry.name,
      () => loadPage(group ? "members" : "sessions", [0], entry),
      group ? "shareGroup" : "shareUser",
    );
    item.className = "directoryEntry";
    item.append(
      el(
        "span",
        group ? "Участники" : entry.admin ? "Администратор" : "Пользователь",
      ),
    );
    row.append(item);
  }
  async function loadPage(kind, history = [0], target = null) {
    lock();
    const cursor = history.at(-1);
    const params = {
      limit: 8,
      [kind === "sessions" ? "offset" : "since"]: cursor,
    };
    if (target) params.id = target.id;
    try {
      const result = await api(kind + query(params));
      if (kind === "sessions")
        result.quota = await api("quota?id=" + target.id);
      resource = kind;
      cursors = history;
      selected = target;
      next = result.next;
      const people = kind === "users" || kind === "sessions";
      users.setAttribute("aria-pressed", people);
      groups.setAttribute("aria-pressed", !people);
      details.replaceChildren();
      if (kind === "sessions") userDetails(result);
      if (kind === "members") groupDetails();
      rows.replaceChildren();
      for (const entry of result.items) {
        const row = el("li");
        if (kind === "sessions") sessionRow(entry, row);
        else if (kind === "members") {
          row.append(
            el("strong", entry.name),
            button("Исключить", () =>
              change(
                "groups",
                "DELETE",
                { group: target.name, user: entry.name },
                "Исключить " +
                  entry.name +
                  " из группы " +
                  target.name +
                  "? Доступ через эту группу прекратится.",
              ),
            ),
          );
        } else directoryRow(entry, row);
        rows.append(row);
      }
      const empty = {
        users: "Нет пользователей",
        groups: "Групп пока нет",
        sessions: "Нет активных веб-сеансов",
        members: "Нет участников",
      };
      if (!result.items.length) rows.append(el("li", empty[kind]));
      page.textContent = "Стр. " + history.length;
      previous.disabled = history.length === 1;
      forward.disabled = next === null;
    } catch (e) {
      details.replaceChildren();
      rows.replaceChildren(el("li", e.message));
      page.textContent = "";
    } finally {
      users.disabled = groups.disabled = false;
    }
  }
  modal.classList.add("directoryDialog");
  try {
    const done = dialog("Администрирование", [panel]);
    await loadPage("users", [0]);
    await done;
  } finally {
    modal.classList.remove("directoryDialog");
    panel.remove();
  }
}
function credentialField(
  title,
  autocomplete = "one-time-code",
  required = true,
) {
  const label = el("label", title),
    input = el("input");
  input.type = autocomplete === "off" ? "text" : "password";
  input.autocomplete = autocomplete;
  input.required = required;
  label.append(input);
  return [label, input];
}

$("#resetPassword").onclick = async () => {
  const [user, name] = credentialField("Логин", "off");
  name.value = $("#username").value;
  const [backup, recovery] = credentialField("Резервный код");
  const [factor, code] = credentialField(
    "Новый код из приложения, если включена 2FA",
    "one-time-code",
    false,
  );
  const [password, next] = credentialField(
    "Новый пароль (минимум 12 символов)",
    "new-password",
  );
  const [confirmation, repeat] = credentialField(
    "Повторите новый пароль",
    "new-password",
  );
  next.minLength = 12;
  try {
    if (
      !(await dialog(
        "Восстановление пароля",
        [
          el(
            "p",
            "Нужен заранее сохранённый резервный код. Сброс завершит сеансы и отзовёт токены WebDAV, доверенные устройства и все резервные коды.",
          ),
          user,
          backup,
          factor,
          password,
          confirmation,
        ],
        "Сбросить пароль",
      ))
    )
      return;
    if (next.value !== repeat.value) throw Error("Пароли не совпадают");
    await api("reset", "POST", {
      user: name.value,
      recovery: recovery.value.trim(),
      code: code.value.trim(),
      new_password: next.value,
    });
    $("#username").value = name.value;
    $("#pass").value = $("#otp").value = "";
    $("#failure").textContent = "Пароль изменён. Войдите с новым паролем.";
  } catch (e) {
    $("#failure").textContent = e.message;
  } finally {
    for (const input of [recovery, code, next, repeat]) input.value = "";
  }
};

async function securityPanel() {
  await closeAccount();
  const [recovery, devices] = await Promise.all([
    api("recovery"),
    api("devices"),
  ]);
  async function change(route, method, title, enroll = false) {
    await closeAccount();
    const [password, current] = credentialField(
      "Текущий пароль",
      "current-password",
    );
    const [factor, code] = credentialField("Новый код из приложения");
    const [name, label] = credentialField("Название устройства", "off");
    const controls = [password];
    if (account.totp) controls.push(factor);
    if (enroll) controls.unshift(name);
    try {
      if (!(await dialog(title, controls, "Подтвердить"))) return;
      const result = await api(route, method, {
        current_password: current.value,
        code: code.value.trim(),
        label: label.value,
      });
      if (!result?.codes) {
        toast("Настройки сохранены");
        return;
      }
      const area = el("textarea");
      area.readOnly = true;
      area.rows = 10;
      area.value = result.codes.join("\n");
      await dialog("Сохраните резервные коды", [
        el(
          "p",
          "Каждый код действует один раз до " +
            date(result.expires * 1000) +
            ". Сохраните коды отдельно от пароля. Повторный просмотр недоступен.",
        ),
        area,
      ]);
      area.value = "";
    } finally {
      current.value = code.value = "";
    }
  }
  const controls = [
    el(
      "p",
      "Осталось резервных кодов: " +
        recovery.remaining +
        (recovery.expires ? " · до " + date(recovery.expires * 1000) : ""),
    ),
    el(
      "p",
      "Код можно использовать для сброса пароля или вместо кода 2FA при входе с паролем. Новый набор отменяет предыдущий.",
    ),
    button("Выпустить 10 кодов", () =>
      change("recovery", "POST", "Заменить резервные коды?"),
    ),
  ];
  if (recovery.remaining)
    controls.push(
      button("Отозвать все коды", () =>
        change("recovery", "DELETE", "Отозвать все коды?"),
      ),
    );
  controls.push(el("h3", "Доверенные устройства"));
  if (account.totp && location.protocol === "https:") {
    controls.push(
      el(
        "p",
        "На 30 дней можно входить в этом браузере по паролю без кода 2FA. Выход отменит доверие. Отзыв не завершает открытые сеансы.",
      ),
      button("Доверять этому браузеру", () =>
        change("devices", "POST", "Доверять браузеру 30 дней?", true),
      ),
    );
  } else
    controls.push(
      el(
        "p",
        "Чтобы добавить устройство, включите 2FA и подключитесь по HTTPS.",
      ),
    );
  for (const item of devices)
    controls.push(
      button(
        "Отозвать · " + item.label + " · до " + date(item.expires * 1000),
        () => change("devices?id=" + item.id, "DELETE", "Отозвать доверие?"),
      ),
    );
  await dialog("Коды и устройства", controls);
}

$("#account").onclick = async () => {
  signedIn(await api("session"));
  const tokens = await api("tokens");
  const controls = [
    quotaInfo(await api("quota")),
    el(
      "p",
      "WebDAV · " +
        location.origin +
        "/remote.php/dav/files/" +
        account.user +
        "/",
    ),
    button("Сменить пароль", changePassword),
    button("Коды и устройства", securityPanel),
    button("Выпустить токен WebDAV", async () => {
      await closeAccount();
      const label = await ask("Название устройства", "", "Выпустить");
      if (!label) return;
      const { token } = await api("tokens", "POST", { label });
      const input = el("textarea");
      input.readOnly = true;
      input.value = token;
      input.rows = 5;
      const done = dialog("Токен WebDAV", [
        el(
          "p",
          "Сохраните токен как пароль приложения. Срок действия 90 дней. Повторный просмотр недоступен.",
        ),
        input,
      ]);
      input.select();
      await done;
      input.value = "";
    }),
    ...tokens.map((t) =>
      button("Отозвать · " + t.label, async () => {
        await closeAccount();
        await api("tokens?id=" + t.id, "DELETE");
        toast("Доступ отозван");
      }),
    ),
    button(account.totp ? "Отключить 2FA" : "Настроить 2FA", async () => {
      await closeAccount();
      const controls = [
        el(
          "p",
          "Изменение 2FA завершит сеансы, отзовёт токены приложений, резервные коды и доверие к устройствам. Для следующего входа дождитесь нового кода.",
        ),
      ];
      if (!account.totp) {
        const { secret } = await api("totp/setup", "POST");
        controls.push(
          el(
            "p",
            "Введите ключ в приложении-аутентификаторе и сохраните резервную копию в безопасном месте.",
          ),
          el("code", secret),
        );
      }
      const input = el("input");
      input.placeholder = account.totp
        ? "Код 2FA или резервный код"
        : "Код из приложения";
      input.type = "password";
      if (!account.totp) input.inputMode = "numeric";
      input.maxLength = account.totp ? 32 : 6;
      if (
        await dialog(
          "Двухфакторная защита",
          [...controls, input],
          "Подтвердить",
        )
      ) {
        await api(
          account.totp ? "totp" : "totp/confirm",
          account.totp ? "DELETE" : "POST",
          { code: input.value },
        );
        location.reload();
      }
    }),
  ];
  if (account.admin) {
    controls.push(
      button("Администрирование", adminDirectory),
      button("Состояние сервера", operations),
    );
    if (account.backup_settings)
      controls.push(button("Резервное копирование", backupSettings));
    controls.push(
      button("Создать пользователя", async () => {
        await closeAccount();
        const name = el("input"),
          password = el("input");
        name.placeholder = "Логин (a–z, 0–9, _, -)";
        password.placeholder = "Пароль, от 12 символов";
        password.type = "password";
        password.autocomplete = "new-password";
        if (await dialog("Новый пользователь", [name, password], "Создать")) {
          await api("users", "POST", {
            name: name.value,
            password: password.value,
          });
          password.value = "";
          toast("Пользователь создан");
        }
      }),
      button("Членство в группе", async () => {
        await closeAccount();
        const group = el("input"),
          user = el("input"),
          action = el("select");
        group.placeholder = "Группа";
        user.placeholder = "Логин";
        action.append(el("option", "Добавить"), el("option", "Исключить"));
        if (
          await dialog("Членство в группе", [group, user, action], "Применить")
        ) {
          await api("groups", action.selectedIndex ? "DELETE" : "POST", {
            group: group.value,
            user: user.value,
          });
          toast("Состав группы обновлён");
        }
      }),
    );
  }
  await dialog("Учётная запись · " + account.user, controls);
};
api("session")
  .then((data) => {
    signedIn(data);
    return load();
  })
  .catch((e) => {
    if ($("#gate").hidden) toast(e.message);
  });

const mediaUrl = (action, f) =>
  "/api/" + action + query({ path: f.path, grant: f.grant || 0 });
$("#taken").onchange = refresh;
$("#density").oninput = (e) => {
  $("#list").style.setProperty("--tile", e.target.value + "px");
  pageWindow?.measure();
};
$("#mapToggle").onclick = () => {
  $("#map").hidden = !$("#map").hidden;
  $("#mapToggle").setAttribute("aria-pressed", String(!$("#map").hidden));
  refresh();
};
function pins() {
  const clusters = new Map();
  for (const f of rows) {
    if (f.lat == null || f.lon == null) continue;
    const key = [Math.round(f.lat), Math.round(f.lon)].join(",");
    if (!clusters.has(key)) clusters.set(key, []);
    clusters.get(key).push(f);
  }
  for (const group of clusters.values()) {
    const f = group[0];
    const pin = button(String(group.length), () => preview(f));
    pin.title = [f.place, f.name].filter(Boolean).join(" · ");
    pin.style.left = (f.lon + 180) / 3.6 + "%";
    pin.style.top = (90 - f.lat) / 1.8 + "%";
    $("#map").append(pin);
  }
}
// Streams may split a frame anywhere. Paint each JPEG without waiting for the
// other items in the response or for the server to persist the cache.
async function readFrames(response, accept) {
  const reader = response.body.getReader();
  let chunk = new Uint8Array();
  async function take(size) {
    const data = new Uint8Array(size);
    for (let offset = 0; offset < size; ) {
      if (!chunk.length) {
        const { done, value } = await reader.read();
        if (done) throw Error("Неполная миниатюра");
        chunk = value;
      }
      const n = Math.min(chunk.length, size - offset);
      data.set(chunk.subarray(0, n), offset);
      offset += n;
      chunk = chunk.subarray(n);
    }
    return data;
  }
  for (;;) {
    if (!chunk.length) {
      const result = await reader.read();
      if (result.done) return;
      chunk = result.value;
    }
    const head = new DataView((await take(7)).buffer);
    const length = head.getUint32(3);
    if (length > 2 * 1024 * 1024) throw Error("Размер миниатюры");
    accept(head.getUint8(0), head.getUint16(1), await take(length));
  }
}

// Explicit grid tracks reserve the whole page, including unmounted rows.
// Keep preview images in page order so scrolling never restarts a decode.
let pageWindow;
function windowRows(items, gallery) {
  const list = $("#list"),
    main = $("main"),
    pager = $("#pager");
  const images = new Map(),
    mounted = new Map();
  items.forEach((f, i) => {
    if (gallery || hasPreview(f)) images.set(i, thumbnail(f));
    if (f.sharing?.remaining != null)
      f.sharing.expiresAt = Date.now() + 1000 * f.sharing.remaining;
  });
  const labels = gallery
    ? 0
    : Math.max(
        ...items.map(
          (f) =>
            Number(!!f.owner) + Number(!!f.tags.length) + Number(!!f.readonly),
        ),
      );
  const shared = items.some((f) => f.sharing);
  let columns = 1,
    stride = 0,
    height = 0;
  list.classList.add("windowed");
  function measure() {
    if (!list.clientWidth) return;
    // Previous placements can create implicit columns after a resize.
    for (const node of mounted.values()) {
      node.style.gridRowStart = "";
      node.style.gridColumnStart = "";
    }
    const css = getComputedStyle(list);
    columns = css.gridTemplateColumns.split(" ").length;
    const width = parseFloat(css.gridTemplateColumns);
    const grid = list.classList.contains("grid");
    height = gallery
      ? Math.ceil(width)
      : grid
        ? 124 +
          (images.size ? Math.ceil(width * 0.75) : 52) +
          labels * 22 +
          (shared ? 38 : 0)
        : Math.max(65, 42 + labels * 22);
    stride = height + (parseFloat(css.rowGap) || 0);
    list.style.gridTemplateRows = `repeat(${Math.ceil(items.length / columns)}, ${height}px)`;
    render();
  }
  function release(i, node) {
    if (node.querySelector("video[src]")) node.onpointerleave();
    images.get(i)?.remove();
    clearTimeout(items[i].badgeTimer);
    node.remove();
    mounted.delete(i);
  }
  function render() {
    const top =
      main.getBoundingClientRect().top - list.getBoundingClientRect().top;
    const first = Math.max(0, Math.floor(top / stride) - 1) * columns;
    const end = Math.min(
      items.length,
      (Math.ceil((top + main.clientHeight) / stride) + 1) * columns,
    );
    const focused = document.activeElement;
    for (const [i, node] of mounted)
      if ((i < first || i >= end) && !node.contains(focused)) release(i, node);
    let next = null;
    for (let i = items.length - 1; i >= 0; i--) {
      let node = mounted.get(i);
      if (!node) {
        if (i < first || i >= end) continue;
        node = (gallery ? photoCard : row)(items[i], images.get(i));
        node.dataset.index = i;
        mounted.set(i, node);
        list.insertBefore(node, next);
      }
      node.style.gridRowStart = 1 + Math.floor(i / columns);
      node.style.gridColumnStart = 1 + (i % columns);
      next = node;
    }
  }
  const controls = (node) => [
    ...node.querySelectorAll("button:enabled,input:enabled"),
  ];
  function navigate(e) {
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    const node = e.target.closest("[data-index]");
    if (!node) return;
    const i = Number(node.dataset.index);
    const jumps = {
      ArrowDown: i + columns,
      ArrowUp: i - columns,
      Home: 0,
      End: items.length - 1,
      ArrowRight: i + 1,
      ArrowLeft: i - 1,
    };
    let target = jumps[e.key],
      control = controls(node).indexOf(e.target);
    if (e.key === "Tab") {
      if (!gallery && control !== (e.shiftKey ? 0 : controls(node).length - 1))
        return;
      target = i + (e.shiftKey ? -1 : 1);
      control = e.shiftKey ? -1 : 0;
    }
    if (target == null || target < 0 || target >= items.length) return;
    e.preventDefault();
    const y =
      list.getBoundingClientRect().top + Math.floor(target / columns) * stride;
    const top = main.getBoundingClientRect().top,
      bottom = pager.getBoundingClientRect().top;
    if (y < top || height > bottom - top) main.scrollTop += y - top;
    else if (y + height > bottom) main.scrollTop += y + height - bottom;
    render();
    const dest = mounted.get(target);
    (gallery
      ? dest
      : controls(dest).at(control) || dest.querySelector(".name")
    ).focus({ preventScroll: true });
  }
  const observer = new ResizeObserver(measure);
  for (const node of [main, list, pager, $("#bulk"), filters])
    observer.observe(node);
  main.addEventListener("scroll", render);
  list.addEventListener("keydown", navigate);
  measure();
  return {
    images,
    measure,
    box(i) {
      const top =
        list.getBoundingClientRect().top + Math.floor(i / columns) * stride;
      return { top, bottom: top + height };
    },
    stop() {
      observer.disconnect();
      main.removeEventListener("scroll", render);
      list.removeEventListener("keydown", navigate);
      for (const [i, node] of mounted) release(i, node);
      list.classList.remove("windowed");
      list.style.gridTemplateRows = "";
    },
  };
}

let stopPreviews;
function startPreviews() {
  const main = $("main"),
    list = $("#list"),
    pager = $("#pager");
  const jobs = Array.from(
    pageWindow?.images ??
      Array.from(list.querySelectorAll("img[data-preview]").entries()),
    ([index, img]) => ({
      img,
      index,
      file: JSON.parse(img.dataset.preview),
      video: !!img.dataset.video,
      status: "waiting",
      attempts: 0,
    }),
  );
  if (!jobs.length) return;
  let stopped = false,
    scheduled = false,
    dirty = true;
  let groups = [];
  const active = new Set(),
    timeouts = new Set();
  const observer = new ResizeObserver(reorder);
  function reorder() {
    dirty = true;
    queueWork();
  }
  function queueWork() {
    if (stopped || scheduled) return;
    scheduled = true;
    queueMicrotask(pump);
  }
  function classify() {
    const rect = main.getBoundingClientRect();
    const top = Math.max(rect.top, 0);
    const bottom = Math.min(
      rect.bottom,
      innerHeight,
      pager.getBoundingClientRect().top,
    );
    // Page order is the active sort order. Wrap to the start only after the tail.
    groups = [[], [], []];
    for (const job of jobs) {
      if (job.status === "done") continue;
      const box =
        job.img.parentElement?.getBoundingClientRect() ??
        pageWindow.box(job.index);
      groups[box.bottom <= top ? 2 : box.top >= bottom ? 1 : 0].push(job);
    }
    dirty = false;
  }
  function pump() {
    scheduled = false;
    if (stopped) return;
    if (dirty) classify();
    const group = groups.find((items) =>
      items.some((j) => j.status !== "done"),
    );
    if (!group) {
      stop();
      return;
    }
    // A stream can straddle the new viewport. Cancel the whole stream and
    // requeue only frames that have not arrived. Wait for canceled streams to
    // settle so their visible siblings keep their position in the new order.
    let canceling = false;
    for (const req of active) {
      if (
        [...req.pending].some(
          (j) => j.status === "running" && !group.includes(j),
        )
      ) {
        req.controller.abort();
      }
      if (req.controller.signal.aborted) canceling = true;
    }
    if (canceling) return;
    let videos = jobs.filter((j) => j.video && j.status === "running").length;
    while (active.size < 3) {
      const batch = [];
      for (const job of group) {
        if (job.status !== "waiting" || (job.video && videos >= 2)) continue;
        if (job.video) videos++;
        job.status = "running";
        batch.push(job);
        if (batch.length === 4) break;
      }
      if (!batch.length) return;
      send(batch);
    }
  }
  function retry(job, code) {
    if (stopped || job.status !== "running") return;
    if ((code === 404 || code === 503 || code === 0) && ++job.attempts < 4) {
      job.status = "delay";
      const timer = setTimeout(() => {
        timeouts.delete(timer);
        job.status = "waiting";
        queueWork();
      }, job.attempts * 350);
      timeouts.add(timer);
    } else {
      job.img.hidden = true;
      job.status = "done";
    }
    queueWork();
  }
  async function display(job, bytes) {
    job.status = "decoding";
    const url = URL.createObjectURL(new Blob([bytes], { type: "image/jpeg" }));
    try {
      job.img.src = url;
      await job.img.decode();
      if (!stopped) job.img.classList.add("ready");
    } catch {
      job.img.hidden = true;
    } finally {
      URL.revokeObjectURL(url);
      job.status = "done";
      queueWork();
    }
  }
  async function send(batch) {
    const controller = new AbortController();
    const req = { controller, pending: new Set(batch) };
    active.add(req);
    try {
      const response = await fetch("/api/thumbs", {
        method: "POST",
        signal: controller.signal,
        headers: {
          "Content-Type": "application/json",
          "X-Cloud": "1",
          "X-CSRF-Token": account.csrf,
        },
        body: JSON.stringify(batch.map((j) => j.file)),
      });
      if (!response.ok) {
        for (const j of batch) retry(j, response.status);
        return;
      }
      await readFrames(response, (index, code, data) => {
        const job = batch[index];
        if (stopped || controller.signal.aborted || job?.status !== "running")
          return;
        if (!req.pending.delete(job)) return;
        if (code === 200) display(job, data);
        else retry(job, code);
      });
    } catch {
      // Requeue unfinished frames below, including interrupted streams.
    } finally {
      active.delete(req);
      for (const job of req.pending) {
        if (job.status !== "running") continue;
        if (controller.signal.aborted) job.status = "waiting";
        else retry(job, 0);
      }
      queueWork();
    }
  }
  function stop() {
    stopped = true;
    for (const req of active) req.controller.abort();
    for (const timer of timeouts) clearTimeout(timer);
    main.removeEventListener("scroll", reorder);
    window.removeEventListener("resize", reorder);
    observer.disconnect();
    stopPreviews = undefined;
  }
  stopPreviews = stop;
  main.addEventListener("scroll", reorder, { passive: true });
  window.addEventListener("resize", reorder);
  for (const node of [main, list, pager]) observer.observe(node);
  queueWork();
}
function thumbnail(f) {
  const img = el("img");
  img.alt = "";
  img.dataset.preview = JSON.stringify({ path: f.path, grant: f.grant || 0 });
  if (f.mime.startsWith("video/")) img.dataset.video = "1";
  return img;
}
function photoCard(f, image) {
  const card = button("", () => preview(f)),
    img = image ?? thumbnail(f);
  card.className = "tile";
  card.title = f.name;
  const video = !!img.dataset.video;
  card.append(img);
  if (video) {
    const player = el("video");
    player.muted = true;
    player.playsInline = true;
    player.loop = true;
    player.hidden = true;
    player.onplaying = () => (player.hidden = !player.hasAttribute("src"));
    card.onpointerenter = (e) => {
      if (e.pointerType !== "mouse") return;
      player.src = content(f);
      player.play().catch(() => {});
    };
    card.onpointerleave = () => {
      player.hidden = true;
      player.removeAttribute("src");
      player.load();
    };
    card.append(player);
  }
  const caption = el("span", (video ? "▶ " : "") + f.name);
  caption.append(el("small", [f.date, f.place].filter(Boolean).join(" · ")));
  card.append(caption);
  shareIndicators(f, card);
  return card;
}

function metricChart(samples, title, value, format) {
  const block = el("div", null, "metricChart");
  const values = samples.map(value);
  const last = values.at(-1);
  block.append(
    el("span", title),
    el("strong", last == null ? "Нет данных" : format(last)),
  );
  const canvas = el("canvas");
  canvas.width = 400;
  canvas.height = 90;
  canvas.setAttribute("aria-hidden", "true");
  const ctx = canvas.getContext("2d");
  const max = Math.max(1, ...values.filter(Number.isFinite));
  ctx.strokeStyle = "#3364c4";
  ctx.lineWidth = 3;
  ctx.beginPath();
  let active = false;
  values.forEach((v, i) => {
    if (!Number.isFinite(v)) {
      active = false;
      return;
    }
    const x = 398 - ((values.length - 1 - i) * 396) / 119,
      y = 86 - (v / max) * 82;
    if (active) ctx.lineTo(x, y);
    else ctx.moveTo(x, y);
    ctx.fillStyle = "#3364c4";
    ctx.fillRect(x - 1, y - 1, 3, 3);
    active = true;
  });
  ctx.stroke();
  block.append(canvas);
  return block;
}

async function operations() {
  await closeAccount();
  const panel = el("section", null, "operations");
  const status = el("small", "Загрузка…"),
    charts = el("div", null, "metricGrid"),
    index = el("div"),
    backup = el("div"),
    audit = el("div"),
    notice = el("small");
  notice.setAttribute("role", "alert");
  const phases = {
    idle: "Ожидание",
    waiting: "Ожидание",
    queued: "В очереди",
    walk: "Обход",
    verify: "Сверка",
    event: "Изменения",
    failed: "Сбой",
  };
  const time = (t) => new Date(t * 1000).toLocaleString("ru-RU");
  let closed = false,
    timer;
  function failed(e) {
    notice.textContent = e.message;
    if (!$("#gate").hidden || e.message === "Недостаточно прав") {
      closed = true;
      panel.replaceChildren(notice);
    }
  }
  async function refresh() {
    if (closed) return;
    try {
      const data = await api("operations");
      const samples = data.samples,
        latest = samples.at(-1);
      const stale = !latest || data.now - latest.at > 5;
      status.textContent = stale
        ? "Нет свежих данных"
        : "Последние 120 секунд · " + time(latest.at);
      charts.replaceChildren(
        metricChart(
          samples,
          "CPU процесса",
          (s) => s.cpu,
          (n) => n.toFixed(1) + " %",
        ),
        metricChart(samples, "Память RSS", (s) => s.rss, size),
        metricChart(
          samples,
          "Чтение",
          (s) => s.io?.[0],
          (n) => size(n) + "/с",
        ),
        metricChart(
          samples,
          "Запись",
          (s) => s.io?.[1],
          (n) => size(n) + "/с",
        ),
        metricChart(samples, "Очередь SQLite", (s) => s.queue, String),
      );
      const p = data.index;
      index.replaceChildren(
        el("strong", "Индексатор · " + (phases[p.phase] || p.phase)),
        el(
          "p",
          "Запуск №" +
            p.runs +
            " · курсор " +
            p.cursor +
            " · проверено " +
            p.examined +
            " · ошибок " +
            p.errors,
        ),
      );
      if (p.phase === "failed" || (p.phase === "idle" && p.errors)) {
        const retry = button("Повторить индексацию", async () => {
          retry.disabled = true;
          try {
            await api("index-retry", "POST", { run: p.runs });
            notice.textContent = "Повтор поставлен в очередь";
          } catch (e) {
            failed(e);
          }
        });
        index.append(retry);
      }
    } catch (e) {
      status.textContent = "Нет свежих данных";
      index.replaceChildren();
      failed(e);
    } finally {
      if (!closed) timer = setTimeout(refresh, 3000);
    }
  }
  async function backups() {
    try {
      const b = await api("backup-status");
      const label = !b.configured
        ? "Папка не выбрана"
        : b.enabled
          ? "Расписание включено"
          : "Расписание выключено";
      backup.replaceChildren(
        el("strong", "Резервные копии · " + label),
        el(
          "p",
          "Последняя проверенная копия · " +
            (b.verified ? time(b.verified) : "нет данных") +
            (b.status ? " · " + b.status : ""),
        ),
      );
      const r = b.preview;
      backup.append(
        el(
          "p",
          r
            ? "Предпросмотр от " +
                time(r.at) +
                " · сохранить " +
                r.keep +
                " · кандидатов " +
                r.candidates +
                " · можно освободить " +
                size(r.releasable_bytes) +
                " · общие данные " +
                size(r.shared_with_kept_bytes) +
                " · внешние ссылки " +
                size(r.external_only_dependencies_bytes)
            : "Предпросмотр хранения отсутствует. Удаление отключено.",
        ),
      );
    } catch {
      backup.textContent = "Состояние резервного копирования недоступно";
    }
  }
  async function logs(history = [0]) {
    const cursor = history.at(-1);
    try {
      const r = await api("audit" + query({ since: cursor, limit: 10 }));
      const list = el("ol");
      for (const row of r.items) {
        const li = el("li");
        li.append(
          el("span", time(row.created) + " · " + row.actor),
          el("b", row.event),
        );
        list.append(li);
      }
      const prev = button("Новее", () => logs(history.slice(0, -1))),
        next = button("Старее", () => logs([...history, r.next]));
      prev.disabled = history.length === 1;
      next.disabled = r.next === null;
      const nav = el("div", null, "directoryPager");
      nav.append(prev, el("span", "Стр. " + history.length), next);
      audit.replaceChildren(el("strong", "Журнал аудита"), list, nav);
    } catch (e) {
      failed(e);
    }
  }
  panel.append(status, charts, index, notice, backup, audit);
  modal.classList.add("directoryDialog");
  try {
    const done = dialog("Состояние сервера", [panel]);
    refresh();
    backups();
    logs();
    await done;
  } finally {
    closed = true;
    clearTimeout(timer);
    panel.remove();
    modal.classList.remove("directoryDialog");
  }
}

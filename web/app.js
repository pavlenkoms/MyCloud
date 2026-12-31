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
for (const [id, symbol] of Object.entries({
  upload: "upload",
  folder: "folder",
  searchBox: "search",
  filter: "filter",
  layout: "grid",
}))
  $("#" + id).prepend(icon(symbol));
$("#filter").onclick = () => (filters.hidden = !filters.hidden);
$("#layout").onclick = () =>
  $("#layout").replaceChildren(
    icon($("#list").classList.toggle("grid") ? "list" : "grid"),
  );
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
  ++serial;
  offset = 0;
  clearTimeout(debounce);
  debounce = setTimeout(() => load(true), 180);
}
$("#search").oninput = refresh;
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
  if (gallery)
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
    $(id).hidden = gallery;
  $("#search").placeholder = gallery ? "Имя файла или город" : "Поиск файлов";
  $("#photoTools").hidden = !gallery;
  $("#list").classList.toggle("photos", gallery);
  stopPreviews?.();
  $("#map").replaceChildren();
  $("#list").replaceChildren(...rows.map(gallery ? photoCard : row));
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
        q || view || Object.keys(params).length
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
function selection() {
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
  for (const box of document.querySelectorAll("#list input")) {
    box.checked = checked;
    box.onchange();
  }
};
function openFolder(f) {
  if (f.grant) go("received", f.path, access || f);
  else go("", f.path);
}
function row(f) {
  const r = el("div", null, "row"),
    box = el("input");
  box.type = "checkbox";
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
  if (
    !f.dir &&
    !f.trash &&
    /^(image\/(jpeg|png|gif|webp)|video\/(mp4|quicktime|ogg|webm))$/.test(
      f.mime,
    )
  ) {
    const frame = el("span", null, "filePreview");
    const img = thumbnail(f);
    if (img.dataset.video) frame.classList.add("movie");
    frame.append(name.firstChild, img);
    name.prepend(frame);
  }
  const label = el("span", f.name);
  if (f.owner) label.append(el("small", "От " + f.owner));
  if (f.tags.length) label.append(el("small", f.tags.join(" · ")));
  if (f.readonly) label.append(el("small", "Только чтение"));
  name.append(label);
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
  const levels = [
    [1, "Чтение"],
    [3, "Чтение и изменение"],
    [5, "Чтение и передача доступа"],
    [7, "Изменение и передача доступа"],
  ];
  const rights = selectOptions(
    levels.filter(([r]) => !f.grant || (f.rights & r) === r),
  );
  const controls = [el("p", f.name), type, target, labeled("Права", rights)];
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
async function share(f) {
  const password = el("input");
  password.type = "password";
  password.autocomplete = "new-password";
  password.placeholder = "Необязательно, от 8 символов";
  const seconds = selectOptions([
    [86400, "Сутки"],
    [3600, "1 час"],
    [604800, "7 дней"],
    [2592000, "30 дней"],
  ]);
  const controls = [
    el(
      "p",
      f.dir
        ? "Гости могут только присылать файлы. Содержимое папки им недоступно."
        : "Новая ссылка заменит предыдущую. Доступ к файлу получит любой, у кого есть ссылка и заданный пароль.",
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
  if (f.dir)
    controls.push(
      labeled("Лимит на файл, МиБ", max),
      labeled("Разрешённые расширения", types),
    );
  else controls.push(download);
  if (
    !(await dialog(
      f.dir ? "Запрос файлов" : "Публичная ссылка",
      controls,
      "Создать",
    ))
  )
    return;
  const body = {
    password: password.value,
    seconds: Number(seconds.value),
    request: f.dir,
    no_download: download.value === "no",
  };
  if (f.dir) {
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
    f.dir ? "Ссылка для загрузки" : "Ссылка на файл",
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
  if (f.grant) {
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
    add("Управление доступом", () => permissions(f));
    add(f.dir ? "Запрос файлов" : "Поделиться", () => share(f));
    if (view === "shared")
      add("Отозвать ссылку", async () => {
        await api("share" + query({ path: f.path }), "DELETE");
        await load();
      });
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
                xhr.status >= 200 && xhr.status < 300 ? ok() : xhr.onerror();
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
let current, scale;
function preview(f) {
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
    node.src = url;
  }
  $("#convert").hidden = node.tagName !== "VIDEO";
  $("#convert").onclick = () => {
    node.src = mediaUrl("transcode", f);
    node
      .play()
      .catch(() => toast("Не удалось преобразовать видео. Повторите позже."));
  };
  article.replaceChildren(node);
  $("#viewer span").textContent = [f.name, size(f.size), date(f.modified)].join(
    " · ",
  );
  $("#viewer a").href = content(f, { download: true });
  if (!viewer.open) viewer.showModal();
}
function step(n) {
  const files = rows.filter((f) => !f.dir);
  preview(files[(files.indexOf(current) + n + files.length) % files.length]);
}
$("#left").onclick = () => step(-1);
$("#right").onclick = () => step(1);
$("#close").onclick = () => viewer.close();
viewer.onclose = () => {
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
$("#account").onclick = async () => {
  const tokens = await api("tokens");
  const controls = [
    el(
      "p",
      "WebDAV · " +
        location.origin +
        "/remote.php/dav/files/" +
        account.user +
        "/",
    ),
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
        el("p", "Изменение 2FA завершит сеансы и отзовёт токены приложений."),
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
      input.placeholder = "Код из приложения";
      input.inputMode = "numeric";
      input.maxLength = 6;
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
$("#density").oninput = (e) =>
  $("#list").style.setProperty("--tile", e.target.value + "px");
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

let stopPreviews;
function startPreviews() {
  const main = $("main"),
    list = $("#list"),
    pager = $("#pager");
  const jobs = Array.from(
    list.querySelectorAll("img[data-preview]"),
    (img) => ({
      img,
      frame: img.parentElement,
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
    // DOM order is the active sort order. Wrap to the start only after the tail.
    groups = [[], [], []];
    for (const job of jobs) {
      if (job.status === "done") continue;
      const box = job.frame.getBoundingClientRect();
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
    if (group === groups[0] && group.some((j) => j.status === "waiting")) {
      for (const req of active) {
        if (
          ![...req.pending].some(
            (j) => group.includes(j) && j.status === "running",
          )
        )
          req.controller.abort();
      }
    }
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
function photoCard(f) {
  const card = button("", () => preview(f)),
    img = thumbnail(f);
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
  return card;
}

# HTTP API локальной сборки

Пути в query кодируются как UTF-8 percent encoding относительно корня пользователя. Для изменяющих REST-запросов нужен заголовок `X-Cloud: 1`. При наличии Origin его адрес должен соответствовать Host. Аутентификация через Basic или cookie session. При записи с cookie нужен также X-CSRF-Token из ответа на вход. Управление пользователями, группами, TOTP и JWT описано в [инструкции](auth.md). Пример с вводом пароля в curl

```sh
curl -u admin 'http://127.0.0.1:8080/api/files?path='
curl -u admin -X PROPFIND -H 'Depth: 1' http://127.0.0.1:8080/remote.php/dav/files/admin/
```

| Метод и путь | Параметры и результат |
|---|---|
| POST /api/login | Basic admin, ответ 200, HttpOnly cookie на сутки |
| POST /api/logout | Отзывает текущую сессию, 204 |
| GET /api/files | path, offset, limit до 500, sort=name/date/size, desc=true/false, q по пути, kind=file/folder/расширение, min/max в байтах, since в секундах Unix, tag, view=all/favorites/tags/shared/trash. Без view возвращает детей path |
| POST /api/files | path новой папки, 201. Для multipart/form-data параметр path задаёт родительскую папку, тело содержит один файл |
| PUT /api/files | path полного имени, тело в байтах. 201 для создания, 204 для замены с версией |
| GET или HEAD /api/content | path, download=true для вложения, zip=true для архива папки. Прямой GET файла поддерживает Range |
| POST /api/zip | JSON-массив путей, ответ application/zip |
| DELETE /api/files | path, перенос в корзину, 204 |
| POST /api/files/move или /api/files/copy | path, to с конечным именем, 201 |
| PATCH /api/files | path, JSON с полями favorite (boolean) и/или tags (массив строк), 204 |
| POST /api/restore | id из поля trash в списке корзины, 201 |
| GET /api/versions | path, массив объектов id и created в секундах Unix |
| POST /api/versions | path, id версии, 201. Текущее содержимое сохраняется |
| POST /api/share | path файла или папки, ответ JSON с полем url. Параметры см. ниже |
| DELETE /api/share | path, отзыв ссылки |
| GET /api/metrics | queue, free_io и free_cpu |

Пример списка

```json
{"items":[{"name":"a.txt","path":"docs/a.txt","dir":false,"size":3,"modified":1700000000000,"favorite":false,"tags":[],"trash":null,"mime":"text/plain"}],"more":false,"total":1}
```

modified выражено в миллисекундах Unix. Поле total содержит количество доступных объектов с учётом фильтров до применения limit и offset. Для страницы N используйте offset=(N−1)×limit. При more=true увеличивайте offset на limit, по умолчанию 100. Ошибки обработчика возвращают JSON с полем error. Неверный запрос даёт 400, отсутствие сессии 401, отказ CSRF 403, отсутствие объекта 404, конфликт имён 409, перегрузка 503 с Retry-After. Ошибки разбора параметров Axum могут возвращать текст.

WebDAV доступен по /remote.php/dav/files/{user}/. Реализованы OPTIONS, PROPFIND с Depth 0 и 1, REPORT для избранного, GET, HEAD, PUT, MKCOL, DELETE, MOVE и COPY. Конечный путь для MOVE и COPY передаётся в Destination. Листинг возвращает 207 XML. Сервер не разбирает выбор свойств XML и не реализует блокировки. Проверена работа с curl.

## Совместный доступ

GET /api/shares группирует действующие исходящие разрешения по объекту. Параметры q, offset, limit (до 500), kind (link, request, user, group). Поиск учитывает путь, имена получателей, владельца и выдавшего доступ. Ответ содержит items, total, more. Запись включает entries с получателями и правами, а при наличии ссылки также link с expires, protected, request, preview. Для чужого объекта путь скрыт и выдаются только собственные делегированные разрешения.

GET /api/share?path=team возвращает владельцу действующий url без перевыпуска. DELETE /api/shares?path=team&id=123 требует одновременного совпадения пути, ID объекта и владельца. Отзывает все ссылки и права, выданные непосредственно на объект, вместе с цепочками делегирования. Остальные объекты и содержимое файлов не меняются.

В GET /api/files и GET /api/photos поле sharing у собственных объектов показывает активные способы доступа, выданные на сам объект. Флаги link, user и group могут сочетаться. Для ссылки request обозначает приём файлов, remaining содержит оставшиеся секунды или null для бессрочной ссылки. При отсутствии доступа поле sharing опускается. GET /api/received показывает только способ получения конкретного доступа через user или group.

Владелец получает и выдаёт права через GET и POST /api/grants?path=team. Тело запроса — `{"group":"staff","rights":3}` или `{"user":"alice","rights":5}`. Чтение обязательно (1), к нему прибавляются изменение (2) и делегирование (4). Повторная выдача заменяет прежнюю запись. DELETE /api/grants?id=123 отзывает всю зависимую цепочку. При делегировании замените path на grant с ID полученного права. Нельзя расширить права или передать больше исходного дерева. Проверка учитывает текущее членство в группах.

GET /api/received возвращает доступные объекты. Передавайте grant и относительный path в /api/content и /api/files. Для отдельного файла path пуст. С правом изменения доступны PUT, POST и DELETE в пределах папки. DAV остаётся в личном пространстве.

POST /api/share?path=note.txt принимает `{"password":"example-only","seconds":3600,"no_download":true}`. По умолчанию срок 24 часа. Для временных ссылок допустимы 1–31536000 секунд. Значение `{"seconds":0}` создаёт бессрочную ссылку на файл, папку или приём файлов. В ответе `expires` равно `null`. Пароль необязателен, 8–256 байт, HTTP Basic с любым именем. Повторный выпуск отзывает прежний URL. Для GET /s/{token} с запретом скачивания доступны уменьшенное изображение, фрагмент текста или размер. Запрос оригинала с download=true отклоняется. Предпросмотр можно сохранить или сфотографировать.

Для открытия папки на чтение отправьте POST /api/share?path=team с телом `{}` или укажите seconds и password. GET /s/{token} показывает по 100 объектов. Параметр path задаёт относительный путь к подпапке или скачиваемому файлу, offset — смещение. Любой обладатель ссылки и заданного пароля видит все вложенные файлы, в том числе добавленные позже. Выход за границы папки и запись запрещены. DELETE /api/share?path=team отзывает ссылку вместе с доступом ко всем вложениям. Ссылка для приёма файлов и ссылка на чтение заменяют друг друга.

Для приёма файлов в обычную папку используйте `{"request":true,"max_bytes":10485760,"types":["jpg","png","pdf"]}`. Форма /request/{token} отправляет PUT /s/{token}?path=name.jpg с X-Cloud: 1. Один файл за запрос. Лимит по умолчанию 10 МиБ, максимум 1 ГиБ. Доступны jpg, jpeg, png, pdf, txt и при явном выборе webp. Проверки формата не заменяют антивирус. Имя получает уникальный префикс. Чтение и листинг запрещены.

## Медиатека

GET /api/photos?date=2025-04-17&q=Paris&gps=true&offset=0&limit=100 возвращает items, more, total, pending. Все фильтры необязательны, лимит до 200. Поиск по имени файла и ближайшему городу. При отсутствии даты EXIF используется дата изменения в UTC. Записи включают доступ по grant. GET /api/thumb и GET /api/transcode принимают path и grant из записи. Миниатюра JPEG до 480 пикселей, заголовок X-Thumbnail-Cache равен hit или miss. Совместимое видео — MP4 H.264/AAC до 1280×720. При занятом пуле повторите запрос после 503. Число свободных слотов видно администратору в free_video на /api/metrics.

### Расширение просмотрщика

Клиентский обработчик возвращает DOM-элемент для диалога. При отсутствии результата используется штатный просмотрщик. Пример для встроенного модуля интерфейса

```js
import {registerViewer} from "/app.js"
registerViewer("application/x-example", (url, file) => {
  const title = document.createElement("p")
  title.textContent = file.name
  return title
})
```

Серверный cloud_media::Registry принимает обработчик через register(mime, handler). Функция получает открытый std::fs::File и длину стороны u32, возвращает anyhow::Result<Vec<u8>> с JPEG. Зарегистрируйте обработчик перед созданием Arc в server/src/main.rs. Для нового формата также добавьте распознавание в core::mime и включите его в список индексируемых форматов в indexer/src/photos.rs. Пример вызова обработчика в тесте plugin_dispatch. Это интерфейс расширения при сборке. Встроенные обработчики MIME работают в процессе сервера. Новые [подписчики и расширения интерфейса](plugins.md) имеют отдельные исполнители.

## Диагностика M4

GET /api/metrics доступен администратору. Поля и единицы измерения описаны в [эксплуатации](ops.md). fast_jpeg показывает наличие ускоренного декодера в бинарнике. thumb_queue — сколько миниатюр ожидает записи в SQLite, включая текущую порцию. Сначала проверяются права и версия открытого файла, затем кэш. Временный кэш привязан к ID, mtime, размеру и inode. При прерывании до записи миниатюра пересоздаётся по запросу.

## Поток миниатюр

POST /api/thumbs принимает JSON из 1–4 записей вида `[{"path":"DCIM/01.jpg","grant":0}]`. Предел тела — 128 КиБ. Нужны авторизация и X-Cloud: 1. Для сеанса с cookie нужен X-CSRF-Token. Проверка доступа выполняется отдельно для каждого файла. GET /api/thumb остаётся доступен.

Сервер отдаёт application/octet-stream с X-Accel-Buffering: no. Порядок кадров определяется временем готовности. В каждом кадре один байт индекса в исходном массиве (от нуля), два байта статуса, четыре байта длины и указанное число байтов JPEG. Числа передаются старшим байтом вперёд. При ошибке длина равна нулю. Статус 503 означает занятый слот. Сеть может разбить кадр на части. Клиент разбирает заголовок и данные до конца ответа. Сохранение в кэше не гарантируется.

В thumbnail_work ответа GET /api/metrics доступны число декодирований изображений decoded, суммарные миллисекунды чтения prefetch_ms и обработки render_ms, свободные буферы free_buffers. Это накопленные времена параллельных задач с момента запуска. Они могут превышать время по настенным часам.

## Дата съёмки в просмотрщике

GET /api/capture?path=photo.jpg принимает относительный path и необязательный grant, как GET /api/content. Поле captured_at содержит время камеры в формате YYYY-MM-DDTHH:mm:ss без преобразования часового пояса. Источник — EXIF DateTimeOriginal в первом МиБ изображения. При отсутствии или некорректном значении возвращается null. Поля DateTime, modified и резервная дата сортировки галереи не используются. Запрос выполняется отдельно при открытии и отменяется при перелистывании. Индексация для получения даты не требуется.

## Photo details

GET /api/metadata?path=photo.jpg accepts the same relative path and optional grant as GET /api/capture. The viewer requests the expanded response when **Сведения** is open. The existing capture endpoint continues to return only captured_at. Both read at most the first MiB of the current original and send private, no-store responses. Neither requires an indexing pass.

| Field | Meaning |
|---|---|
| captured_at | Valid EXIF DateTimeOriginal as YYYY-MM-DDTHH:mm:ss on the camera clock. No browser timezone conversion. |
| offset | Signed ±HH:MM from OffsetTimeOriginal, up to 14 hours. Missing, invalid and negative-zero offsets or missing capture time yield null. An offset does not identify a timezone. |
| camera, lens | Make and model or lens make and model with normalized whitespace and repeated manufacturer prefixes removed. |
| gps | An object containing lat and lon in signed decimal degrees and a nullable approximate place from the offline city list. Both axes must be valid. |

Missing fields are null. Malformed EXIF, proprietary RAW layouts or metadata outside the prefix may yield no details. Gallery sorting can use an edit date or file modification time when capture time is missing. This fallback never appears as the camera clock.

The owner and authenticated recipients with current read access can see GPS. Shared requests recheck the grant chain after reading. Anonymous requests return 401, invalid or revoked grants 403, missing image paths 404 and unsupported types 415. A preview-only link grants no metadata endpoint access. Original downloads can include embedded EXIF.

## Backup settings

`GET /api/backup-settings` requires an administrator cookie session. Session details expose the boolean backup_settings capability. The mini-server unit points CLOUD_BACKUP_HELPER to the operator-installed scheduler. No helper is invoked for other accounts.

`PUT /api/backup-settings` requires the same session, X-Cloud and X-CSRF-Token. Send the GET document without the read-only timer_active field. Include revision, enabled, incremental (boolean, default false), destination, utc, window_minutes, outage_seconds, max_attempts, retry_minutes and reserve_bytes. The byte count is a decimal string. Disabled drafts can use an empty destination and null time or outage. Revision conflicts and concurrent scheduler work return 409. Invalid settings return 400. Backend errors return 503. Successful changes emit backup:settings_changed without the destination. The endpoint does not expose a run-now, delete or restore action. See the [operator guide](backup-schedule.md#admin-screen).

## Admin directory

Open **Учётная запись → Администрирование**. The account dialog refreshes the session role each time it opens. The directory uses eight rows per page.

`GET /api/users?since=0&limit=25` and `GET /api/groups?since=0&limit=25` require an administrator cookie session. Both return items ordered by ascending ID and a next cursor. Pass next as since for the following page. Null means the end. The default limit is 25, including when set to zero. Values above 100 and negative cursors fail with 400. Each entry contains id and name. Users also have a boolean admin flag.

The server checks current SQLite roles on privileged requests, including backup settings and metrics. The metrics endpoint also accepts freshly authenticated admin Basic credentials. Account creation and group changes check the role again in the write transaction. Backup updates recheck after receiving the body. Mutations require X-Cloud and the session CSRF token.

Audit events include actor and outcome. Successful changes keep the existing user:created, group:added, group:removed and backup:settings_changed events. Directory reads, configuration reads and rejected requests reaching the admin handler use admin-prefixed actions with ok, denied or failed. Anonymous requests and early origin or X-Cloud failures do not reach that handler. Successful metrics polling stays outside the audit stream. No request bodies, passwords or token values are recorded in these events.

## Account administration

Under **Учётная запись → Администрирование**, select a user to review active web sessions, change the role or end one session. Select a group to review its members, add a login or remove a member. Changes require confirmation. Session and group controls use the same administrator cookie and CSRF checks as the directory.

- `PATCH /api/users` accepts `{"id":2,"admin":true}`. Success returns 204. A redundant change or demotion of the last administrator returns 409. The writer checks the acting session, role and remaining administrators before committing. Demotion removes admin privileges on subsequent requests. Promotion requires a fresh local login. Existing sessions retain ordinary access. Check that the promoted user can sign in locally before demoting another administrator. External sign-in is restricted to regular users.
- `GET /api/members?id=1&since=0&limit=25` lists users belonging to the specified group using the directory cursor. `POST /api/groups` and `DELETE /api/groups` accept `{"group":"staff","user":"alice"}`. Removing membership ends access through that group. Independent grants remain in effect.
- `GET /api/sessions?id=2&offset=0&limit=25` returns the user name, admin flag, active WebDAV token count, total active web sessions, items and next offset. The page limit is 100. Sessions are sorted by creation time, newest first. Each item includes a public ID, created and expires as Unix seconds and a current flag for the requesting session. The list excludes expired sessions, cookies, CSRF values and token secrets.
- `DELETE /api/sessions` accepts a numeric uid and the full public session ID in the session field. Success returns 204. An expired, absent or mismatched session returns 404. Subsequent requests with the revoked cookie lose access. Other web sessions and WebDAV tokens remain valid. Requests already in flight may finish. Server restarts still expire every web session.

Successful changes emit user:promoted, user:demoted, group:added, group:removed or session:revoked with actor and target. The last event includes the public session ID.

## Storage quotas

GET /api/quota returns the authenticated owner's live, versions, trash and limit in logical bytes. A null limit means unlimited. Zero permits no growth. A null versions value means at least one version could not be measured. A current administrator with a web session may use GET /api/quota?id=UID and PUT /api/quota with `{"id":2,"bytes":1073741824}`. Supply an integer from 0 through 9007199254740991 or explicit null to remove the cap. Standard mutation headers apply. Success returns 204. Authorization is checked again inside the writer. Audit events quota:requested and quota:changed record the target and old and new limits.

HTTP 507 reports growth beyond the owner's remaining quota. Shrinking or replacing with equal size remains possible after a limit reduction. Versions, trash and the marked external admin archive do not consume live quota. Restoring content consumes live quota again. A share recipient or public requester uses the destination owner's allowance.

## Operations dashboard

The following routes require a live admin web session. Poll GET /api/operations for now, index and up to 120 one-second samples. Each sample has at (Unix seconds), cpu (percent of one core), rss (bytes), io (read and write bytes per second) and queue (waiting SQLite jobs). Missing process counters are null. The dashboard flags data older than five seconds.

GET /api/audit?limit=20&since=0 returns newest first. Pass next as the exclusive upper ID bound. Maximum page size is 100. Only id, created, actor and event are returned. POST /api/index-retry with `{"run":3}` retries a failed run or a completed run with errors. It requires the current run number and mutation headers. A queued retry returns 202. Stale, duplicate and unnecessary retries return 409.

GET /api/backup-status returns configured, enabled, status, verified (last verified recovery point for this target) and preview. Missing data is null. A missing helper returns 404. See [retention preview](backup-schedule.md#retention-preview).

### Preview resource metrics

GET /api/metrics includes preview and thumbnail_cache for administrators. preview reports profile, workers and buffers with their ceilings, current active decoders and occupied buffers, last interval mean prefetch read_ms, current pressure and cumulative reductions. Pressure values are none, cpu, memory, queue and read. thumbnail_cache includes limit_bytes, stored_at_flush, pending_bytes, peak_pending_bytes, peak_queue, batch_limit, evicted and skipped. stored_at_flush is logical JPEG bytes at startup or the last successful cache flush. Invalidations between flushes can lower the actual total. Peak queue counts pending JPEGs including the current batch. See [adaptive limits](ops.md#adaptive-preview-limits).

## Camera formats

GET /api/files and GET /api/photos use image/heic, image/heif and image/x-raw for [camera formats](ops.md#camera-previews). Use GET /api/thumb or POST /api/thumbs with the same path and grant. The 480-pixel JPEG is also the viewer image. Camera preview requests can return 413 for a source above 256 MiB, 415 for unavailable, invalid or over-limit decodes, or 503 when busy. Batch frames carry the same status codes. For readable originals use GET /api/content with download=true. Preview-only public links never provide the original.

GET /api/metrics includes camera.heic_hevc (null during startup, then the result of a real HEVC still decode), raw_embedded_jpeg, pixel_limit, timeout_seconds and workers. A successful probe covers the test still. It cannot guarantee that every HEIF variant is decodable.

## Duplicate search

Open **Дубликаты → Начать поиск**. The server compares indexed live files the signed-in user can read, including shared files and the read-only archive. Closing the dialog leaves the scan running. **Остановить** cancels a scan and **Очистить список** clears a report. Both actions preserve all files. Results offer preview and download.

| Request | Behavior |
|---|---|
| POST /api/duplicates | Start a new background scan, replacing this user's previous report. Returns 202. A second start during an active scan returns 409. |
| GET /api/duplicates | Return the caller's current state. Poll about once per second while running. |
| GET /api/duplicates?offset=10 | Read the next page using the offset from next. |
| DELETE /api/duplicates | Cancel or discard only the caller's scan. Returns 204. |

Normal authentication and CSRF checks apply. No owner or grant parameter is required. States are idle, running, done, failed and limit. Running responses include checked and total once candidates are known. A limit response indicates insufficient candidate capacity. Busy requests can return 503.

A done response includes groups, next and incomplete. Each group contains at least two matches. Each member carries name, path, grant, size and mime. Use the supplied path and grant together for GET /api/content. A directly shared file has an empty relative path. The response omits digests, owner paths for shared items and inaccessible members. A page contains up to ten groups. Groups larger than 50 items are split with one common reference file repeated in each chunk. If files change or access is lost, a page can contain fewer groups or none. Follow next until null. A true incomplete flag means some candidates were skipped or a page member became unavailable. Run a fresh scan after changes.

## Video playback

Use GET /api/content for native playback and mouse hover. Owner files support byte ranges. Existing grant and public file streams still deliver whole originals. Request GET /api/transcode with the gallery path and grant for a compatible MP4. The server completes the temporary conversion before sending bytes. A new Range request repeats conversion. A valid single range returns 206 and Content-Range. The response is private and not cached. Public links cannot authorize conversion.

A full video pool returns 503. Unsupported video or failed FFmpeg decoding returns 415. Revoked grants return 403. The server checks shared inputs at admission, every second during work and before returning the result. It cannot retract bytes already delivered. Closing the HTTP connection cancels pending work.

Admin GET /api/metrics includes free_video and playback. The limit and active counts include the startup probe. vaapi_h264 is null during probing, then true or false. disabled means a hardware attempt failed after a successful probe. hardware_attempts, software_attempts, fallbacks, rejected, completed, failed and cancelled count poster and conversion work since startup. A completed conversion can still fail the final grant check. Direct browser decoding consumes no server video slot.

## Recovery and trusted browsers

All writes require X-Cloud: 1. Account routes require a live session and mutations require its X-CSRF-Token. Send credentials in JSON bodies over a protected connection. Recovery codes and trusted-device cookies are random 32-character hexadecimal strings. The server stores only their digests.

| Route | Request and result |
|---|---|
| GET /api/recovery | remaining and expires (Unix seconds or null) |
| POST /api/recovery | current_password and a fresh code if TOTP is enabled. Replaces all codes and returns codes and expires once. Ten single-use codes, 90 days |
| DELETE /api/recovery | Same proof. Revoke the entire set, 204 |
| POST /api/reset | No session required. Send user, recovery, new_password and, for TOTP accounts, a fresh six-digit code. Minimum 12 characters, maximum 1024 bytes. Success 204. Invalid account, expired code or failed proof returns the same 403 |
| GET /api/devices | Active trusted browsers with id, label and expires, separate from DAV tokens and sessions |
| POST /api/devices | Direct rustls HTTPS and TOTP required. Send label (up to 128 bytes), current_password and a fresh authenticator code. Sets a Secure, HttpOnly, SameSite=Strict host-only cookie for 30 days. At most 16 active records per account. Returns 204 |
| DELETE /api/devices?id=N | current_password and fresh authenticator code. Revoke own record, 204. Existing sessions remain separate |

POST /api/login accepts a recovery code in X-TOTP in place of the second factor. A trusted browser may omit X-TOTP for local password login over direct HTTPS. Trust never replaces the password or authorizes DAV. Logout removes the presented trust record. DELETE /api/totp also accepts a remaining recovery code. Each successful use consumes one code. Normal TOTP verification rejects previously used or older time steps across requests and restarts.

Reset invalidates all sessions, recovery codes, trusted browsers and DAV tokens for that user. An ordinary password change preserves DAV tokens. Changes to 2FA invalidate all four. Recovery and device operations share the existing per-IP authentication limit of ten failed or in-flight attempts per minute. A 429 includes Retry-After. See [account procedures](auth.md).

## Incremental file listing

Use authenticated `GET /api/changes` for the user's own tree or `GET /api/changes?grant=ID` for one authorized grant. Omit the cursor on first use. Send the same grant and the returned opaque `cursor` on each subsequent call. The default `limit` is 100 and the maximum is 200. Path and offset must be empty or zero respectively.

- Each page contains `items`, `snapshot`, `cursor` and `more`. Start with an empty index for that scope. Apply each page in order and persist its cursor atomically with the index. Continue while `more` is true, even for empty pages. The server scans up to 512 rows per page plus one lookahead. Poll again later using the last cursor.
- Snapshot pages walk indexed paths. Incremental pages catch up from the initial high-water mark. Concurrent mutations may cause repeated items. Each upsert contains `id`, relative `path`, `name`, `dir`, `size`, `modified` (Unix milliseconds) and an opaque metadata `revision`. Use the ID as the key. A single-file grant uses an empty path and its visible filename. Directory scopes omit the root. A tombstone contains only `id` and `deleted: true`. Drop that ID from the scoped index. Preserve local edits and originals.
- HTTP 401 requires authentication. On 403 with `rescan: true`, stop using the scope and refresh grants. On 409 with `rescan: true`, rebuild the still-authorized index without a cursor. Causes include invalid or mismatched tokens, 30 days of inactivity, pruned history, a moved grant root, changed permissions or snapshot restoration.
- The feed reflects current indexed file state. It excludes tags, favorites and the history of intermediate versions. Indexed renames keep IDs. An external delete and reimport may receive a new ID. A revision reflects identity and metadata. Verify bytes separately.

## Resumable uploads

Use the usual REST authentication and CSRF headers. The browser PUT, multipart, DAV and public file-request protocols are unchanged. Only authenticated users can use these endpoints.

1. POST `/api/uploads?path=folder/file&grant=0` with JSON `{"size":3,"sha256":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"}` for the bytes `abc`. Use a relative path under an editable grant, or an empty path for a directly shared file. Size is a nonnegative byte count up to 2^63−1. SHA-256 is 64 hex digits.
2. Save the returned `upload` and send it as header `Upload-Id` on all further requests. Every successful create, status, append or completion returns HTTP 200 with `upload`, `size`, `offset` (next byte), `complete` and `expires` (Unix seconds). Losing the creation response requires a fresh session. The abandoned one expires.
3. PATCH `/api/uploads` with decimal header `Upload-Offset` and 1–1,048,576 raw bytes. GET the same URL after a disconnect. Resume from its offset. Exact replays wholly within the accepted prefix succeed. Gaps, partial overlaps and mismatches return 409. Oversize bodies or writes beyond the end return 413.
4. POST `/api/uploads/complete` with no body, including for an empty file. After a lost response retry completion with the same ID. Concurrent successful completions return the same receipt. A changed destination or incomplete payload returns 409. A digest mismatch returns 422. DELETE `/api/uploads` cancels unfinished work (204). Start over after a digest failure.

The owner, path and grant are fixed at creation. Reauthenticate as the same user after restart. A denied grant or archive write returns 403. Quota or staging space failures return 507. Retry 503 after Retry-After. Expired sessions can return 409 before cleanup and 404 afterwards. Status reports the upload transaction, even if a later operation has changed the published file.

## Conditional folder sync

For the authenticated owner's personal files, GET `/api/sync/file?path=folder/name` returns the current `revision` used by the change feed, or the literal `absent`. Directories are refused. DELETE on the same endpoint requires the exact current revision in `X-Cloud-Revision`. It moves one regular file to server trash and returns 204. Missing or stale preconditions return 412. The archive is read-only. This endpoint does not accept grants.

For uploads add the optional string field `revision` to the creation JSON. Set it to `absent` for create-only or use the change-feed revision for replacement. Creation and completion both check the condition on the writer. Retry after a fresh comparison on 409 or 412. Conditional requests to an older server without this contract must fail closed.

The [one-shot client](../client/folder_sync.py) saves file hashes and remote revisions in a local baseline. See [folder sync operation](ops.md#folder-sync-client) for policy and recovery.

## Foreground camera upload

Login and GET `/api/session` include `camera_uid`, the owner's decimal ID as a string. The [browser client](../web/camera-upload.js) requires this capability. It sends `X-Camera-Uid`, `X-Cloud: 1` and the session CSRF header on every camera request, including GET. When the camera header is present the server checks both session identity and CSRF. A cookie switch in another tab cannot authorize a comparison read for the previous session.

Use the resumable protocol above. Add `"camera_uid":"1"` (substitute the current ID) and `"revision":"absent"` to the creation JSON. The camera field requires a live web session, matching UID, grant 0 and create-only revision. Older strict upload decoders reject unknown fields. The client never retries without the field. The upload ID retains the existing owner and destination checks. DAV tokens have no REST camera privileges.

The destination is a personal folder plus the lowercase SHA-256 and a format extension inferred from the bytes. On 412 compare the existing content length and SHA-256 via authenticated GET `/api/content` before acknowledging a duplicate. Different bytes leave the queued copy pending. After an ambiguous transfer read the receipt by ID. On 404 or 409 for a saved ID retry creation with the same digest and destination. A 507 retains the copy for retry. A 401 or 403 stops automatic retries in that tab. See [client instructions](../client/camera-upload.md).

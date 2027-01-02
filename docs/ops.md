# Эксплуатация

## Локальный запуск

Соберите `cargo build --release --locked`. Запускайте `target/release/cloud-server` из каталога с конфигурацией. По умолчанию сервер слушает 127.0.0.1:8080 по HTTP. Первый запуск описан в [README](../README.md). Для остановки нажмите Ctrl+C. Сессии живут в памяти и сбрасываются после перезапуска.

Порядок применения настроек от низшего приоритета к высшему

1. Встроенный [config.toml.example](../config.toml.example).
2. Поля локального config.toml.
3. Переменные окружения с префиксом CLOUD_ и именем поля в верхнем регистре, например CLOUD_DATA, CLOUD_LISTEN, CLOUD_CPU, CLOUD_LOG_LEVEL.

TOKIO_WORKER_THREADS задаёт число рабочих потоков Tokio. Для задач spawn_blocking (Argon2, генерация миниатюр, ZIP) действует семафор cpu. Приоритет от старшего к младшему — CLOUD_CPU, ненулевое значение RAYON_NUM_THREADS, cpu в TOML, значение по умолчанию. Отдельный пул Rayon не создаётся. io ограничивает число параллельных файловых запросов. video_workers отдельно ограничивает FFmpeg.

GET /api/metrics требует учётной записи администратора. Метрики также записываются с уровнем info раз в 30 секунд. cpu_percent — загрузка процесса за последний интервал около секунды, 100% на ядро. capacity_percent — доля всех доступных ядер. peak_rss_bytes — максимальный RSS процесса. Дочерние процессы FFmpeg в эти показатели не входят. workers и cpu_limit показывают фактические настройки. queue — длина очереди записи, queue_high — максимум секундных замеров. free_io, free_video и free_cpu показывают доступные слоты. requests, mean_ms, slow_requests и overloaded учитывают запросы динамического обработчика до формирования ответа, без передачи тела, статики и ранних отказов middleware. При slow_ms (по умолчанию 500 мс) в лог попадают маршрут без параметров и длительность.

Для диагностики на отдельном стенде запустите `RUSTFLAGS="--cfg tokio_unstable" cargo run --locked -p cloud-server --features profile-tokio`. Подключите tokio-console локально к 127.0.0.1:6669. Этот вариант использует свой tracing subscriber и вывод диагностики. В штатной сборке порт профилирования закрыт.

Используйте отдельный закрытый каталог на локальной ФС с поддержкой жёстких ссылок. Один процесс на каталог. Запускайте с umask 077. Не допускайте недоверенных локальных писателей. Симлинки проверяются по компонентам, но защита от подмены пути другим процессом между проверкой и открытием пока отсутствует. Версии сохраняются жёсткой ссылкой перед атомарной заменой файла. Внешние программы должны заменять файлы через rename и не удерживать открытые дескрипторы для записи.

## Индексация и диагностика

Плановая сверка начинается при запуске в разрешённое окно, затем каждые scan_seconds (по умолчанию 86 400). Если проход занял больше интервала, следующий отсчитывается от завершения. scan_start_hour и scan_end_hour — целые часы UTC от 0 до 23, начало включительно, конец исключён. Одинаковые значения разрешают круглосуточную работу. Окно 22–5 переходит через полночь. Ограничение относится к началу планового прохода. События notify обрабатываются и вне окна после debounce_seconds (по умолчанию 2 с). При переполнении очереди, перемещении и событиях каталогов выполняется полная сверка. События во время длительного прохода могут ожидать его завершения.

WalkDir не следует по симлинкам. Предел вложенности depth. Обход и обработка EXIF используют один общий слот. После порции вводится пауза до достижения лимитов. index_cpu_percent задаёт долю доступных ядер, по умолчанию 25%. Время занятости включает ожидание диска и SQLite. index_memory_mb — бюджет памяти для расчёта размера порций и очереди уведомлений. Минимум 32 МиБ, по умолчанию 128. На буферы путей выделено до четверти бюджета из расчёта 32 КиБ на элемент. Одновременно в обработке одна порция размером не более batch путей, по умолчанию 200. Это прикладные ограничения. Жёсткого лимита RSS для всего серверного процесса нет.

entries_per_second ограничивает общий темп проверки записей, index_read_kib — чтение метаданных снимков в КиБ/с. За фотографию учитывается до 256 КиБ. Лимиты усредняются с допуском на одну порцию. Они не относятся к записи WAL, аудита и пользовательским запросам. На Linux измеряется iowait по /proc/stat. При достижении iowait_percent (15% по умолчанию) целевой темп снижается вчетверо, при очереди записи вдвое. На macOS остаются статические ограничения и реакция на очередь.

Объект index в метриках показывает причину, фазу, время, число запусков, проверенных записей и изменений, ошибки, cursor и recovered. Повторная проверка записей во второй фазе учитывается в examined. active_ms, paused_ms, read_kib и media_checked накопительные за жизнь процесса. Курсор .index-cursor обновляется атомарной заменой после commit порции сверки по ID. При аварии обход дерева повторяется из-за нестабильного порядка записей ФС. При прерывании фазы verify сначала заканчивается сверка по сохранённому ID, затем повторяется полный обход. Очередь media_pending сохраняется в SQLite. При отключённом notify периодический обход остаётся обязательной резервной проверкой.

Очиститель запускается при старте и раз в час. Первыми удаляются старейшие записи корзины при превышении trash_days либо trash_percent от свободного места. Значения по умолчанию составляют 30 дней и 50%. Размер берётся из индекса при перемещении в корзину.

tracing пишет в stderr либо в файл log_target. Пример строки data/audit.jsonl

```json
{"time":1700000000,"actor":"1","event":"files:node:created","path":"docs/a.txt"}
```

Аудит также хранится в audit_log. JSONL и SQLite не образуют единой транзакции. При аварии проверяйте оба журнала и содержимое файлового каталога.

## Согласованный снимок и восстановление

Остановите сервер и любые внешние программы записи. Команда backup устанавливает эксклюзивную блокировку приложения, копирует весь каталог данных, включая files, версии, корзину, аудит, meta.db и присутствующие meta.db-wal и meta.db-shm. В копии команда очищает media.thumb, выполняет VACUUM, проверяет целостность SQLite и внешние ключи, затем записывает контрольную сумму дерева. Для VACUUM требуется дополнительное свободное место. Родительский каталог назначения должен существовать, само назначение должно быть новым и находиться за пределами каталога данных.

```sh
umask 077
target/release/cloud-server backup ./snapshot-01 || exit 1
target/release/cloud-server verify-backup ./snapshot-01 || exit 1
test ! -e ./restore-01 && cp -R ./snapshot-01 ./restore-01 || exit 1
target/release/cloud-server verify-backup ./restore-01 || exit 1
if [ ! -e ./restore-01/.archive-ro ]; then
  CLOUD_DATA=./restore-01 CLOUD_LISTEN=127.0.0.1:8081 target/release/cloud-server
fi
```

For a marked archive, complete [offline metadata recovery](archive-recovery.md) before starting the working copy.

Проверяйте только неизменённые копии до запуска сервера. Для старых снимков без .mycloud-snapshot-v1 проверка недоступна. Ограничения восстановления прав на архив описаны в [ревью M6](m6-review.md).

Храните снимок как секрет, он может содержать initial-password и активные токены. Отдельно сохраните config.toml и параметры окружения. Проверьте вход, содержимое файлов и избранное на восстановленном экземпляре. Затем остановите его и переключите CLOUD_DATA на проверенный каталог. Исходный каталог сохраните до окончания проверки.

Проверка `python3 tests/smoke.py` прошла на macOS. Тест остановил процесс, выполнил backup, скопировал снимок в пустой каталог, запустил новый процесс, вошёл и сравнил содержимое файла, тег и избранное. Дополнительно tests/restore-linux.sh подтвердил [восстановление на другом хосте](storage-review.md). Подключённый archive исключён из бэкапа Gen2.

## Nginx

[Пример конфигурации](nginx.conf.example) предназначен для дальнейшей проверки на стенде. Укажите домен, сертификат и фактический путь к files/1. Параметр x_accel=true включайте только при наличии защищённого internal location. В этом режиме скачивание через /api/content и WebDAV делегируется Nginx. Для обычного локального запуска оставляйте false. Тест `python3 tests/proxy.py` прошёл с локальным Nginx и временным сертификатом. Проверены HTTPS, PUT, GET, Range и запрет прямого доступа к внутреннему пути. Используйте абсолютный путь без симлинков, поскольку включён disable_symlinks. Для отдельного процесса Nginx предоставьте права чтения на каталог файлов и проход по родительским каталогам. Доступ к meta.db, initial-password и журналам ему не нужен.

## Группировка записей SQLite

Новые личные файлы PUT /api/files после потоковой загрузки переходят в очередь на 64 элемента. После первого файла сборщик ждёт 4 мс и передаёт одному потоку записи до 16 подготовленных файлов. Для каждого файла используется SAVEPOINT. Сервер отвечает 201 после COMMIT. При конфликте имён возвращается 409 без замены чужого результата. Перезаписи с версионированием, DAV, multipart, публичные и делегированные загрузки, управление правами сохраняют собственные транзакции. В uploads на /api/metrics видны queued, files и commits. Пустая транзакция с одними отказами также учитывается в commits.

Файл создаётся жёсткой ссылкой с запретом замены существующего пути. data/tmp и files должны находиться на одной ФС. При ошибке фиксации удаляются только добавленные ссылки с совпадающими устройством и inode. Аудит SQLite входит в транзакцию, JSONL дописывается одним буфером после успешного COMMIT. При аварийном завершении между операциями ФС и БД возможны незарегистрированные файлы, которые найдёт повторный обход. Внешний JSONL при сбое может быть неполным. Первичный журнал — audit_log.

Миниатюры — производные данные. Ограниченная очередь на 64 ключа и текущая порция до 24 записей используют окно 20 мс. JPEG размером свыше 1 МиБ не попадает в очередь. Чтение сначала проверяет права, inode, размер и mtime. Получить ответ можно до фиксации кэша. При переполнении кэш для конкретного запроса пропускается. Потеря незаписанной миниатюры при остановке безопасна для оригинала. Параметры журналирования SQLite и синхронизации с диском не ослаблялись.

## Приоритет миниатюр

В списке, сетке и разделе «Фото» клиент сначала запрашивает миниатюры, попадающие в видимую часть файловой панели над закреплённой пагинацией. После декодирования в браузере он продолжает ниже экрана и возвращается к оставшимся элементам сверху в текущей сортировке. Фоновые запросы ограничены открытой страницей. При прокрутке приоритет пересчитывается, устаревшие потоки отменяются. Работающий декодер может успеть закончить отменённую задачу. Неисправный файл остаётся со значком и не мешает остальным.

До трёх HTTP-потоков по четыре элемента поддерживают занятость декодеров. Для обычных изображений до 16 МиБ чтение выполняется перед получением слота CPU. Одновременно выделяется до min(3 × cpu, 12) буферов исходных данных, на mini-server до 192 МиБ плюс память декодеров. Для больших файлов и дополнительных обработчиков сохраняется стандартный путь. Временный кэш используется через неблокирующую попытку захвата. Запись группы начинается через BEGIN IMMEDIATE с нулевым ожиданием занятой БД. Настройка ожидания рабочего соединения восстанавливается сразу после попытки. При конфликте запись миниатюры пропускается, повторный запрос может привести к повторной генерации.

## Автономный HTTPS для разработки

Соберите сервер из корня проекта. Сохраните сертификат с цепочкой и соответствующий закрытый ключ в PEM вне каталога пользовательских файлов. Ограничьте чтение ключа учётной записью сервиса. В отдельном каталоге для теста задайте собственный каталог данных и свободный порт.

```sh
cargo build --offline --locked -p cloud-server
umask 077
demo=$(mktemp -d)
openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj /CN=localhost \
  -addext subjectAltName=DNS:localhost -keyout "$demo/key.pem" -out "$demo/cert.pem"
CLOUD_TLS_CERT="$demo/cert.pem" CLOUD_TLS_KEY="$demo/key.pem" \
  CLOUD_LISTEN=127.0.0.1:8443 CLOUD_DATA="$demo/data" CLOUD_X_ACCEL=false \
  ./target/debug/cloud-server &
pid=$!
curl --noproxy '*' -4 --cacert "$demo/cert.pem" --retry 5 --retry-connrefused -fsS https://localhost:8443/ -o /dev/null
kill -INT "$pid"
wait "$pid"
```

Команда сборки с --offline предполагает заполненный кэш Cargo. При первой сборке уберите --offline. Для теста нужен OpenSSL с поддержкой -addext. Временный каталог остаётся у оператора. В нём находятся тестовые данные, ключ и начальный пароль. Доверие к тестовому сертификату ограничено вызовом curl.

Без обеих переменных работает прежний HTTP. При указании только одной переменной или ошибке чтения ключа запуск прерывается. При настроенном rustls один порт обслуживает только HTTPS. Таймаут рукопожатия составляет 8 с, одновременно обрабатывается до 64 рукопожатий. Для cookie включается Secure. При замене сертификата требуется перезапуск. В проекте используется тот же провайдер ring, что и у HTTP-клиента. Версия rustls из Cargo.lock помечает этот провайдер устаревшим из-за отсутствия постквантовых алгоритмов. Автономный режим предназначен для разработки.

Для production используйте [Nginx](nginx.conf.example) с обслуживаемым сертификатом. Оставьте backend на loopback без CLOUD_TLS_CERT и CLOUD_TLS_KEY. При включении X-Accel путь alias должен совпадать с фактическим каталогом файлов владельца. Не переносите публичный порт на LAN-адрес действующего стенда. Пример проверяется командой `python3 tests/proxy.py` без изменения системного Nginx. Проверьте конфигурацию через nginx -t перед активацией. Для маршрутов /s/ и /request/ отключено журналирование адресов доступа в access_log примера.

[События, изоляция и метрики плагинов](plugins.md).

## M6.5 storage audit

Run [check-consistency](consistency.md) to compare SQLite with local files, versions and trash. The report is private. No automatic changes are applied.

## M6.6 scheduling

[Offline scheduler configuration and recovery](backup-schedule.md). Automatic production backups require explicit approval of the destination and maintenance window.

See the [isolated recovery drill and rollback checklist](recovery-drill.md) for synthetic verification, alerts and configuration recovery.

## Quotas and operations

Open «Учётная запись» to see personal usage. Under «Администрирование», choose a user, enter an exact number of bytes and press «Сохранить квоту». An empty field removes the cap. All accounts initially have unlimited storage. Limits never remove files. The [API](api.md#storage-quotas) distinguishes versions and trash from live content.

Keep data/quota-UID.json with the data directory during backup and restore. The writer publishes each private settings file by atomic rename between audit records. If a failure interrupts this sequence, re-read the effective limit and inspect the audit before retrying. Schema version 5 is unchanged. The SQLite writer builds temporary usage counters from indexed metadata and checks version object lengths once at startup. Transactional triggers include indexer updates and roll back with failed savepoints. Changes made outside MyCloud become visible after index reconciliation.

Uploads stage privately. The single writer reserves actual growth through publication and commit. Staging disk space, trash and versions still need physical headroom. There is no persistent reservation to release after restart. A hard crash between a filesystem change and SQLite commit can require index reconciliation and [consistency checks](consistency.md). Older binaries ignore quota files. If rolling back, restrict writes until quota enforcement is restored.

Open «Учётная запись» → «Состояние сервера» for process graphs, indexer progress, backup status and audit. CPU can exceed 100% across cores. Disk rates describe process I/O on Linux. Missing counters appear as unavailable. Refreshing metrics never starts a job. «Повторить индексацию» explicitly requests a full rescan after errors. See [operations endpoints](api.md#operations-dashboard).

## Preview scheduling

The browser requests at most three streams of four previews for the current page. It prioritizes visible items, then the sorted remainder below the viewport, then earlier items. Scrolling can cancel a stream when only part of its unfinished batch remains visible. The client keeps received frames and reschedules unfinished ones. Sort and filter changes cancel outstanding requests immediately. The next page starts only on navigation. A missed cache write can require regeneration. See [M8.1 verification](m8-dod.md#m81-preview-queue).

## Adaptive preview limits

The [default configuration](../config.toml.example) uses preview_profile="auto". Linux checks the device under the data directory through sysfs and resolves partitions to their parent disk. Unknown or mixed devices use the conservative profile. Set CLOUD_PREVIEW_PROFILE to hdd or ssd for an explicit override. A separate archive can have different physical characteristics. The controller measures actual prefetch times for both storage locations.

| Profile | Decoder ceiling | Input buffers | Mean slow read | JPEG writes per batch |
|---|---:|---:|---:|---:|
| HDD | 8 | 8 | 300 ms | 24 |
| SSD | 12 | 12 | 75 ms | 24 |
| Conservative | 2 | 4 | 150 ms | 8 |

The CPU setting and available cores further cap decoders. At most three input buffers per decoder are allowed. Each prefetched image is at most 16 MiB. Larger images use the file decoder. FFmpeg keeps its separate worker limit. Up to 24 thumbnail requests can run concurrently, capped at io minus the integer part of io/8. If an admission slot is unavailable, the client can retry 503. Buffer and decoder waits each time out after two seconds.

The controller samples once per second. It halves the buffer window on a slow read interval. It also removes one decoder slot for any of the following conditions.

- Process CPU reaches 98% of available core capacity for two consecutive samples.
- Linux process RSS reaches preview_rss_mb (384 MiB by default, CLOUD_PREVIEW_RSS_MB). This is a pressure threshold. Native decoders and other tasks can exceed it.
- At least eight shared SQLite jobs are queued or all I/O slots are occupied. The optional thumbnail cache queue does not slow decoders.

At least one buffer and decoder remain available. Running work finishes normally. Starting with the third quiet sample, each second restores one worker and two buffers up to the profile ceilings.

thumbnail_cache_mb (CLOUD_THUMBNAIL_CACHE_MB) defaults to 512 MiB of logical JPEG data in SQLite. An 8 MiB pending cache feeds batches of up to 2 MiB. The channel holds one waiting batch behind the active flush. The writer groups arrivals for up to 60 ms when fewer than half a batch are ready. When the channel is full, the renderer returns the image and skips persistence. Entries above 1 MiB bypass persistence. A temporary FIFO tracks committed JPEG bytes and follows metadata invalidations and rollbacks. Startup reconstructs the FIFO in file-ID order. Lowering the cap schedules gradual trimming in batches of at most 24 thumbnails. Eviction clears only media.thumb. SQLite can reuse free pages, so the database file may retain its previous size. No VACUUM is run on the live database. Cache misses and lock conflicts may cause regeneration.

## Camera previews

On startup the server tries an actual HEVC still through CLOUD_FFMPEG (default ffmpeg). The probe uses [a synthetic test pattern](../server/src/testsrc.heic) generated with FFmpeg testsrc2 at 640×360 and macOS ImageIO. Check camera.heic_hevc in administrator metrics. Restart after changing the executable. The decoder needs the fd input protocol, MOV demuxer with HEIF support, HEVC decoder, filters and JPEG encoder. Uniform tiled images additionally need xstack. A missing codec leaves downloads and independent embedded RAW previews available.

New and changed files enter the usual media queue. Unchanged camera files missing media records enter it as the scheduled indexer encounters them. No forced rescan. Recognized extensions include HEIC, HEIF, RAW, DNG, CR2, CR3, NEF, NRW, ARW, RAF, ORF, RW2, PEF and SRW. Extension recognition allows listing. Actual preview support depends on the container. TIFF-style embedded JPEG offsets, single JPEG strips and RAF preview headers are supported. Proprietary layouts such as CR3 can fall back to download. No sensor demosaicing. HEIF requires readable primary properties in the first MiB. Extended box sizes, large item identifiers and unusual derived images can fail.

The server passes an open descriptor to a short-lived child. One camera decode at a time shares the adaptive worker and CPU limits. Queue admission waits up to two seconds. Each child has a five-second wall deadline and a 2 MiB JPEG output cap. Linux additionally limits virtual address space to 640 MiB and CPU time to five seconds. The compressed input limit is 256 MiB. Embedded JPEG data is limited to 16 MiB. Dimensions are capped at 16,000 per axis and 32 million pixels, including padded HEIF grids. The longest output edge is at most 480 pixels. Camera previews use the existing versioned cache. Original downloads remain subject to normal access checks.

Run `python3 -B tests/camera.py` after the locked server build and `./tests/media-linux.sh` after deployment. Both use temporary accounts and synthetic data. The six-tile fixture is a 1536×1024 red frame with a blue lower-right quadrant encoded through macOS ImageIO.

## Duplicate search limits

[Duplicate search](api.md#duplicate-search) starts only on request. The [candidate query](../server/src/duplicates.sql) applies owner and current read grants before grouping by size. Multiple grants for one file count once. Trash, directories, historical versions and unique sizes are excluded. This operation can read large amounts of data on an archive with many equal-size files.

The [worker](../server/src/duplicates.rs) uses SHA-256 with blocks up to 256 KiB and shares the indexer's CPU, read-rate and I/O pressure controls. Planning queries run one at a time. The worker checks the indexed size, inode and modification time before reading. It checks device, inode, size, modification and change timestamps on the descriptor and path after hashing. Long shared reads recheck access between blocks at roughly one-second intervals. Result requests reopen files and verify current grants and identity. The review reflects the indexed candidates at scan start. A new scan picks up newly indexed files and alternative grants after revocation.

Up to eight user jobs including completed reports are retained. The candidate pool uses index_memory_mb at 320 bytes per slot, reserved in blocks of 256. With 128 MiB this admits up to 419,328 candidates in an otherwise empty pool. This accounts for scan records separately from SQLite scratch space and other service memory. Only match records retain slots after sorting. Results expire 30 minutes after completion and are reclaimed within another minute. Restart clears jobs and reports. No file digests are saved in SQLite. No files are removed or merged.

Run `python3 -B tests/duplicates.py` after the locked server build and `./tests/media-linux.sh` for the deployed binary. Both use temporary data.

## Video workers

CLOUD_VIDEO_WORKERS bounds concurrent FFmpeg poster and MP4 jobs. The default is one. Mini-server uses two. Startup spends one slot for up to four seconds decoding a synthetic H.264 frame through VAAPI on /dev/dri/renderD128. A forced surface download to NV12 and nonempty output are required. The fixture in server/src/probe.h264 was generated with FFmpeg testsrc2 at 160×96, one yuv420p libx264 frame. FFmpeg build flags alone do not enable acceleration.

After a successful probe, MP4 and QuickTime inputs try hardware first. A failure, including an incompatible surface or codec, disables further hardware attempts until restart. A fresh output and rewound input allow one software retry under the same permit. Hardware time limits are 6 seconds for posters and 240 for conversions. Total deadlines are 20 and 600 seconds. WebM and Ogg use software. Other acceleration APIs and render nodes are outside this probe. Encoding uses libx264 and optional AAC. Originals stay untouched.

Compatibility playback waits for the full MP4, up to about 2 GiB in local temporary storage per output. Seeking through a fresh HTTP request can incur the full cost again. Prefer direct playback when supported. Cancellation relies on the upstream connection closing. Disable response buffering on intervening proxies and keep the FFmpeg launcher as an exec wrapper. Inspect [playback counters](api.md#video-playback) before changing worker counts. A missing or inaccessible device needs no permission changes for software playback.

## Private LAN TLS staging

The server name is mycloud.home.arpa at 192.168.1.99. The private tls-m10 directory on mini-server holds server.key, server.csr, mycloud.home.arpa.crt and MyCloud-Gen2-LAN-CA.crt. The root signs the leaf directly. Serve the leaf with the existing P-256 server key. The server certificate expires 2028-01-02 at 06:43 UTC. The root expires 2037-01-01 at 06:43 UTC.

The Mac holds the encrypted signing key under `~/Library/Application Support/MyCloudGen2/CA`. The login Keychain item is `MyCloud Gen2 LAN CA` for account `mycloud.home.arpa`. Keep the signing key and passphrase private. Back them up securely and separately. Distribute only the public root certificate to approved clients. Verify its SHA-256 fingerprint independently against the Mac copy before granting trust.

Production uses [direct HTTPS](https://mycloud.home.arpa:8788/) on the LAN. Port 8788 rejects plaintext. Update bookmarks, shared links and DAV client URLs to use the DNS name. Each client needs its own name resolution and trust. The Mac uses a single /etc/hosts mapping. This does not configure LAN-wide DNS.

The Mac login Keychain trusts the root for SSL on mycloud.home.arpa. Chrome rejected hostname-scoped root trust alone. The verified leaf was therefore trusted separately for SSL. Recheck that exact certificate trust on renewal. Keep the old certificate until replacement passes the [isolated Chrome rehearsal](../tests/lan-browser.mjs) and DAV validation. Retire the obsolete trust entry after a successful rotation. The CA SHA-256 fingerprint is `CF:5E:9E:90:43:85:AE:3E:72:A9:C9:2F:8B:5F:A4:35:2D:5D:90:3F:35:95:9A:52:77:4F:92:88:9E:DC:1B:67`.

The health timer validates the served certificate chain and hostname, records expires and days_left, and journals ALERT tls renew at 30 whole days remaining. Renewal is manual. Run `python3 deploy/check-tls.py --ca /path/to/ca.pem` for an independent check. Exit 0 means more than 30 days left, 1 means renew, 2 means verification or connection failure. Test rotation locally with `python3 -B tests/lan-tls.py`. Use `node tests/lan-browser.mjs` for an isolated SSH-forwarded test and add `--live` for a read-only check of the actual login page.

The activation script verifies the key pair, name and chain before restart. A failed startup check restores the previous release and unit. The last pre-TLS unit uses plaintext HTTP. Keep that rollback inside the trusted LAN only and pair it with the matching health script. Never use an expired or mismatched certificate by turning verification off.

## Schema 6 deployment and rollback

[Activation](../deploy/activate.sh) checks the schema before switching releases. For version 5 it stops the service, takes the application lock and uses [SQLite backup](../deploy/schema6.py) in a new private rollback/schema5-* directory. Integrity, foreign keys, version and a SHA-256 seal are checked before the new server starts. No archive or file copy. This is a migration rollback point only. Scheduled backups remain separate and disabled.

If initial activation fails, the guard stops the candidate, verifies the seal, checks the original schema and requires all three new security tables to be empty. It can then set the schema marker back to 5 and restart the previous release. The additive tables stay in place for a retry. The guard refuses to downgrade once security state exists. Keep the current database, WAL and rollback copy intact for manual reconciliation if this occurs. Never replace a live database with an old copy to roll back a binary. A schema 5 binary cannot directly open schema 6.

Restoring a snapshot may revive device trust, DAV keys or spent recovery codes. Review the restored account state before enabling network access. The existing initial-password file, if present, is not a recovery code. Resetting the bootstrap account can leave that file obsolete. The deployment verification script requires valid credentials for authenticated probes.

## Schema 7 deployment and rollback

[Activation](../deploy/activate.sh) stops the schema 6 service before [preparing the private SQLite copy](../deploy/schema6.py) under rollback/schema6-*. The helper acquires the application lock and verifies version, integrity, foreign keys and SHA-256 before startup. A failed initial activation can revert the version marker to 6 after checking the seal, original schema and live integrity. Existing MFA state and writes remain in place. Additive tables and triggers remain installed. Retry rotates the cursor key. A schema 6 executable cannot open a database marked 7.

For a later incident, preserve the current database, WAL and rollback directory. Reconcile intervening writes before any manual recovery. Keep the migration copy private. It contains account data and omits file contents. After restoring a normal application snapshot, clients must rebuild their [scoped indexes](api.md#incremental-file-listing). Check current permissions first. Frequent permission churn or heavy indexing may force earlier rescans than the 30-day idle timeout.

## Resumable staging and recovery

The service creates private `data/.resume-v1` on first use. Allow space for complete staged files plus retained versions. Creation checks physical space and appends protect a 256 MiB margin. Staging does not reserve logical quota. The writer checks growth against the owner's current balance at publication. A maximum of 4096 directories includes completed receipts. Startup and hourly sweeps remove expired sessions seven days after the last accepted append, creation or completion. Replays and status reads do not extend the deadline.

Chunks pass through the bounded writer and sync to disk before advancing the manifest. HDD latency can delay unrelated writes. At most two full-file hashes run concurrently outside the writer. Private staging, versions and live files require same-filesystem hard links. The application must control mutations during publication.

After an interruption start the upload-aware binary before taking an offline snapshot or switching to an older binary. Startup checks pending intents under the store lock before indexing. A matching SQLite receipt finishes cleanup. Otherwise the server undoes its own linked inode and preserves the staged payload for retry. If recovery fails, preserve the full store including staging, database and WAL for inspection. Never manually remove pending intents. Snapshots reject pending publication and exclude all upload sessions. Clients must start new uploads after snapshot restore. The older binary cannot recover intents or exclude staging from backups.

## Folder sync client

Run [folder_sync.py](../client/folder_sync.py) on a trusted Unix client with Python 3.11 or later. Use an existing personal remote folder and local directory. Run against a small isolated folder first. This example contacts the configured LAN HTTPS name and prompts for credentials. Add `--totp` for two-factor login. Python must trust the LAN CA. If needed, point `SSL_CERT_FILE` at the trusted public CA certificate for this invocation. Never disable verification.

```sh
python3 -B client/folder_sync.py "$HOME/Sync" Documents --user alice --state "$HOME/.mycloud-documents" --delete keep
```

- Choose deletion behavior explicitly. With `keep`, a surviving copy restores a missing one. With `trash`, a missing file removes the unchanged counterpart. Local removals move into the private state directory. Remote removals use server trash. A changed counterpart survives a concurrent deletion. A missing mount below the local root can resemble a bulk deletion. Check mounts before using `trash`.
- Use a separate private state directory per folder and client, outside the sync tree on the same filesystem. Its baseline binds server URL, account, remote folder ID and local path and inode. Preserve the baseline and saved files when moving clients. Each saved file has a JSON sidecar with its previous relative name and SHA-256. Recovery copies are never automatically pruned. Keep enough space for downloads, previous copies and upload verification.
- Concurrent edits keep remote bytes at the original name and save the local edit as `conflict-<sha256>` beside it. Name collisions with different bytes stop reconciliation. Renames reconcile as additions and deletions under the selected policy. Remote directories are created locally. Local parent folders are created remotely as files arrive. Empty directory deletion and stable IDs across client renames are unsupported.
- One invocation performs one pass. Repeat after interruption or concurrent changes. Uploaded bytes are read back before advancing the baseline. A failed transfer can leave a private upload session until expiry. The client starts a fresh upload on retry. It scans the account's paginated feed each pass and hashes regular local files. It does not read archive payloads. Runtime scales with account metadata and local file bytes.
- Symlinks and special files are excluded. Use a private tree with no concurrent local writers or directory replacement during the pass. There is no filesystem snapshot. Keep the tree separate from the server data directory and archive. No daemon, scheduler or production sync pair is enabled.

## Camera upload

Use the [mobile instructions](../client/camera-upload.md) on a private trusted Android Chrome profile. The embedded client is off by default. It requires a secure context, IndexedDB, Web Locks and Web Crypto. One foreground tab per account transfers sequential 1 MiB chunks. Web Locks serialize workers in the same profile. A matching digest and create-only publication handle independent profiles. An imported file can use up to 32 MiB for hashing plus browser copies. Plan space for the pending queue and seven-day server staging.

The browser requests persistent storage on activation. It may decline. Site data clearing, private browsing or eviction can lose pending copies. Anyone with profile access can inspect origin storage. Use a separate device profile per person. The app only queues explicitly selected images. It has no service worker, gallery scanner, background daemon or offline cold start. After a restart open the same HTTPS origin and sign in as the same user. The active folder resumes when visible and policy permits. Folder selection follows the path. Pause before moving, replacing or sharing that folder. Existing folder shares can expose uploaded photos.

For quota errors free capacity or raise quota. For a missing folder check its path. For a conflicting digest filename investigate the existing content before resolving manually. The client never replaces it. Revoking a web session stops new authorized requests. Revoke each session separately. DAV token revocation is independent. A request already in flight can finish before pause. Rollback to the prior M11.3 binary requires pausing and closing camera tabs. Preserve browser storage, SQLite, WAL, versions and private staging. The previous client cannot drain this queue. Resume with a compatible release. No database restoration is needed.

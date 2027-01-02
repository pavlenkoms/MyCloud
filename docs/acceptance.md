# Приёмка MyCloud Gen2

[Итог M5 и покрытие раздела 7 ТЗ](m5.md). Далее приведены результаты по мере прохождения этапов.

## Исходный отчёт M1

Среда проверки — macOS arm64, rustc и Cargo 1.86.0, профиль dev, SQLite bundled, локальный диск, HTTP loopback. Указанные результаты относятся к одному запуску. [Чек-лист](DoD.md) отмечает проверенные пункты. M1 закрыта. [Ревью хранилища и перенос](storage-review.md) выполнены исполнителем.

## Подтверждения

| Шаги | Артефакты и результат |
|---|---|
| 0.1–0.3 | [Структура и команды](../README.md), [конфигурация](../config.toml.example), [пример аудита](ops.md). cargo check, fmt --check и clippy с запретом предупреждений прошли. Тест --defaults создал чистую установку, проверил права 0600 и вход по сгенерированному паролю |
| 1.1–1.3 | [Схема](schema.md), [тесты БД](../storage/tests/db.rs), [миграция](../storage/src/lib.rs). Проверены пустая БД, переход v1 → v2, сохранность пользователя, foreign_keys, WAL, integrity_check, CRUD пяти репозиториев и JSONL. 100 параллельных задач записи, одновременное чтение до commit. Метрика queue доступна через API |
| 1.4–1.5 | [Интеграционный тест](../tests/smoke.py) обнаружил внешний файл и его удаление, проверил sync:missing в JSONL. [Восстановление](ops.md) прошло в отдельном каталоге тем же бинарником на той же машине |
| 2.1–2.2 | [Пути](../core/src/lib.rs), [ФС](../storage/src/fs.rs), [контракт](api.md). Проверены симлинк, Unicode, пустой путь, выход за корень, HTTP CRUD, перемещение и копирование, порядок и пагинация |
| 2.3 | Проверены multipart, чтение содержимого ZIP, XHR, одновременный PUT и GET по 1 073 741 947 байт каждый с побайтовым cmp для GET. Для каждой операции curl ограничен 180 секундами. Проверен встроенный потоковый HTTP-сервер. X-Accel-Redirect проверен с Nginx через TLS, включая Range и отказы 401/404 для запросов без авторизации и прямого доступа к internal |
| 2.4–2.6 | Проверены очистка просроченной записи, восстановление дерева и предыдущей версии, избранное и теги. [Playwright](../tests/ui.mjs) прошёл вход, создание папки, две загрузки, восстановление версии, просмотр текста, выдачу ссылки, анонимный GET, отзыв, удаление и восстановление |
| 3.1–3.2 | Basic Auth, cookie, PROPFIND и REPORT с разбором XML. curl проверил MKCOL, PUT, MOVE, COPY, DELETE. davfs2 проверен в отдельной ВМ на M2 |
| 4–5 | Проверены отказы без авторизации, без X-Cloud и с посторонним Origin, выход, скачивание по ссылке и отказ после отзыва. На момент первого прогона был доступен один admin. Сервер генерирует ссылку на отдельный файл на 24 часа |
| 8–9 | На временном дереве из 100 каталогов по 1000 пустых файлов все 100 000 файлов появились в SQLite через 89,0 с от начала создания дерева. Выполнено 1410 HTTP-запросов листинга соседней папки docs из двух файлов. p95 составил 4,8 мс при пороге 500 мс. Замер завершён при появлении последнего файла в БД, до конца второй фазы сверки. Время генерации дерева включено. Лимиты CPU, RSS и байтов I/O не измерялись |

## Воспроизведение

Команды выполняются из корня проекта после установки тестовых зависимостей по README. Для --defaults нужен свободный порт 8080.

```sh
cargo check --workspace --locked
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build --locked
python3 tests/smoke.py --defaults --ui --large
python3 tests/smoke.py --load
python3 tests/proxy.py
```

Прошли семь Rust-тестов и оба запуска интеграционного сценария. Объединённый запуск --defaults --ui --large повторён после форматирования интерфейса и изменения отзыва ссылок. Нагрузочный замер выполнен до этих последних правок.

## Ограничения и следующие проверки

- Перенос проверен на mini-server в чистой Ubuntu командой tests/restore-linux.sh. Пример Nginx проверен на локальном стенде со случайными портами, временным каталогом и сертификатом localhost. Нужен независимый обзор транзакций, прав, защиты от подмены путей и обработки аварий. SQLite, файловая система и JSONL не имеют единого атомарного commit.
- Загрузка через PUT потоковая. ZIP собирается во временный файл перед отправкой. Массовое скачивание в браузере использует Blob. Большие деревья при копировании занимают поток записи. Поддержка регистронезависимых ФС и нормализации Unicode требует дополнительных тестов.
- События для подписчиков, изоляция отказов плагинов и standalone TLS проверены на [M5](m5.md).

## Дополнение M1

После подключения архива пройдены 8 Rust-тестов на обеих системах. Тест переноса на Ubuntu, передача >1 ГиБ и Playwright пройдены. В первом повторном прогоне браузерный тест открывал меню до обновления DOM после PUT. Добавлено ожидание замены прежнего элемента. Повторный запуск прошёл. Подробности в [ревью](storage-review.md).

## M2. WebDAV и учётные записи

На mini-server установлен релиз 20261230T172910Z.JgSyrB7T. Миграция и повторное монтирование davfs2 проверены на 20261230T172610Z.1uHz53VE. Финальное обновление исправило переходы между браузерными диалогами учётной записи. Схема 3, integrity_check вернул ok. Доступность проверена через deploy/verify.sh. Объём индекса archive соответствует источнику, 11 144 файла и 110 каталогов с корнем. Монтирование FUSE имеет флаги ro,nosuid,nodev,noexec. Тесты REST и WebDAV на существующей папке вернули 403 при запросах изменения. Снимок перед миграцией авторизации не содержит дерево внешнего подключения.

- Шаги 3.1–3.3 проверены tests/smoke.py, tests/davfs-vm.sh и tests/auth.py. В ВМ на mini-server davfs2 1.7.2 подключил временный каталог по Basic Auth с use_locks 0 в режиме ro. Проверены листинг, байты контрольного файла и размонтирование. Запись проверена отдельно через curl. JWT проверен через PROPFIND и GET. После отзыва получен 401.
- Шаги 4.1, 4.2 и 4.4 проверены командой python3 tests/auth.py. Проверены создание второго пользователя администратором, изоляция одинаковых имён, запрет доступа к чужому DAV, разграничение ролей, членство в группе, выпуск и отзыв ключа, истечение сессии, неверный CSRF, привязка TOTP и вход с верным и ошибочным кодом. Проверены 429 и Retry-After.
- Повторены cargo test, cargo clippy, tests/smoke.py --ui --large --defaults и tests/proxy.py. Тесты с временными паролями и TOTP не меняют настройки рабочего admin. Реализация и ограничения описаны в [auth.md](auth.md).

Тест tests/ui.mjs воспроизвёл преждевременное закрытие диалога токена. Теперь переход дожидается события close, а при открытии подтверждение сбрасывается. После исправления Chrome прошёл выпуск и отзыв JWT, перезагрузку страницы и файловый сценарий. Активный app.js на mini-server побайтно совпал с проверенным. Обе версии MyCloud и служба подключения архива активны.

## Завершение M2

Релиз 20261231T042043Z.p3RuzM3k на mini-server прошёл deploy/verify.sh и tests/restore-linux.sh. Шаг 4.5 исключён владельцем из M2. Содержимое файлов не шифруется сервером.

- 4.3. tests/providers.py проверяет клиентов OAuth2 и LDAP на имитаторах, PKCE, одноразовый state, запрет внешнего входа администратору и отказ при пустом или неверном пароле. Реальные провайдеры не настроены. Инструкция в [auth.md](auth.md).
- 5.1 и 5.4. tests/sharing.py проверяет чтение и изменение, выход за границы папки, делегирование, запрет расширения прав, каскадный отзыв, смену групповых прав и исключение из группы. При ревью проверены границы личного DAV, повторная авторизация при записи и изоляция внешнего архива.
- 5.2 и 5.3. Проверены пароль, смена токена, истечение, частичный предпросмотр, отказ в скачивании, анонимная загрузка, тип, объём, совпадение имён и запрет листинга. tests/ui.mjs проверяет гостевую форму в Chrome.

## M3. Медиа

- 6.1 и 6.4. cargo test --workspace --locked проверяет уменьшение JPEG, PNG и WebP, извлечение EXIF и регистрацию обработчика MIME. На клиенте tests/media.mjs проверяет registerViewer.
- 6.2. tests/media.py создаёт MP4 и JPEG с тестовыми координатами. Контрольный процесс FFmpeg задерживается на 600 мс для проверки одновременных запросов. Второй получает 503, после завершения первого слот возвращается. Проверены постер и контейнер MP4.
- 6.3 и 7.2. Chrome открывает карточки, воспроизводит видео при наведении, проверяет фактическую ширину плитки, переключение стрелкой и закрытие по Escape.
- 7.1 и 7.3. Проверены появление и удаление фото, поиск Paris по EXIF GPS, точная дата, карта, пагинация, попадание в кэш и отзыв доступа к миниатюре. Тест повторной записи из tests/smoke.py выявил конфликт уникальности в очереди. Исправлен явным ON CONFLICT(file) DO NOTHING. Повторный запуск с --ui --large --defaults прошёл, включая 1 ГиБ + 123 байта. Также прошли Clippy, tests/auth.py, tests/providers.py, tests/sharing.py и tests/proxy.py.

На mini-server активирован релиз 20261231T042915Z.SC52KfhF. Перед переходом на схему 5 сохранён snapshots/pre-media-20261231T042733Z без внешнего архива. В релизе прошли 11 Rust-тестов. deploy/verify.sh подтвердил рабочую директорию, порт, REST, DAV и флаги ro,nosuid,nodev,noexec. tests/restore-linux.sh проверил перенос контрольного снимка на чистую Ubuntu. tests/media-linux.sh прошёл на Ubuntu с FFmpeg 8.0.1 из tools. При замене фотографии без GPS проверены сброс кэша и исчезновение места из поиска. В tests/sharing.py подтверждено изменение прав сразу у двух участников группы и сохранение прав второго после исключения первого.

Первичная индексация на mini-server завершена. tests/check-gallery.sh зафиксировал 10 210 медиаобъектов, пустую очередь media_pending, pending=false в API и integrity_check=ok. Получена страница из 100 объектов с more=true. Для JPEG из archive два последовательных запроса дали miss и hit. Проверка не выводит пути пользовательских файлов и геометки.

## Файловый менеджер после M3

В списке и сетке файлов показываются миниатюры JPEG, PNG, GIF, WebP и постеры MP4, MOV, WebM, Ogg Video. Они загружаются по мере прокрутки через /api/thumb с учётом выданных прав. В корзине и для неподдерживаемых форматов остаётся значок файла.

В tests/media.py и tests/media.mjs добавлена проверка в Chrome на 905 файлах. Открыты страницы 1, 3 и 10, проверены пять последних записей, переход по введённому номеру, фильтрация, счётчик total, компактная панель при ширине 390 пикселей, миниатюры в обоих режимах и раздельная прокрутка списка и бокового меню. Переключение страницы возвращает список к началу с сохранением позиции меню.

## M4. Производительность

[Методика, замеры и ревью](m4.md). На mini-server пройдены плановая сверка 100 000 файлов, прерывание в обеих фазах, контроль времени отклика, лимитов, перегрузки и массовой генерации миниатюр. В браузере проверена одновременная загрузка 12 файлов. Миграция схемы для M4 не требуется.

## Приоритет миниатюр

[Сравнение на 100 крупных JPEG и проверки порядка загрузки](m4.md#очередь-миниатюр-на-странице). Клиентские проверки запускаются через python3 tests/media.py. Запись производных данных можно пропустить при занятой БД. Для оригиналов требования к фиксации не менялись.

## Дата съёмки

В tests/media.py на тестовом JPEG проверено DateTimeOriginal, получение даты через выданное право, запрет после отзыва и отсутствие прежней даты после замены снимка. В Chrome tests/media.mjs проверяет подпись «Снято 17.04.2025 в 12:45» в файлах и галерее, а также её исчезновение при переходе к видео. tests/preview-order.mjs проверяет подпись при отсутствии EXIF.

## M6 first increment

[Deployment and test evidence](m6-review.md#first-deployment-evidence) for `20261231T113053Z.v5dTZxSX`. [M6 acceptance](m6-dod.md) remains open.

## M6 archive recovery

[Release evidence](m6-review.md#archive-metadata-recovery-evidence) for `20261231T113859Z.nqpaFpXL`. [M6.3 gates](m6-dod.md) distinguish synthetic recovery from live mount checks.

## M6.1–M6.3 verification

[Isolated bindfs cutover and rollback](m6-review.md#isolated-archive-drill) passed with the installed release `20261231T113859Z.nqpaFpXL`. [M6.4–M6.8](m6-dod.md) remain open.

## M6.4 monitoring

[Local health alerts](m6-review.md#health-monitor) deployed and verified on `20261231T150549Z.hEndZus3`. The current [M6 gates](m6-dod.md) track remaining work.

## M6.5 consistency

[Audit evidence](m6-review.md#consistency-audit) and [operator procedure](consistency.md) for release `20261231T152253Z.I0xKAPwQ`. Backup scheduling and pruning remain disabled.

## M6.6 scheduler implementation

[Deployment and synthetic drill](m6-review.md#backup-scheduling) passed for `20261231T155705Z.IpP8heqA`. [Production acceptance](m6-dod.md) remains pending owner approval of storage and downtime.

## M6.6 settings CLI

Release `20261231T161351Z.zrPg2xRy` verified on mini-server. [Settings tests](../tests/scheduler.py) passed locally and in the Linux drill. Coverage includes disabled drafts, partial edits, simulated volume discovery, invalid edits, job locking and private file permissions. The [CLI](backup-schedule.md#edit-settings) showed disabled defaults. No production config file or target was created. The timer remained disabled and inactive. REST and DAV denied archive writes.

## M6.6 admin backup editor

Release `20261231T162013Z.HzdJMGxr` confirmed through the running executable, installed helper path and served app.js. [API tests](../tests/backup-ui.py) passed locally and with the deployed binary and helper under a temporary HOME. [Chrome tests](../tests/backup-ui.mjs) covered desktop and 375-pixel layouts, validation, draft persistence, cancellation and non-admin visibility. Password and smoke browser regressions, 21 Rust tests, formatting and Clippy passed. Timer switching was mocked. The production timer remained disabled and inactive, no production destination was selected, and REST and DAV denied archive writes.

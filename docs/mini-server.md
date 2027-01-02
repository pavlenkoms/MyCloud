# Развёртывание Gen2 на mini-server

Целевой хост — Ubuntu amd64, SSH-псевдоним `mini-server`, пользователь `maxim`. [Веб-интерфейс](https://mycloud.home.arpa:8788/) работает по HTTPS в локальной сети. На клиенте имя mycloud.home.arpa должно разрешаться в 192.168.1.99. Настройте доверие к [сертификату](ops.md#private-lan-tls-staging) перед входом. Старый адрес HTTP не перенаправляет запросы. Не открывайте порт в интернет.

Рабочая директория службы и корень развёртывания — `/mnt/storage/disk1/my_cloud_gen2`. Проверка mountpoint защищает от запуска на системном разделе при отсутствии диска.

| Путь от корня | Назначение |
|---|---|
| data | Файлы, SQLite, аудит, версии, корзина, первоначальный пароль |
| config.toml | Необязательные настройки. Переменные службы имеют приоритет |
| tls-m10 | Закрытый ключ сервера, CSR, сертификат и открытый сертификат центра сертификации |
| current | Символическая ссылка на активный релиз |
| releases | Бинарники и копии unit-файла |
| src | Ссылка на последний отправленный набор исходников |
| cache | Кэш Cargo и артефакты компиляции |

С рабочей машины в корне проекта выполните

```sh
./deploy/mini-server.sh
./deploy/verify.sh
```

Первый скрипт передаёт только выбранные исходники и конфигурацию сборки. Файлы из локального data не отправляются. Cargo запускается в одноразовом контейнере Rust 1.86 с лимитами 2 CPU и 3 ГиБ. Каталог пользовательских данных в контейнер не монтируется. После тестов и сборки активируется пользовательский unit `~/.config/systemd/user/mycloud-gen2.service`. Для запуска после перезагрузки у maxim включён linger. Служба `mycloud.service` обслуживается отдельно.

Второй скрипт проверяет рабочую директорию процесса, бинарник, доступ по локальной сети и 401 без входа. Пока существует файл первичного пароля, он дополнительно проверяет REST и WebDAV на сервере.

Вход под admin. Для первого входа получите пароль в своём терминале

```sh
ssh mini-server 'cat /mnt/storage/disk1/my_cloud_gen2/data/initial-password'
```

После входа [смените пароль](auth.md#смена-пароля) и сохраните новый в менеджере паролей. Сервер удалит файл с первоначальным паролем. Повторный деплой не сбрасывает пароль. При перезапуске текущие сессии завершаются.

## Диагностика

```sh
ssh mini-server 'systemctl --user status mycloud-gen2.service --no-pager'
ssh mini-server 'journalctl --user -u mycloud-gen2.service -n 40 --no-pager'
```

Старые каталоги исходников и релизы сохраняются. При неуспешной проверке запуска скрипт пытается вернуть предыдущий бинарник и unit. Автоматического отката миграций БД нет. Перед обновлением схемы выполните [согласованный бэкап](ops.md) при остановленной службе из рабочего каталога командой `./current/cloud-server backup ./snapshot-01`, указав уникальное имя снимка.

## Подключение archive

Исходный каталог /mnt/storage/disk1/archive подключён в data/files/1/archive пользовательским юнитом mycloud-gen2-archive.service через bindfs. На сервере Ubuntu пакет bindfs распакован командой apt download и dpkg-deb -x в tools. Системные пакеты и fstab не изменялись. Обязательны /dev/fuse, fusermount3 и libfuse3. Подключение запускается зависимостью службы Gen2. Флаги монтирования ro,nosuid,nodev,noexec проверяются при развёртывании. Отсутствие подключения блокирует запуск приложения. Маркер data/.archive-ro резервирует имя archive в API даже при потере подключения.

Проверка на сервере

```sh
cd /mnt/storage/disk1/my_cloud_gen2
systemctl --user status mycloud-gen2-archive.service --no-pager
findmnt -M "$PWD/data/files/1/archive"
```

Файлы видны в учётной записи admin в папке archive. Создание, перезапись, перенос, удаление и изменение меток запрещены. Владелец может выдать ссылку на чтение или открыть доступ пользователю либо группе с правом чтения. Запрос файлов и делегирование для архива запрещены. Скачивание отдельных файлов и выбор нескольких файлов для ZIP разрешены. ZIP целого дерева архива отключён, чтобы предотвратить заполнение диска временным файлом. ZIP корня не пересекает границу ФС. Архив резервируется отдельно. Контролируйте права на исходный каталог, изменение через другие приложения остаётся возможным.

Для входа и выпуска JWT рекомендуется [SSH-туннель](auth.md).

## Проверка davfs2

На mini-server подготовлены tools/usr/sbin/mount.davfs и локальная копия libneon, а также tools/davtest с QEMU, SeaBIOS и образом ядра Ubuntu. Они получены через apt download и dpkg-deb -x, системная установка davfs2 не требуется. Запуск из проекта на Mac

```sh
ssh -o BatchMode=yes mini-server 'bash -s' < tests/davfs-vm.sh
```

Сценарий формирует initramfs с активным бинарником и синтетическим файлом. QEMU работает в режиме TCG с 1 ГиБ ОЗУ без сетевого адаптера и подключённых дисков. Внутри гостевой системы WebDAV доступен по loopback. Успешный результат — DAVFS_MOUNT_OK. При смене версии ядра хоста нужно распаковать подходящий linux-image в tools/davtest. Для дерева данных приложения эта проверка безопасна, рабочие файлы в гостевую систему не передаются.

## Медиатека

Служба вызывает current/ffmpeg.sh через CLOUD_FFMPEG. На этом сервере пакеты FFmpeg и зависимостей Ubuntu amd64 распакованы без системной установки в tools/ffmpeg. Для переноса на другой хост нужен FFmpeg с libx264, AAC и MJPEG. При системной установке задайте CLOUD_FFMPEG=/usr/bin/ffmpeg через пользовательский systemd override. Обновляйте частные пакеты отдельно. Проверьте current/ffmpeg.sh -version и ./tests/media-linux.sh с рабочей машины. Скрипт использует изолированные данные.

CLOUD_VIDEO_WORKERS по умолчанию равен 1. На mini-server установлено 2 для одновременной обработки двух видеопостеров. Таймаут постера 20 секунд, преобразования 600 секунд, предел вывода около 2 ГиБ. Длинное видео может оборваться на лимите. Предусмотрите место в data/tmp. Оригинал сохраняется. Формат совместимости пользователь выбирает в просмотрщике.

Для EXIF читаются первые 256 КиБ. При отсутствии координат фото остаётся в сетке. Карта показывает текущую страницу с GPS. Город определяется приблизительно в радиусе около 55 км. Используются встроенные данные [Natural Earth](https://www.naturalearthdata.com/about/terms-of-use/) из ne_110m_land и ne_10m_populated_places. Внешних запросов с координатами нет. Получатель общего фото видит его геометку.

## Сборка M4

deploy/build.sh собирает mycloud-gen2-rust:1.86-jpeg по [Dockerfile.jpeg](../deploy/Dockerfile.jpeg). В образ добавлены CMake и NASM. Включение fast-jpeg требует SIMD, код TurboJPEG компонуется статически. Системные библиотеки Ubuntu не меняются. Для сравнения без ускорения используйте cargo build --release --locked -p cloud-server без флага --features fast-jpeg. На mini-server установлен CLOUD_CPU=4, видео ограничено отдельным семафором.

Для полного испытания запустите ./tests/m4-linux.sh из корня проекта. Требуются свободные 100 000 inode и место для контрольных JPEG, SQLite, WAL и временных файлов. На время тестирования процесс занимает все доступные ядра. Запланируйте испытание на период низкой активности. Скрипт создаёт временные каталоги m4-test-* в рабочей директории Gen2, запускает отдельные экземпляры на случайных портах loopback, дважды принудительно завершает только тестовые процессы и удаляет собственные временные данные. Настройки рабочего пользователя не используются.

## M6 health monitor

The deployment installs [the probe](../deploy/health.py) under ~/.local/lib/mycloud-gen2 and starts [a user timer](../deploy/mycloud-gen2-health.timer) every five minutes. It also runs once at installation. The copy on /home can report missing disk1. The installer refuses locally edited copies. User service overrides belong in systemd drop-ins.

Run these commands as maxim on mini-server.

```sh
systemctl --user list-timers mycloud-gen2-health.timer
systemctl --user start mycloud-gen2-health.service
cat ~/.local/state/mycloud-gen2/health/status.json
journalctl --user -u mycloud-gen2-health.service --grep='^(ALERT|UNKNOWN|RECOVERED)' --no-pager
python3 ~/.local/lib/mycloud-gen2/health.py
```

The last command prints fresh JSON without changing alert state. Exit 1 indicates a failed check or stale backup. Unknown readings are advisory. The timer service exits successfully after recording findings. Inspect status.json and the journal for incidents. Local messages contain fixed check names and states only. Repeated states stay silent. A failed overall probe retains prior issues until measurements resume. State files are private, atomically replaced and protected by a process lock. Overall check timeout is 30 seconds. The systemd service has a 45-second deadline.

Checks cover the systemd user service and expected anonymous HTTP 401, space and inodes on / and disk1, disk1 mount point, archive marker, exact read-only bindfs source and flags, and a directory read. SMART uses smartctl health status only when the device is accessible to the service account. Missing permission, unsupported output and standby can produce unknown. No sudo, mount changes, automatic repairs, deletion or external delivery.

The backup reading uses the newest regular 65-byte .mycloud-snapshot-v1 marker directly under a generation in the existing snapshots directory. The timestamp measures seal age only. Verification and recovery remain separate checks. Legacy directories without seals yield unknown. No destination is configured for new backups. The [archive drill](archive-recovery.md#isolated-rehearsal) records its latest result and age locally. It still runs manually.

Defaults are MIN_FREE_BYTES=1073741824, MIN_FREE_INODES=1000 and MAX_BACKUP_AGE_SECONDS=172800. To override use `systemctl --user edit mycloud-gen2-health.service` with positive integer Environment settings under [Service]. Start the service again to apply the thresholds. For maintenance, disable polling with `systemctl --user disable --now mycloud-gen2-health.timer`. Re-enable with `systemctl --user enable --now mycloud-gen2-health.timer`. Deployment enables the timer.

## M6.6 backup units

Deployment installs the [backup scheduler](backup-schedule.md) alongside the health probe. Only the health timer is enabled by deployment. After scheduled jobs run, the health report uses the recorded verified recovery point and job status. With no job history it retains the existing snapshots inventory check.

## Web backup settings

The user unit passes CLOUD_BACKUP_HELPER=%h/.local/lib/mycloud-gen2/backup.py to the server. Keep this script and health.py writable only by the operator. They run under the same account as the scheduler. The [admin screen](backup-schedule.md#admin-screen) shares the configuration and job lock with the CLI.

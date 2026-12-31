# MyCloud Gen2

Локальный файловый менеджер для macOS и Linux. Rust 1.86+, Tokio, Axum, встроенный SQLite с WAL. Статика входит в бинарник. Для запуска Node.js не нужен.

## Быстрый старт

Из корня проекта выполните

```sh
umask 077
cargo run --locked -p cloud-server
```

Откройте [MyCloud](http://127.0.0.1:8080). Логин `admin`. На первом запуске сервер создаёт случайный пароль в `data/initial-password` с правами 0600. Перенесите его в менеджер паролей и удалите файл. Для автоматической установки передайте `CLOUD_PASSWORD` из секретного хранилища до первого запуска. Минимум 12 байт. При последующих запусках переменная пароль не меняет.

Это сборка для тестирования в доверенной сети. Пользователи, 2FA и токены описаны в [инструкции](docs/auth.md). Не публикуйте её в интернете. Пароль, сессии, WebDAV и ссылки требуют отдельного ревью безопасности. Ограничения перечислены в [отчёте](docs/acceptance.md).

## Структура

| Каталог | Назначение |
|---|---|
| core | Конфигурация, пути, MIME |
| storage | Файловые операции, версии, ZIP, SQLite, миграции, аудит |
| indexer | Сверка файлов с БД, события notify, очистка корзины |
| media | EXIF, GPS, локальный справочник городов, миниатюры и реестр MIME |
| server | HTTP, REST, WebDAV и точка входа |
| web | Встроенная страница, ES-модуль и стили |
| tests | Интеграционные проверки, Playwright |
| docs | [ТЗ](docs/TZ.md), [DoD](docs/DoD.md), [API](docs/api.md), [схема](docs/schema.md), [эксплуатация](docs/ops.md) |

## Проверки

```sh
cargo check --workspace --locked
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo build --locked
python3 tests/smoke.py
npm ci --prefix tests --ignore-scripts
python3 tests/smoke.py --ui --large
python3 tests/auth.py
python3 tests/providers.py
python3 tests/sharing.py
python3 tests/media.py
python3 tests/smoke.py --load
```

Тесты запускают временный сервер на случайном порту loopback. Нужны Python 3, curl и cmp. Для tests/media.py дополнительно нужен FFmpeg с libx264. Для браузерных тестов нужны Node.js и Google Chrome. Для `--large` оставьте 5 ГиБ свободного места. `--load` создаёт и удаляет 100 000 временных файлов. Запускайте его отдельно от проверки бэкапа.

## Тестовый сервер

[Развёртывание и проверка на mini-server](docs/mini-server.md) · [Интерфейс Gen2](http://192.168.1.99:8788/)

## Производительность

Настройки, метрики, профиль Tokio и правила пакетной записи SQLite описаны в [эксплуатации](docs/ops.md). Быстрая сборка JPEG для Linux amd64 и macOS arm64 использует CMake и libjpeg-turbo. На x86 нужен NASM. Обычная сборка сохраняет декодер image.

```sh
cargo build --locked --release -p cloud-server --features fast-jpeg
cargo test --locked --workspace --features cloud-server/fast-jpeg
```

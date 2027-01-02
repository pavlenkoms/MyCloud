# Схема SQLite

Схему задают [001.sql](../storage/src/001.sql) и [002.sql](../storage/src/002.sql). Каждая миграция меняет user_version внутри собственной транзакции. Более свежая версия схемы останавливает запуск. Перед миграциями выполняется PRAGMA integrity_check. Включены внешние ключи и WAL. Записи проходят через один поток и очередь mpsc на 128 задач. Чтение использует отдельные read-only соединения.

| Таблица | Содержание и связи |
|---|---|
| users | Уникальное имя, Argon2-хеш, роль, поле для TOTP |
| groups, members | Группы и связь многие-ко-многим с users |
| files | Уникальная пара owner и path, родитель, тип, байты, mtime в нс, inode |
| file_versions | Несколько сохранённых объектов на file, время создания |
| shares | Ссылка на file, токен, срок, поля для получателя и прав |
| tags, file_tags | Уникальные имена тегов и связь многие-ко-многим с files |
| favorites | Пара пользователь и файл |
| trash | Ссылка на корень удалённого дерева, исходный путь, дата и объём |
| audit_log | Время Unix в секундах, инициатор, событие, путь |

Внутренние пути корзины начинаются с / и номера записи. Обычные пути относительны. При перемещении и восстановлении меняются пути поддерева, идентификаторы сохраняются. Физические версии хранятся в versions, объекты корзины в trash. В текущей сборке пользователь admin имеет ID 1.

Внешнее удаление при сверке очищает строку файла и зависимые записи. Оно обходит прикладную корзину. Файлы старых версий могут остаться без ссылки. Для сохранения истории используйте API.

[Миграция 003](../storage/src/003.sql) добавляет app_tokens с внешним ключом uid, названием устройства, 32-байтовым ключом, датами создания и окончания действия. Секреты находятся в БД. Снимки следует хранить с теми же ограничениями доступа, что и рабочие данные. Таблицы groups и members подключены к административному API. Служба использует owner и uid для разграничения данных.

[004](../storage/src/004.sql) добавляет инициатора и родительское право к shares. Удаление родителя каскадно отзывает делегированные права. max_bytes и types задают ограничения приёма файлов.

[005](../storage/src/005.sql) добавляет очередь media_pending и таблицу media с внешним ключом на files. Триггеры при изменении пути, размера, времени или inode удаляют прежние метаданные и кэш JPEG. Фоновый обработчик проверяет версию перед записью. Координаты, дата и миниатюры хранятся в SQLite. Учитывайте их при защите снимков.

## Account security

[006](../storage/src/006.sql) adds otp_steps, recovery_codes and trusted_devices. The last accepted TOTP time step survives restart. Recovery and device credentials use SHA-256 digests of random UUIDv4 values. SQLite holds expiry times, device labels and user references with cascading deletion. No plaintext recovery codes or device cookies are stored. Restoration from an older database can restore revoked credentials or undo replay state. Review access before allowing restored clients to reconnect.

## Archive metadata in snapshots

The live schema is version 7. Only the staged snapshot creates archive_files_v1, archive_shares_v1, archive_tags_v1 and archive_favorites_v1. These hold associated file identities and copies of shares, file_tags and favorites before the active index rows cascade away. Users, groups, memberships and tag definitions remain in their normal tables. The server refuses startup on pending recovery tables. [Offline recovery](archive-recovery.md) restores selected rows with original IDs under foreign key checks and drops staging tables in one transaction.

## Change journal

[007](../storage/src/007.sql) writes sync_log in the same transaction as indexed inserts, moves, content metadata changes and removals. Each row has an increasing sequence, owner and file ID. Prior visible paths are retained for moves and deletions so the server can determine which scopes need tombstones. Treat the database and rollback points as sensitive. Every 256 inserts the journal trims sequences older than the last 131,072 across all owners. On idle systems rows can persist indefinitely.

sync_identity holds the cursor key and grant generation. Removing or updating a membership or internal share advances the generation globally. This forces even unrelated grant clients to refresh, including delegated clients after reauthorization. Owner cursors remain independent. The snapshot writer clears the staged journal and rotates the staged key. The live feed continues unchanged.

## Upload receipts

M11.2 retains schema 7. A private JSON manifest tracks principal, grant, relative and resolved destination, parent inode, prior file identity, length, SHA-256 and acknowledged offset. A pending intent records the SQLite audit row ID. The writer commits an `upload:complete` row keyed by upload ID in `audit_log.path`, a node event, file metadata, version accounting and the existing sync triggers together. Recovery checks both row ID and upload ID because a rolled-back row ID can be reused. SQLite is authoritative. The JSONL node mirror may contain an attempted operation if commit fails.

## Browser camera queue

M11.4 keeps SQLite schema 7 and the existing staging, receipts, version accounting and change journal. No migration. IndexedDB v1 on the browser origin separates databases by UID and login. The settings store holds one active personal folder and its policy. Jobs and copied blobs use a compound key of folder path and SHA-256. Jobs retain size, detected extension and resumable upload ID. The server offset is authoritative. Job and blob are added together and removed together on confirmation. These local copies are outside server snapshots. No password, session cookie, CSRF value or DAV credential is written to the queue.

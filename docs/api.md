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

Владелец получает и выдаёт права через GET и POST /api/grants?path=team. Тело запроса — `{"group":"staff","rights":3}` или `{"user":"alice","rights":5}`. Чтение обязательно (1), к нему прибавляются изменение (2) и делегирование (4). Повторная выдача заменяет прежнюю запись. DELETE /api/grants?id=123 отзывает всю зависимую цепочку. При делегировании замените path на grant с ID полученного права. Нельзя расширить права или передать больше исходного дерева. Проверка учитывает текущее членство в группах.

GET /api/received возвращает доступные объекты. Передавайте grant и относительный path в /api/content и /api/files. Для отдельного файла path пуст. С правом изменения доступны PUT, POST и DELETE в пределах папки. DAV остаётся в личном пространстве.

POST /api/share?path=note.txt принимает `{"password":"example-only","seconds":3600,"no_download":true}`. Без настроек срок 24 часа, допустимы 1–31536000 секунд. Пароль необязателен, 8–256 байт, HTTP Basic с любым именем. Повторный выпуск отзывает прежний URL. Для GET /s/{token} с запретом скачивания доступны уменьшенное изображение, фрагмент текста или размер. Запрос оригинала с download=true отклоняется. Предпросмотр можно сохранить или сфотографировать.

Для папки используйте `{"request":true,"max_bytes":10485760,"types":["jpg","png","pdf"]}`. Форма /request/{token} отправляет PUT /s/{token}?path=name.jpg с X-Cloud: 1. Один файл за запрос. Лимит по умолчанию 10 МиБ, максимум 1 ГиБ. Доступны jpg, jpeg, png, pdf, txt и при явном выборе webp. Проверки формата не заменяют антивирус. Имя получает уникальный префикс. Чтение и листинг запрещены.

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

Серверный cloud_media::Registry принимает обработчик через register(mime, handler). Функция получает открытый std::fs::File и длину стороны u32, возвращает anyhow::Result<Vec<u8>> с JPEG. Зарегистрируйте обработчик перед созданием Arc в server/src/main.rs. Для нового формата также добавьте распознавание в core::mime и включите его в список индексируемых форматов в indexer/src/photos.rs. Пример вызова обработчика в тесте plugin_dispatch. Это интерфейс расширения при сборке. Изоляция сторонних плагинов относится к следующему этапу.

## Диагностика M4

GET /api/metrics доступен администратору. Поля и единицы измерения описаны в [эксплуатации](ops.md). fast_jpeg показывает наличие ускоренного декодера в бинарнике. thumb_queue — сколько миниатюр ожидает записи в SQLite, включая текущую порцию. Сначала проверяются права и версия открытого файла, затем кэш. Временный кэш привязан к ID, mtime, размеру и inode. При прерывании до записи миниатюра пересоздаётся по запросу.

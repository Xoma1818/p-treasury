# Kazna 0.55.1 · Сопоставление зависимостей с OSV

## Повторная сверка 13 декабря

В локальной ветке на `c600118d` обновлены `calamine` до 0.39.0, `serde_json` до 1.0.157, `rusqlite` до 0.41.1 и `libsqlite3-sys` до 0.39.1. После обновления SQLite два теста выявили потерю связи с заметкой при отмене импорта. Исправлено сохранение массивов ссылок в JSON. Добавлена проверка с оплаченным напоминанием.

Повторная сверка с публичной выгрузкой OSV для crates.io по методике ниже охватила 596 версий. Совпало 12 версий пакетов. В дерево Windows с обычными и сборочными зависимостями вошли 6 из них — `chrono 0.4.45`, `cookie 0.18.2`, `tokio 1.54.0`, `ttf-parser 0.25.1`, `url 2.5.8`, `zip 4.6.1`. Приоритет разбора и ссылки на записи приведены ниже. Эти совпадения требуют отдельного анализа достижимости. Для npm состав не менялся, восемь прежних совпадений в инструментах разработки остаются открытыми. Повторная загрузка реестра npm не выполнялась.

## Исходная проверка

Снимок исходников `2acaacc75deddfdb4f2de9284489984aaa4770aa` в локальной ветке `codex/kazna-0551-stability` от 12 декабря 2026 года. [Общий отчёт](technical-0.55.1.md).

Скачаны публичные [выгрузки OSV](https://google.github.io/osv.dev/data/) для crates.io и npm. Список зависимостей, исходники и сведения о бюджете на сервер не отправлялись. Локально сопоставлены имена и точные версии по явным перечням версий и интервалам SEMVER и ECOSYSTEM из [схемы OSV](https://ossf.github.io/osv-schema/). Отозванные записи исключены, ссылки на совпадающие псевдонимы объединены. Сопоставление сделано локальным скриптом, без специализированного сканера. Оно не проверяет все условия сборки, достижимость ветвей кода или исправления в нативных библиотеках. Отдельные записи сообщают о прекращении сопровождения.

Для Windows использован вывод `cargo tree -p budget-app -e normal,build --prefix none --depth 60 --locked --offline --features custom-protocol --no-dedupe` в среде x64 GNU LLVM. Сюда входят и зависимости сборки. «Вне графа» относится только к этой конфигурации. Категория npm взята из `dev` в [package-lock.json](../../package-lock.json). Зависимости Rust взяты из [Cargo.lock](../../Cargo.lock).

## crates.io

Проверено пар «пакет и версия» — 596. С записями в базе совпало 15. Из них в графе Windows — 9.

Архив [all.zip](https://osv-vulnerabilities.storage.googleapis.com/crates.io/all.zip) · SHA-256 `d4f0b8b84bc87b9370a546ff3545217a7019dca597660ebec3f5d52a23a677ea`. Выгрузка по ссылке обновляется.

| Пакет с версией | Где найден | Идентификаторы для проверки |
|---|---|---|
| `calamine 0.37.0` | Windows | [RUSTSEC-2026-0436](https://osv.dev/vulnerability/RUSTSEC-2026-0436) · [RUSTSEC-2026-0628](https://osv.dev/vulnerability/RUSTSEC-2026-0628) |
| `chrono 0.4.45` | Windows | [RUSTSEC-2026-0543](https://osv.dev/vulnerability/RUSTSEC-2026-0543) |
| `cookie 0.18.2` | Windows | [RUSTSEC-2026-0594](https://osv.dev/vulnerability/RUSTSEC-2026-0594) |
| `libsqlite3-sys 0.38.2` | Windows | [RUSTSEC-2026-0459](https://osv.dev/vulnerability/RUSTSEC-2026-0459) |
| `serde_json 1.0.154` | Windows | [RUSTSEC-2026-0649](https://osv.dev/vulnerability/RUSTSEC-2026-0649) · [RUSTSEC-2026-0650](https://osv.dev/vulnerability/RUSTSEC-2026-0650) · [RUSTSEC-2026-0659](https://osv.dev/vulnerability/RUSTSEC-2026-0659) |
| `tokio 1.54.0` | Windows | [RUSTSEC-2026-0384](https://osv.dev/vulnerability/RUSTSEC-2026-0384) |
| `ttf-parser 0.25.1` | Windows | [RUSTSEC-2026-0192](https://osv.dev/vulnerability/RUSTSEC-2026-0192) |
| `url 2.5.8` | Windows | [RUSTSEC-2026-0592](https://osv.dev/vulnerability/RUSTSEC-2026-0592) |
| `zip 4.6.1` | Windows | [RUSTSEC-2026-0545](https://osv.dev/vulnerability/RUSTSEC-2026-0545) · [RUSTSEC-2026-0548](https://osv.dev/vulnerability/RUSTSEC-2026-0548) · [RUSTSEC-2026-0429](https://osv.dev/vulnerability/RUSTSEC-2026-0429) · [RUSTSEC-2026-0367](https://osv.dev/vulnerability/RUSTSEC-2026-0367) · [RUSTSEC-2026-0368](https://osv.dev/vulnerability/RUSTSEC-2026-0368) · [RUSTSEC-2026-0369](https://osv.dev/vulnerability/RUSTSEC-2026-0369) |
| `glib 0.18.5` | Вне графа | [RUSTSEC-2024-0429](https://osv.dev/vulnerability/RUSTSEC-2024-0429) |
| `proc-macro-error 1.0.4` | Вне графа | [RUSTSEC-2024-0370](https://osv.dev/vulnerability/RUSTSEC-2024-0370) |
| `rustix 1.1.5` | Вне графа | [RUSTSEC-2026-0486](https://osv.dev/vulnerability/RUSTSEC-2026-0486) |
| `zbus_names 4.3.5` | Вне графа | [RUSTSEC-2026-0371](https://osv.dev/vulnerability/RUSTSEC-2026-0371) |
| `zvariant 5.15.1` | Вне графа | [RUSTSEC-2026-0370](https://osv.dev/vulnerability/RUSTSEC-2026-0370) |
| `zvariant_derive 5.15.1` | Вне графа | [RUSTSEC-2026-0372](https://osv.dev/vulnerability/RUSTSEC-2026-0372) |

## npm

Проверено пар «пакет и версия» — 303. С записями в базе совпало 8. Все относятся к инструментам разработки.

Архив [all.zip](https://osv-vulnerabilities.storage.googleapis.com/npm/all.zip) · SHA-256 `e653fde58fc01459a30f99cdeea8401a1969043b6ee5ed903ff1dfdf35aeca52`. Выгрузка по ссылке обновляется.

| Пакет с версией | Где найден | Идентификаторы для проверки |
|---|---|---|
| `basic-ftp 5.3.1` | Разработка | [GHSA-5pm8-86m8-9m6r](https://osv.dev/vulnerability/GHSA-5pm8-86m8-9m6r) · [GHSA-c475-qrg2-pj4r](https://osv.dev/vulnerability/GHSA-c475-qrg2-pj4r) · [GHSA-r4jh-29pc-gfqr](https://osv.dev/vulnerability/GHSA-r4jh-29pc-gfqr) |
| `cross-spawn 7.0.6` | Разработка | [GHSA-ghv9-86vm-4v8m](https://osv.dev/vulnerability/GHSA-ghv9-86vm-4v8m) · [GHSA-m6qr-m48x-3xhh](https://osv.dev/vulnerability/GHSA-m6qr-m48x-3xhh) · [GHSA-w3gc-668g-rf8f](https://osv.dev/vulnerability/GHSA-w3gc-668g-rf8f) |
| `css-what 6.2.2` | Разработка | [GHSA-2xp8-p559-r942](https://osv.dev/vulnerability/GHSA-2xp8-p559-r942) · [GHSA-4x64-245j-54h4](https://osv.dev/vulnerability/GHSA-4x64-245j-54h4) · [GHSA-9j36-46c5-8qff](https://osv.dev/vulnerability/GHSA-9j36-46c5-8qff) |
| `extract-zip 2.0.1` | Разработка | [GHSA-7pqw-9j4j-h8q3](https://osv.dev/vulnerability/GHSA-7pqw-9j4j-h8q3) · [GHSA-jmr9-qjv8-65gv](https://osv.dev/vulnerability/GHSA-jmr9-qjv8-65gv) |
| `glob 10.5.0` | Разработка | [GHSA-3g3m-2fjr-6pw4](https://osv.dev/vulnerability/GHSA-3g3m-2fjr-6pw4) · [GHSA-c6wh-w8c3-cv3g](https://osv.dev/vulnerability/GHSA-c6wh-w8c3-cv3g) |
| `minimatch 10.2.6` | Разработка | [GHSA-c859-jr93-m5j4](https://osv.dev/vulnerability/GHSA-c859-jr93-m5j4) · [GHSA-g3hv-75wg-m249](https://osv.dev/vulnerability/GHSA-g3hv-75wg-m249) |
| `minimatch 9.0.9` | Разработка | [GHSA-c859-jr93-m5j4](https://osv.dev/vulnerability/GHSA-c859-jr93-m5j4) · [GHSA-g3hv-75wg-m249](https://osv.dev/vulnerability/GHSA-g3hv-75wg-m249) |
| `ws 8.22.0` | Разработка | [GHSA-37g9-w4hg-h9qr](https://osv.dev/vulnerability/GHSA-37g9-w4hg-h9qr) |

## Приоритет разбора

1. Начать с чтения внешних файлов, включая `calamine` и `zip`, и встроенной SQLite. Уточнить реальные форматы, версию движка и опции сборки, проверить доступные исправления на закрытых учебных примерах чтения и восстановления.
2. Для остальных совпадений в Windows зафиксировать, используется ли затронутая функция в поставляемой версии. Для пакетов без сопровождения определить поддерживаемую замену или срок пересмотра.
3. Обновлять тестовые и сборочные зависимости отдельно. Перепроверить сборку, установщик и WebDriver на Windows после изменения lock-файлов. Вне этого охвата остались системный WebView2, образы CI и содержимое сторонних действий GitHub.

## Уточнение по коду и сборке Windows

12 декабря 2026 года, ветка `codex/kazna-0551-stability`, рабочая копия поверх `9b751a6c`. Манифесты и оба lock-файла совпадают с исходным снимком. Повторно проверены функции пакетов через `cargo tree --locked --offline -p budget-app -e normal,build --features custom-protocol --prefix none --format '{p} {f}'` и отдельно с `-e normal`. Сверены исходники из локального кеша Cargo и связи пакетов в npm. Версии ниже закрывают перечисленные записи по полям `fixed` из выгрузок выше. Совместимость с проектом после обновления ещё не проверена. Это статический разбор, без воспроизведения уязвимостей.

### Первая очередь для Windows

| Пакет | Где важен и что проверить после обновления |
|---|---|
| `calamine` → **0.39.0 или новее** | [Импорт таблиц](../../crates/core/src/csv_import.rs) принимает XLS, XLSX, XLSM и ODS. [Банковский импорт](../../crates/core/src/bank_import.rs) и [папка автоимпорта](../../crates/core/src/auto_import.rs) принимают XLS и XLSX. По содержимому `open_workbook_auto_from_rs` пробует XLS, XLSX, XLSB и ODS. Есть путь к затронутым обработчикам. [0.38.0 исправляет чтение контейнера](https://rustsec.org/advisories/RUSTSEC-2026-0436.html), [0.39.0 охватывает также три формата](https://rustsec.org/advisories/RUSTSEC-2026-0628.html). Проверить ручной и фоновый импорт, отказ на повреждённой книге без записи операций и отдельно [восстановление штатной «Все данные.xlsx»](../../crates/core/src/vault.rs), где формат выбирается по пути. |
| `rusqlite 0.40.2` → **0.41** с `libsqlite3-sys` **≥0.39.0** | Включены `bundled`, `backup`, `functions`, `session`. В исходнике движка SQLite 3.53.2. [Рабочая база использует WAL, при восстановлении исходный файл открывается на чтение](../../crates/core/src/storage/mod.rs). [Условие предупреждения](https://rustsec.org/advisories/RUSTSEC-2026-0459.html) — открытие полученной извне базы вместе с соседним журналом WAL с другим размером страниц. [Штатная копия](../../crates/core/src/storage/backup.rs) создаётся одним файлом в режиме DELETE. Сверить в собранном приложении `sqlite_version()` ≥3.54.0, миграцию старой базы, отмену операций, проверку и восстановление копий с пересчётом остатков. |
| `serde_json` → **1.0.157 или новее** | Tauri включает `raw_value`. [Сохранённые виды](../../crates/core/src/views.rs) разбирают параметры как `Value`. При [проверке обновления](../../src-tauri/src/commands.rs) плагин 2.14.0 читает сетевой ответ `latest.json` как `Value` до проверки подписи установщика. Поэтому [ошибка разбора Value](https://rustsec.org/advisories/RUSTSEC-2026-0650.html) требует внимания. Для двух других записей в коде Kazna не найдено [преобразования Map в RawValue](https://rustsec.org/advisories/RUSTSEC-2026-0649.html) или словарей с [ключами bool](https://rustsec.org/advisories/RUSTSEC-2026-0659.html). Проверить сохранение видов, корректный и повреждённый ответы учебного канала. |

### Остальные шесть пар Windows

| Пакет | Что показал разбор | Действие |
|---|---|---|
| `zip 4.6.1` | Эту версию подключает только `tauri-plugin-updater 2.14.0`. Для Excel обе библиотеки используют **9.0.5**. Плагин вызывает `ZipArchive::extract` для подписанного ZIP. [Канал 0.55.0](publication-0.55.0.md) указывает на NSIS EXE, переносной ZIP распространяется отдельно. Из шести записей остаются условно применимы [0368](https://rustsec.org/advisories/RUSTSEC-2026-0368.html) и [0429](https://rustsec.org/advisories/RUSTSEC-2026-0429.html) про ссылки при распаковке. Функция AES отключена, `ZipStreamReader` плагин не вызывает, две записи о правах Unix к Windows не относятся. | Проверить вариант без функции `zip` у плагина с сохранением `rustls-tls` и `system-proxy`, либо взять совместимый плагин с `zip` ≥9.0.5. Текущий требует ветку 4. Повторить установку подписанного EXE через настройки и отказ при неверной подписи. |
| `tokio 1.54.0` | Включены `time` и `rt-multi-thread`. Вызова [Interval](https://rustsec.org/advisories/RUSTSEC-2026-0384.html) в Kazna не найдено. В `tower-http` такой вызов относится к отключённой функции `metrics`. | Обновить до ≥1.54.1 вместе с совместимыми исправлениями. Проверить фоновые задачи и получение курсов. |
| `url 2.5.8` | При проверке кода Kazna, Tauri и reqwest не найден вызов [Url::origin()](https://rustsec.org/advisories/RUSTSEC-2026-0592.html) для внешнего адреса. | Обновить до ≥2.5.9, проверить адреса канала и курсов. |
| `cookie 0.18.2` | Функция `private` отключена. [Предупреждение требует fork и шифрования cookie](https://rustsec.org/advisories/RUSTSEC-2026-0594.html), Windows исключена. | При плановом обновлении взять ≥0.18.3. |
| `chrono 0.4.45` | Даты бюджета, выписок и календаря, включены `clock` и `std`. [Сопровождение прекращено](https://rustsec.org/advisories/RUSTSEC-2026-0543.html). | Исправленной версии нет. Отдельно оценить `jiff` или `time` на границах суток и бюджетного месяца. |
| `ttf-parser 0.25.1` | [Генератор PDF](../../crates/core/src/pdf.rs) читает встроенный шрифт. Зависимость также есть у `lopdf`, в общем графе включены стандартные функции. [Сопровождение прекращено](https://rustsec.org/advisories/RUSTSEC-2026-0192.html). | Исправленной версии нет. Проверить возможность перехода на `skrifa` и зависимость от `lopdf`, сверить кириллицу и ширину строк в PDF. |

### Отдельное обновление инструментов npm

Все восемь пар ведут к `webdriverio 9.32.0` из [devDependencies](../../package.json). [Оконные тесты](../../e2e/app.mjs) запускают локальный драйвер и подключаются к `127.0.0.1`, на Windows включён классический WebDriver. Прямых импортов этих пакетов в `src` не найдено.

| Порядок | Цепочка от WebdriverIO и область применения | Цель по выгрузке |
|---|---|---|
| 1 | `@wdio/utils → @puppeteer/browsers → extract-zip` распаковывает загружаемые браузеры. В штатном сценарии драйвер запускается напрямую. | Для обеих записей указано только `last_affected 2.0.1`. Проверить замену через обновление родительского пакета. До этого использовать заранее подготовленный драйвер. |
| 1 | `@wdio/config → glob → foreground-child → cross-spawn` относится к запуску команд Windows. В тестах драйвер запускает `node:child_process`. | `cross-spawn` ≥7.1.1 |
| 1 | `webdriver → ws` используется для WebSocket. В штатной сессии Windows режим BiDi отключён. | `ws` ≥8.23.0 |
| 2 | `@wdio/config → glob → minimatch 9` и `archiver → readdir-glob → minimatch 10` отвечают за поиск файлов и шаблоны. | `glob` ≥14.0.6, обе ветки `minimatch` ≥11.0.8 |
| 2 | `cheerio → cheerio-select → css-what` разбирает селекторы тестов, также приходит через `css-select`. | `css-what` ≥8.1.0 |
| 2 | `@puppeteer/browsers → proxy-agent → pac-proxy-agent → get-uri → basic-ftp` обслуживает FTP. Явных FTP-загрузок в сценарии нет. | `basic-ftp` ≥6.2.4 |

Сначала проверить обновление WebdriverIO и его зависимостей. Для переходов между основными версиями сверить совместимость с Node.js в CI. После изменения lock-файлов заново сопоставить версии с OSV, повторить сборку интерфейса и оконные тесты. До повторного прогона совпадения остаются открытыми.

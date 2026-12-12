# Kazna 0.55.1 · Сопоставление зависимостей с OSV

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

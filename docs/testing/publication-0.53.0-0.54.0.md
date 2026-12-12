# Kazna 0.53.0 и 0.54.0 · проверка публикации

12 декабря 2026 года. Оба PR вошли в main последовательно. После слияния №168 базой №169 стала main. Сравнение показало те же 78 файлов изменений. Моделирование слияния и проверка итогового коммита подтвердили полное совпадение с проверенным содержимым №169. На этом содержимом прошли [307 сквозных сценариев](https://github.com/Xoma1818/p-treasury/actions/runs/48935105614), три пропущены.

После каждой публикации скачали четыре файла из GitHub Releases. Размеры и SHA-256 совпали с данными GitHub. Проверили подпись установщика и подписанные сведения о версии и имени файла, версии обоих исполняемых файлов, архитектуру x64 и маркер переносной сборки.

[Канал обновлений](https://github.com/Xoma1818/p-treasury-releases/releases/latest/download/latest.json) после каждой публикации отдавал манифест соответствующего выпуска. Обе записи Windows x64 указывали на опубликованный установщик и содержали правильную подпись. Последняя проверенная версия — 0.54.0.

## [Kazna 0.53.0](https://github.com/Xoma1818/p-treasury-releases/releases/tag/v0.53.0)

[PR №168](https://github.com/Xoma1818/p-treasury/pull/168) · [Проверки PR](https://github.com/Xoma1818/p-treasury/pull/168/checks) · [Сборка и публикация](https://github.com/Xoma1818/p-treasury/actions/runs/48942104025) · [Коммит в main](https://github.com/Xoma1818/p-treasury/commit/dc7819765b5bd546b66c099901843cb50a898f09)

Проверенная ветка `4396a6e4537a`. Тег `v0.53.0` указывает на `dc7819765b5b`. Дерево файлов `7531cad778bc` совпадает с кандидатом PR. Публичный ключ для проверки обновления совпал с ключом версии 0.52.0.

| Файл | Байт | SHA-256 |
|---|---:|---|
| [Kazna_0.53.0_x64-setup.exe](https://github.com/Xoma1818/p-treasury-releases/releases/download/v0.53.0/Kazna_0.53.0_x64-setup.exe) | 8871493 | `ac244727b71b0f9349586f0f68c7e5915824db575ed5f0a66d8d4fcc821c7892` |
| [Kazna_0.53.0_x64-setup.exe.sig](https://github.com/Xoma1818/p-treasury-releases/releases/download/v0.53.0/Kazna_0.53.0_x64-setup.exe.sig) | 436 | `f516a50a0ea0493af4ad848348b808b9ffbb7a5d1324a13b5a19ef302baf620c` |
| [Kazna_0.53.0_x64-portable.zip](https://github.com/Xoma1818/p-treasury-releases/releases/download/v0.53.0/Kazna_0.53.0_x64-portable.zip) | 12160672 | `d70c5c35e8b6ba293a5c8ae7a34d8739cccd4cf4c0fe677418becf85499dcf81` |
| [latest.json](https://github.com/Xoma1818/p-treasury-releases/releases/download/v0.53.0/latest.json) | 2916 | `643c148c0b43dad11825eced8dc2893743264f2946e8a86c968b98a6877b458c` |

## [Kazna 0.54.0](https://github.com/Xoma1818/p-treasury-releases/releases/tag/v0.54.0)

[PR №169](https://github.com/Xoma1818/p-treasury/pull/169) · [Проверки PR](https://github.com/Xoma1818/p-treasury/pull/169/checks) · [Сборка и публикация](https://github.com/Xoma1818/p-treasury/actions/runs/48944624221) · [Коммит в main](https://github.com/Xoma1818/p-treasury/commit/c1a377c5d261f1f32f83be85b253f60306cb5fa1)

Проверенная ветка `ac60c1d41394`. Тег `v0.54.0` указывает на `c1a377c5d261`. Дерево файлов `0803a6c39694` совпадает с кандидатом PR. Публичный ключ для проверки обновления совпал с ключом версии 0.53.0.

| Файл | Байт | SHA-256 |
|---|---:|---|
| [Kazna_0.54.0_x64-setup.exe](https://github.com/Xoma1818/p-treasury-releases/releases/download/v0.54.0/Kazna_0.54.0_x64-setup.exe) | 8990337 | `6b198e989682dc4735be9f7dc5c541c0ec679c9eac972e5b80d34a9da6adb039` |
| [Kazna_0.54.0_x64-setup.exe.sig](https://github.com/Xoma1818/p-treasury-releases/releases/download/v0.54.0/Kazna_0.54.0_x64-setup.exe.sig) | 436 | `71cb2490d48afcd51246c245e37a5bac0c5a95ec10e79a6f12d03f732d7ad204` |
| [Kazna_0.54.0_x64-portable.zip](https://github.com/Xoma1818/p-treasury-releases/releases/download/v0.54.0/Kazna_0.54.0_x64-portable.zip) | 12331932 | `c7aeabffd3abcbd608a6e7eaf9c1943ac7e93194ae829453ddc913ca7ed3ed9c` |
| [latest.json](https://github.com/Xoma1818/p-treasury-releases/releases/download/v0.54.0/latest.json) | 3256 | `436f785f6fc3ff46f910fa5816a309c2d1c046550d6119d9e1ff0296080157ac` |

## Границы проверки

Установщики не запускали. Обновление через настройки Kazna в Windows и сохранность бюджета после установки в этот прогон не входили. Проверки функций на учебных данных описаны отдельно в отчётах [0.53.0](statement-reconciliation-0.53.0.md) и [0.54.0](roadmap-0.54.0.md).

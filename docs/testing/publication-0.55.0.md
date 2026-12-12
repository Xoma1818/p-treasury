# Kazna 0.55.0 · проверка публикации

[Выпуск 0.55.0](https://github.com/Xoma1818/p-treasury-releases/releases/tag/v0.55.0) опубликован 12 декабря 2026 года в 21:02 по Москве. [GitHub Actions](https://github.com/Xoma1818/p-treasury/actions/runs/49005476416) завершил проверку кода, сборку Windows, публикацию и создание тега. В 21:04 по Москве проверили опубликованные файлы и [действующий канал обновлений](https://github.com/Xoma1818/p-treasury-releases/releases/latest/download/latest.json).

## Исходники

- [PR №170](https://github.com/Xoma1818/p-treasury/pull/170) слит в [main](https://github.com/Xoma1818/p-treasury/commit/1299090cf27b883da65cf7384002cf695a329fbe). Тег [v0.55.0](https://github.com/Xoma1818/p-treasury/tree/v0.55.0) указывает на `1299090cf27b883da65cf7384002cf695a329fbe`.
- Дерево файлов `f2f2034273cd97408a3edd127f0a72dc91a1b56f` совпадает у коммита слияния и проверенного `ac1d99326ac8088a8928d29f9ddd42764321e3f4`. Версии в конфигурациях и заголовок CHANGELOG совпали. Описание обновления вошло в выпуск.
- Версия 0.54.0 с коммита `c1a377c5d261f1f32f83be85b253f60306cb5fa1` использует тот же публичный ключ обновлений и идентификатор приложения. Проверку подписи сначала подтвердили на установщике 0.54.0.

## Опубликованные файлы

Публичный выпуск отмечен как последний стабильный. Файлы скачаны по опубликованным ссылкам. У каждого размер и SHA-256 совпадают с данными GitHub.

| Файл | Байт | SHA-256 |
|---|---:|---|
| [Kazna_0.55.0_x64-setup.exe](https://github.com/Xoma1818/p-treasury-releases/releases/download/v0.55.0/Kazna_0.55.0_x64-setup.exe) | 9084337 | `96d2996b3993d7f2231a420fcced4b1adbb7f7e8784e3f6a9ede73e9e8c5065b` |
| [Kazna_0.55.0_x64-setup.exe.sig](https://github.com/Xoma1818/p-treasury-releases/releases/download/v0.55.0/Kazna_0.55.0_x64-setup.exe.sig) | 436 | `2b3d1f9dc663201ddcc901a1cb443204f5294f7c51cae540709d41f06b3b8ae8` |
| [Kazna_0.55.0_x64-portable.zip](https://github.com/Xoma1818/p-treasury-releases/releases/download/v0.55.0/Kazna_0.55.0_x64-portable.zip) | 12471385 | `cbb36aa4e6b358910d6d7f3337a8af78a72745a74ac53f4f2abafd100bca80eb` |
| [latest.json](https://github.com/Xoma1818/p-treasury-releases/releases/download/v0.55.0/latest.json) | 2967 | `57d8b9e244dff8e57f2f96e7e68112061445f6b29de2ccd7c84b8aa795fc7738` |

Подпись установщика Ed25519 проверена по ключу обновления 0.54.0. В подписанных метаданных совпали версия и имя файла. В обеих записях канала `windows-x86_64` и `windows-x86_64-nsis` указаны проверенный установщик и его подпись. Файл по постоянному адресу совпал с `latest.json` этого выпуска побайтово.

Версии установщика и переносного EXE — 0.55.0. В архиве проверены структура, архитектура x64 и пустой маркер `portable`. SHA-256 извлечённого `Kazna.exe` — `c3939251287d6387eb8dc42f351c1c22a7295c974f6a2a7be81a4cc5d217301c`.

**Границы проверки.** Файлы проверены без запуска установщика. Обновление установленной 0.54.0 через настройки, автоматический перезапуск, сохранность пользовательского профиля и ручные действия в опубликованной сборке предстоит проверить отдельно. [План приёмки](review-plan-0.55.0.md) · [Результаты до слияния](money-0.55.0.md).

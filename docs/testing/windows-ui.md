# Интерфейс и анимации Kazna на Windows 11 x64

Для каждого изменения программы проверяем коммит ветки PR. Linux выполняет тесты ядра, расчётов, миграций, проверку типов и сборку. Проверки совместимости установщика на Windows Server и Windows 11 ARM64 остаются дополнительными.

## Где увидеть результат

- Когда в репозитории есть одноразовая машина с метками `self-hosted`, `Windows`, `X64` и `kazna-win11-x64`, администратор может включить переменную Actions `KAZNA_WIN11_X64=true`. Внутренние PR автоматически запускают [проверку окна](../../.github/workflows/windows-e2e.yml). Машине нужны интерактивный рабочий стол, WebView2, совпадающий EdgeDriver в PATH, PowerShell 7.3+, Git Bash, Python 3 и инструменты сборки Rust для Windows. Личный компьютер для этой роли не используется.
- Без выделенной машины [задание запроса](../../.github/workflows/e2e.yml) ставит отдельный статус **Kazna / Windows 11 x64** в ожидание. Успех самого запроса говорит только о регистрации. Результат появляется после локального прогона для того же SHA. Для внешнего PR сначала проверяют исходники и переносят изменения в доверенную ветку.
- В [проверках PR №172](https://github.com/Xoma1818/p-treasury/pull/172/checks) видны статусы и отдельные задания. Пока у текущего коммита нет успешной проверки окна, проверка интерфейса не завершена.

## Локальный прогон

Один оператор работает с одним учебным окном. Нужна чистая копия проверенного коммита, Windows 11 x64, Node 22 x64 или новее и инструменты из списка выше. Закройте другие тестовые окна. Не используйте рабочий бюджет или его резервные копии. Для старой версии выберите отдельный пустой каталог `old` вне рабочего дерева. При любом ненулевом коде остановите прогон.

```powershell
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$sha = git rev-parse HEAD
git diff --exit-code HEAD --
./scripts/check-windows-ui.ps1 -CheckPlatform
npm ci
npm run build
cargo build -p budget-app --features custom-protocol --locked

# Версия 0.16.0 со схемой 9, адаптер изменяет только создание окна WebView2.
$old = Join-Path ([IO.Directory]::CreateTempSubdirectory('kazna-v016-').FullName) old
git archive --format=zip -o "$old.zip" 98ddf2d4fb81e045a149af10d8dace195b2e81aa
Expand-Archive -LiteralPath "$old.zip" -DestinationPath $old
node scripts/prepare-old-windows-e2e.mjs $old
Push-Location $old
try {
    npm ci
    npx vite build
    cargo build --target-dir target -p budget-app --features custom-protocol --locked
} finally { Pop-Location }
$env:PTREASURY_OLD_BIN = "$old\target\debug\budget-app.exe"
npm run check:e2e
```

Набор `pr` проверяет весь Vitest, размер окна, анимации, операции и переход со старой базы. Оконные тесты проходят по очереди. Набор `full` дополнительно включает большую базу и замер анимаций. Для него или отдельного `volume` подготовьте свежую выпускную сборку и вымышленную базу.

```powershell
cargo build --release -p budget-app --features custom-protocol --locked
$env:PTREASURY_VOLUME_DIR = [IO.Directory]::CreateTempSubdirectory('kazna-volume-').FullName
cargo test --release -p budget-core --test volume --locked -- --ignored --nocapture
npm run check:e2e -- -Suite full
```

## Отметка результата

Сверьте SHA из строки `OK` с исходным `$sha` и текущей вершиной PR. Проверьте код возврата, отсутствие неожиданных пропусков и сохраните SHA-256 сборок. При изменении исходников повторите сборку и проверки. В отдельной доверенной сессии с правом записи статусов опубликуйте результат через GitHub Commit Status API (`POST /repos/Xoma1818/p-treasury/statuses/{sha}`). Контекст — `Kazna / Windows 11 x64`. Для полного успешного прогона PR используйте `success`, для упавших тестов — `failure`, при срыве запуска — `error`. Одного замера скорости для успеха недостаточно. Укажите краткие счётчики и ссылку на отчёт без личных данных. Не передавайте ключи процессам тестов и не публикуйте локальные журналы целиком.

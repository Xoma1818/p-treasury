# Проверка настоящих NSIS-установщиков в отдельном одноразовом профиле GitHub.
param(
    [Parameter(Mandatory)][ValidateSet('clean','upgrade','inapp')][string]$Mode,
    [Parameter(Mandatory)][string]$CandidateInstaller,
    [Parameter(Mandatory)][string]$EvidenceDirectory,
    [string]$OldInstaller,
    [Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$CandidateVersion,
    [Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$OldVersion
)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or !$IsWindows) {
    throw 'Для сценария требуется одноразовая виртуальная машина Windows от GitHub.'
}
$dataDir = Join-Path $env:APPDATA 'app.kazna.desktop'
$runnerTemp = (Resolve-Path -LiteralPath $env:RUNNER_TEMP).Path.TrimEnd('\')
$evidence = [IO.Path]::GetFullPath($EvidenceDirectory)
if (!$evidence.StartsWith($runnerTemp + '\', [StringComparison]::OrdinalIgnoreCase)) {
    throw 'Результаты проверки должны находиться в RUNNER_TEMP.'
}
$scratch = Join-Path $runnerTemp ('kazna-installer-' + [guid]::NewGuid().ToString('N'))
$repo = Split-Path $PSScriptRoot -Parent

if ((Get-Content (Join-Path $repo 'package.json') -Raw | ConvertFrom-Json).version -ne $CandidateVersion) {
    throw 'Версия кандидата отличается от package.json.'
}
# Разрешённые пары, номера схем и проверенные исходные установщики.
switch ("$OldVersion-$CandidateVersion") {
    '0.64.0-0.65.0' {
        $sourceHash = '6e7c1b853c39b36f1cf6eadac06b37331404e7cc493f71258859c7875bbd3c91'
        $oldSchema = 48
        $newSchema = 48
    }
    { $_ -in '0.63.0-0.64.0','0.63.0-0.65.0' } {
        $sourceHash = '0e4157ef62861afd046dbab611d2c848a34b14c1014f019286114c826a706e9e'
        $oldSchema = 46
        $newSchema = 48
    }
    '0.42.1-0.42.8' {
        $sourceHash = 'e546c60af79e121677d10536aec1f7ca371a3bb5d8bf956f233c97cccf7d62bf'
        $oldSchema = 31
        $newSchema = 32
    }
    { $_ -in '0.54.0-0.55.0','0.54.0-0.55.1' } {
        $sourceHash = '6b198e989682dc4735be9f7dc5c541c0ec679c9eac972e5b80d34a9da6adb039'
        $oldSchema = 43
        $newSchema = 44
    }
    { $_ -in '0.55.0-0.55.1','0.55.0-0.56.0','0.55.0-0.57.0','0.55.0-0.58.0','0.55.0-0.62.0','0.55.0-0.64.0','0.55.0-0.65.0' } {
        $sourceHash = '96d2996b3993d7f2231a420fcced4b1adbb7f7e8784e3f6a9ede73e9e8c5065b'
        $oldSchema = 44
        $newSchema = switch ($CandidateVersion) {
            '0.55.1' { 44 }
            '0.62.0' { 46 }
            { $_ -in '0.64.0','0.65.0' } { 48 }
            default { 45 }
        }
    }
    { $_ -in '0.58.0-0.62.0','0.58.0-0.64.0','0.58.0-0.65.0' } {
        $sourceHash = 'aec16a2eed328a21a967be09b67118489aba868c6a3cd3a47be4606ddb504855'
        $oldSchema = 45
        $newSchema = if ($CandidateVersion -in '0.64.0','0.65.0') { 48 } else { 46 }
    }
    { $_ -in '0.57.0-0.58.0','0.57.0-0.62.0','0.57.0-0.64.0','0.57.0-0.65.0' } {
        $sourceHash = '5eceeb7fcc03bb1393fa37983398d8ea224f7171130e611cf458d41ccbf3f251'
        $oldSchema = 45
        $newSchema = if ($CandidateVersion -in '0.64.0','0.65.0') { 48 } elseif ($CandidateVersion -eq '0.62.0') { 46 } else { 45 }
    }
    default { throw "Для перехода $OldVersion → $CandidateVersion нет проверенного сценария." }
}

function Get-Registration([string]$name) {
    foreach ($view in [Microsoft.Win32.RegistryView]::Registry64, [Microsoft.Win32.RegistryView]::Registry32) {
        $root = [Microsoft.Win32.RegistryKey]::OpenBaseKey([Microsoft.Win32.RegistryHive]::CurrentUser, $view)
        try {
            $key = $root.OpenSubKey("Software\Microsoft\Windows\CurrentVersion\Uninstall\$name")
            if ($null -ne $key) {
                try {
                    return [pscustomobject]@{
                        Version = [string]$key.GetValue('DisplayVersion')
                        Folder = ([string]$key.GetValue('InstallLocation')).Trim('"')
                    }
                } finally { $key.Dispose() }
            }
        } finally { $root.Dispose() }
    }
}

function Install-Kazna([string]$setup, [string]$version) {
    $file = (Resolve-Path -LiteralPath $setup).Path
    $installer = Start-Process -FilePath $file -ArgumentList '/S' -WindowStyle Hidden -PassThru -Wait
    if ($installer.ExitCode -ne 0) { throw "Установщик $version завершился с кодом $($installer.ExitCode)." }
    $registration = Get-Registration 'Kazna'
    if ($null -eq $registration -or $registration.Version -ne $version -or !$registration.Folder) {
        throw "После установки версия $version не зарегистрирована для текущего пользователя."
    }
    $installed = (Get-Item -LiteralPath (Join-Path $registration.Folder 'Kazna.exe') -ErrorAction Stop).FullName
    return $installed
}

function Read-Window([string]$phase, [string]$exe) {
    $resultPath = Join-Path $scratch "$phase.json"
    $version = if ($phase -eq 'seed-old') { $OldVersion } else { $CandidateVersion }
    $schema = if ($phase -eq 'seed-old') { $oldSchema } else { $newSchema }
    $folder = if ($schema -ge 39) { Join-Path (Split-Path $exe -Parent) 'saves' } else { $dataDir }
    & node (Join-Path $repo 'e2e/installed-candidate.mjs') $phase $exe $scratch $resultPath $version $schema $oldSchema | Out-Host
    if ($LASTEXITCODE) { throw "Оконный сценарий $phase завершился с ошибкой." }
    $result = Get-Content -LiteralPath $resultPath -Encoding utf8 -Raw | ConvertFrom-Json
    if (!$result.dbPath -or [IO.Path]::GetFullPath($result.dbPath) -ne (Join-Path $folder 'budget.db')) {
        throw 'Установленная программа открыла другую базу.'
    }
    if (Get-Process -Name Kazna -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe }) {
        throw 'Проверяемое приложение осталось открытым.'
    }
    return $result
}

if ((Test-Path -LiteralPath $dataDir) -or (Get-Registration 'Kazna') -or (Get-Registration 'P-Treasury')) {
    throw 'В профиле уже есть данные или установленное приложение. Нужна чистая машина.'
}
foreach ($variable in 'PTREASURY_DATA_DIR','PTREASURY_DB','PTREASURY_BIN','PTREASURY_UPDATE_URL','PTREASURY_VAULT_DIR') {
    if ([Environment]::GetEnvironmentVariable($variable)) { throw "Для штатного запуска сбросьте $variable." }
}
if ($Mode -ne 'clean' -and (!$OldInstaller -or (Get-FileHash -LiteralPath $OldInstaller).Hash -ne $sourceHash)) {
    throw "Нужен официальный установщик Kazna $OldVersion с ожидаемой контрольной суммой."
}
if ($Mode -eq 'inapp' -and ($newSchema -notin 45,46,47,48 -or
    !(Test-Path -LiteralPath "$CandidateInstaller.sig" -PathType Leaf))) {
    throw "Для проверки в настройках нужен поддерживаемый переход и подписанный установщик $CandidateVersion."
}
[void][IO.Directory]::CreateDirectory($scratch)
[void][IO.Directory]::CreateDirectory($evidence)
$env:KAZNA_INSTALLER_QA = '1'
$report = [ordered]@{
    mode = $Mode
    windowsBuild = [Environment]::OSVersion.Version.ToString()
    osArchitecture = [Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
    installerSHA256 = (Get-FileHash -LiteralPath $CandidateInstaller).Hash
}
if ($Mode -ne 'clean') {
    $oldExe = Install-Kazna $OldInstaller $OldVersion
    $old = Read-Window 'seed-old' $oldExe
    $baseline = Join-Path $scratch 'before.db'
    # SQLite backup учитывает оставшийся WAL и создаёт самостоятельный снимок.
    & python -c 'import pathlib,sqlite3,sys; s=sqlite3.connect(pathlib.Path(sys.argv[1]).as_uri()+"?mode=ro",uri=True); d=sqlite3.connect(sys.argv[2]); s.backup(d); d.close(); s.close()' $old.dbPath $baseline
    if ($LASTEXITCODE) { throw 'Не удалось зафиксировать исходную базу.' }
    $report.oldVersion = $old.version
}
if ($Mode -eq 'inapp') {
    . (Join-Path $PSScriptRoot 'windows-update-settings.ps1')
    $exe = $oldExe
    $report.update = Invoke-KaznaSettingsUpdate -Exe $exe -Installer $CandidateInstaller -Scratch $scratch -Evidence $evidence -SourceVersion $OldVersion -SourceSchema $oldSchema -TargetSchema $newSchema
    $updated = Get-Registration 'Kazna'
    if (!$updated -or $updated.Version -ne $CandidateVersion -or (Join-Path $updated.Folder 'Kazna.exe') -ne $exe) {
        throw 'Регистрация программы после обновления не соответствует версии или пути.'
    }
} else {
    $exe = Install-Kazna $CandidateInstaller $CandidateVersion
}
if ($Mode -eq 'clean') {
    $current = Read-Window 'verify-clean' $exe
} else {
    if ($exe -ne $oldExe) { throw 'Обновление установилось в другую папку.' }
    $migration = @()
    if ($Mode -eq 'inapp') {
        # При смене схемы миграция уже прошла в окне после автоперезапуска.
        $system = Join-Path (Split-Path $exe -Parent) 'backups/system'
        $saved = @(Get-ChildItem -LiteralPath $system -Filter "before-update-v$oldSchema-*.db" -File)
        $appBackup = @(Get-ChildItem -LiteralPath $system -Filter 'before-app-update-*.db' -File)
        # 0.55.0 копирует до загрузки, 0.57.0 только после успешной проверки подписи.
        $expectedBackups = switch ($OldVersion) {
            '0.55.0' { 3 }
            '0.57.0' { 1 }
            '0.58.0' { 1 }
            '0.63.0' { 1 }
            '0.64.0' { 1 }
            default { throw "Неизвестный порядок копирования для $OldVersion." }
        }
        if ($saved.Count -ne [int]($oldSchema -lt $newSchema) -or $appBackup.Count -ne $expectedBackups) {
            throw "Получено $($saved.Count) предмиграционных копий и $($appBackup.Count) страховочных. Для $OldVersion ожидалось $expectedBackups страховочных."
        }
        if ($saved.Count) { $migration = @($saved[0].FullName) }
        $report.update.migrationBackups = $saved.Count
        $report.update.installBackups = $appBackup.Count
        $current = Read-Window 'verify-restarted' $exe
        Copy-Item -LiteralPath (Join-Path $scratch 'after-settings.png') -Destination $evidence
    } else {
        $current = Read-Window 'verify-upgrade' $exe
        if ($oldSchema -lt $newSchema) {
            if (!$current.preMigrationBackup) { throw 'Программа не сообщила путь предмиграционной копии.' }
            $migration += $current.preMigrationBackup
        }
    }
    # В журнале Actions вывод Python перенаправлен; системная кодировка Windows может быть cp1252.
    $env:PYTHONIOENCODING = 'utf-8'
    $checks = if ($Mode -eq 'inapp') { $appBackup } else { 'nsis' }
    foreach ($check in $checks) {
        $argsBackup = @()
        if ($Mode -eq 'inapp') { $argsBackup = @('--preinstall', $check.FullName) }
        & python (Join-Path $PSScriptRoot 'compare-installed-upgrade.py') $baseline $current.dbPath @migration @argsBackup --schemas $oldSchema $newSchema
        if ($LASTEXITCODE) { throw 'Сверка данных после обновления не прошла.' }
    }
    $report.preserved = $true
    $report.oldSchema = $oldSchema
}
$report.schema = $current.schemaVersion
$report.balance = $current.accountBalanceMinor
$report.transactions = $current.transactionCount
$report.version = $current.version
$report.installedSHA256 = (Get-FileHash -LiteralPath $exe).Hash
$report | ConvertTo-Json | Set-Content -Encoding utf8 -LiteralPath (Join-Path $evidence "$Mode.json")
# База, профиль WebView2 и установленное приложение удаляются вместе с одноразовой машиной.

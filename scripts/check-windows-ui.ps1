# Один оператор, одна сессия WebView2. Запускать в PowerShell 7 из чистой копии проверяемой ветки.
[CmdletBinding()]
param(
    [ValidateSet('pr', 'full', 'volume')][string]$Suite = 'pr',
    [switch]$CheckPlatform
)
$ErrorActionPreference = 'Stop'
if (!$IsWindows) { throw 'Для оконных проверок нужна Windows 11 x64.' }
$os = Get-CimInstance Win32_OperatingSystem
$arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture
if ($os.ProductType -ne 1 -or [int]$os.BuildNumber -lt 22000 -or $arch -ne 'X64') {
    throw "Нужна Windows 11 x64. Обнаружена $($os.Caption), $($os.BuildNumber), $arch."
}
Write-Host "$($os.Caption) $($os.BuildNumber) $arch"
if ($CheckPlatform) { return }

function Invoke-CheckedNode {
    & node @args
    if ($LASTEXITCODE -ne 0) { throw "Команда node $($args[0]) завершилась с кодом $LASTEXITCODE." }
}

function Get-TestRevision {
    $revision = git rev-parse --verify HEAD
    if ($LASTEXITCODE -ne 0) { throw 'Не удалось определить коммит.' }
    git diff --quiet HEAD --
    if ($LASTEXITCODE -ne 0) { throw 'Отслеживаемые файлы изменены.' }
    return $revision
}

Set-Location (Join-Path $PSScriptRoot '..')
$revision = Get-TestRevision
Write-Host "Kazna $revision ($Suite)"
if ((& node -p 'process.arch') -ne 'x64') { throw 'Нужен Node.js x64.' }
if (Get-Process -Name 'budget-app','Kazna','msedgedriver' -ErrorAction SilentlyContinue) {
    throw 'Уже запущено другое окно Kazna или EdgeDriver. Не начинаем вторую проверку.'
}
& msedgedriver --version
if ($LASTEXITCODE -ne 0) { throw 'Не удалось запустить EdgeDriver.' }
$env:TEMP = $env:TMP = [IO.Directory]::CreateTempSubdirectory('kazna-check-').FullName
$env:KAZNA_E2E_PROBE_DIR = [IO.Directory]::CreateTempSubdirectory('probe-').FullName
$target = $env:CARGO_TARGET_DIR ?? "$PWD\target"
$env:PTREASURY_BIN = "$target\debug\budget-app.exe"
$env:PTREASURY_OLD_BIN ??= "$PWD\old\target\debug\budget-app.exe"
$env:PTREASURY_VOLUME_BIN = "$target\release\budget-app.exe"
$env:PTREASURY_REQUIRE_OLD = if ($Suite -eq 'volume') { '0' } else { '1' }
$env:PTREASURY_REQUIRE_VOLUME = if ($Suite -eq 'pr') { '0' } else { '1' }

$binaries = @()
if ($Suite -ne 'volume') {
    $binaries += $env:PTREASURY_BIN, $env:PTREASURY_OLD_BIN
}
if ($Suite -ne 'pr') { $binaries += $env:PTREASURY_VOLUME_BIN }
$hashes = (Get-FileHash -LiteralPath $binaries).Hash
if ($Suite -eq 'volume') {
    Invoke-CheckedNode --test e2e/volume.test.mjs
} else {
    Invoke-CheckedNode node_modules/vitest/vitest.mjs run
    & "$PSScriptRoot/windows-webview-layout.ps1" -AppPath $env:PTREASURY_BIN
    $tests = Get-ChildItem -File e2e/*.test.mjs |
        Where-Object { $Suite -eq 'full' -or $_.Name -ne 'volume.test.mjs' } |
        Sort-Object Name
    if (!$tests -or $tests.Name -notcontains 'upgrade.test.mjs' -or !($tests.Name -like 'motion*.test.mjs')) {
        throw 'Не найдены обязательные сценарии обновления и анимаций.'
    }
    Invoke-CheckedNode --test --test-reporter=tap --test-concurrency=1 @($tests.FullName)
}
if ($Suite -eq 'full') {
    $env:PTREASURY_BIN = $env:PTREASURY_VOLUME_BIN
    Invoke-CheckedNode e2e/measure-motion-lifetime.mjs
}
if ((Get-TestRevision) -ne $revision -or (Compare-Object @($hashes) @((Get-FileHash -LiteralPath $binaries).Hash))) {
    throw 'Во время прогона изменились исходники или приложение.'
}
Write-Host "OK $revision ($Suite) SHA256 $hashes"

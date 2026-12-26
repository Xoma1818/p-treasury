# Одноразовая Windows 11 GitHub. Никаких изменений публичного канала и ключа подписи приложения.
using namespace System.Security.Cryptography
using namespace System.Security.Cryptography.X509Certificates

function Invoke-KaznaSettingsUpdate {
    param([string]$Exe, [string]$Installer, [string]$Scratch, [string]$Evidence,
          [Parameter(Mandatory)][ValidateSet('0.55.0','0.57.0','0.58.0','0.63.0','0.64.0')][string]$SourceVersion,
          [Parameter(Mandatory)][ValidateSet('44','45','46','48')][int]$SourceSchema,
          [ValidateSet('45','46','47','48')][int]$TargetSchema = 45)
    $ErrorActionPreference = 'Stop'
    if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
        $env:RUNNER_ARCH -ne 'ARM64' -or !$IsWindows -or $env:KAZNA_INSTALLER_QA -ne '1' -or
        $env:GITHUB_REPOSITORY -ne 'Xoma1818/p-treasury' -or
        (Get-CimInstance Win32_OperatingSystem).Caption -notmatch 'Windows 11') {
        throw 'Для проверки обновления нужна одноразовая Windows 11 ARM64 проекта.'
    }
    # Приложение требует HTTPS и проверяет цепочку через Windows.
    # Доверие только конкретному серверному сертификату без прав CA. Ключ остаётся
    # в памяти, передаётся локальному серверу через stdin, не попадает в команду или артефакты.
    $rsa = [RSA]::Create(2048)
    $store = [X509Store]::new([StoreName]::Root, [StoreLocation]::LocalMachine)
    $now = [DateTimeOffset]::UtcNow
    try {
        $request = [CertificateRequest]::new('CN=127.0.0.1', $rsa, [HashAlgorithmName]::SHA256, [RSASignaturePadding]::Pkcs1)
        $san = [SubjectAlternativeNameBuilder]::new()
        $san.AddIpAddress([Net.IPAddress]::Loopback)
        $request.CertificateExtensions.Add($san.Build())
        $request.CertificateExtensions.Add([X509BasicConstraintsExtension]::new($false,$false,0,$true))
        $usages = [OidCollection]::new()
        [void]$usages.Add([Oid]::new('1.3.6.1.5.5.7.3.1'))
        $request.CertificateExtensions.Add([X509EnhancedKeyUsageExtension]::new($usages,$true))
        $certificate = $request.CreateSelfSigned($now.AddMinutes(-1),$now.AddMinutes(9))
        $public = [X509Certificate2]::new($certificate.RawData)
        $store.Open([OpenFlags]::ReadWrite)
        $store.Add($public)
        try {
            $test = Join-Path (Split-Path $PSScriptRoot -Parent) 'e2e/update-settings.mjs'
            @{ cert = $public.ExportCertificatePem(); key = $rsa.ExportPkcs8PrivateKeyPem() } |
                ConvertTo-Json -Compress | & node $test $Exe $Installer $Scratch $Evidence $SourceVersion | Out-Host
            if ($LASTEXITCODE) { throw 'Не удалось установить обновление через настройки.' }
        } finally {
            $store.Remove($public)
        }
    } finally {
        $store.Dispose()
        if ($public) { $public.Dispose() }
        if ($certificate) { $certificate.Dispose() }
        $rsa.Dispose()
    }

    $result = Get-Content -LiteralPath (Join-Path $Evidence 'settings-update.json') -Raw | ConvertFrom-Json
    $deadline = [DateTime]::UtcNow.AddSeconds(90)
    $restarted = $null
    do {
        $running = @(Get-Process -Name Kazna -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $Exe })
        if ($running.Count -eq 1 -and $running[0].Id -ne $result.oldPid -and
            $running[0].MainWindowTitle -eq 'Kazna' -and $running[0].Responding -and
            $running[0].WaitForInputIdle(1000)) {
            $restarted = $running[0]
            break
        }
        Start-Sleep -Milliseconds 500
    } while ([DateTime]::UtcNow -lt $deadline)
    if (!$restarted) {
        throw 'Новая версия не открыла окно автоматически.'
    }
    $unpacked = Join-Path $Scratch 'nsis'
    & 7z.exe e -y "-o$unpacked" $Installer Kazna.exe | Out-Host
    if ($LASTEXITCODE -or (Get-FileHash -LiteralPath $Exe).Hash -ne (Get-FileHash -LiteralPath (Join-Path $unpacked 'Kazna.exe')).Hash) {
        throw 'Программа после перезапуска отличается от файла в подписанном NSIS.'
    }
    # Первый HWND может появиться ещё до готовности приложения. Проверяем базу
    # именно в автоматически запущенной версии, до закрытия и нового WebDriver.
    $appFolder = Split-Path $Exe -Parent
    $liveDb = Join-Path $appFolder 'saves/budget.db'
    $snapshot = Join-Path $Scratch 'restarted.db'
    $copy = @'
from pathlib import Path
import sqlite3, sys
with sqlite3.connect(Path(sys.argv[1]).as_uri() + '?mode=ro', uri=True) as src:
    if src.execute('PRAGMA user_version').fetchone() != (int(sys.argv[3]),):
        sys.exit('Unexpected schema after restart')
    if src.execute("SELECT value FROM settings WHERE key='close_to_tray'").fetchone() != ('0',):
        sys.exit('Expected exit on close for the test window')
    with sqlite3.connect(sys.argv[2]) as dst:
        src.backup(dst)
'@
    & python -c $copy $liveDb $snapshot $TargetSchema
    if ($LASTEXITCODE) { throw 'Не удалось прочитать бюджет перезапущенного приложения.' }
    $saved = @(Get-ChildItem -LiteralPath (Join-Path $appFolder 'backups/system') -Filter "before-update-v$SourceSchema-*.db" -File)
    if ($saved.Count -ne [int]($SourceSchema -lt $TargetSchema)) { throw "Неожиданное число копий перед миграцией для схемы $SourceSchema." }
    $migration = @()
    if ($saved.Count) { $migration = @($saved[0].FullName) }
    $env:PYTHONIOENCODING = 'utf-8'
    & python (Join-Path $PSScriptRoot 'compare-installed-upgrade.py') (Join-Path $Scratch 'before.db') $snapshot @migration --schemas $SourceSchema $TargetSchema | Out-Host
    if ($LASTEXITCODE) { throw 'Данные сразу после автоматического перезапуска не совпали.' }
    $restarted.Refresh()
    if ($restarted.HasExited -or $restarted.MainWindowTitle -ne 'Kazna' -or !$restarted.Responding) {
        throw 'Главное окно недоступно после проверки базы.'
    }
    if (!$restarted.CloseMainWindow()) { throw 'Не удалось отправить запрос штатного закрытия.' }
    if (!$restarted.WaitForExit(30000)) {
        $restarted.Refresh()
        throw "Обновлённое окно не закрылось за 30 с. Видимо: $($restarted.MainWindowHandle -ne 0), отвечает: $($restarted.Responding)."
    }
    return @{ automaticRestart = $true; oldPid = $result.oldPid; newPid = $restarted.Id; payloadVerified = $true; liveDatabaseChecked = $true }
}

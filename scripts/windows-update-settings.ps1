# Одноразовая Windows 11 GitHub. Никаких изменений публичного канала и ключа подписи приложения.
using namespace System.Security.Cryptography
using namespace System.Security.Cryptography.X509Certificates

function Invoke-KaznaSettingsUpdate {
    param([string]$Exe, [string]$Installer, [string]$Scratch, [string]$Evidence)
    $ErrorActionPreference = 'Stop'
    if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
        $env:RUNNER_ARCH -ne 'ARM64' -or !$IsWindows -or $env:KAZNA_INSTALLER_QA -ne '1' -or
        $env:GITHUB_REPOSITORY -ne 'Xoma1818/p-treasury' -or
        (Get-CimInstance Win32_OperatingSystem).Caption -notmatch 'Windows 11') {
        throw 'Для проверки обновления нужна одноразовая Windows 11 ARM64 проекта.'
    }
    # Приложение 0.55.0 требует HTTPS и проверяет цепочку через Windows.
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
                ConvertTo-Json -Compress | & node $test $Exe $Installer $Scratch $Evidence | Out-Host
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
    do {
        $running = @(Get-Process -Name Kazna -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $Exe })
        if ($running.Count -eq 1 -and $running[0].Id -ne $result.oldPid -and $running[0].MainWindowHandle -ne 0) { break }
        Start-Sleep -Milliseconds 500
    } while ([DateTime]::UtcNow -lt $deadline)
    if ($running.Count -ne 1 -or $running[0].Id -eq $result.oldPid -or $running[0].MainWindowHandle -eq 0) {
        throw 'Новая версия не открыла окно автоматически.'
    }
    $restarted = $running[0]
    $unpacked = Join-Path $Scratch 'nsis'
    & 7z.exe e -y "-o$unpacked" $Installer Kazna.exe | Out-Host
    if ($LASTEXITCODE -or (Get-FileHash -LiteralPath $Exe).Hash -ne (Get-FileHash -LiteralPath (Join-Path $unpacked 'Kazna.exe')).Hash) {
        throw 'Программа после перезапуска отличается от файла в подписанном NSIS.'
    }
    # Только окно от автообновления. Второй экземпляр откроется после завершения этого процесса.
    if (!$restarted.CloseMainWindow() -or !$restarted.WaitForExit(30000)) {
        throw 'Обновлённое окно не закрылось штатно.'
    }
    return @{ automaticRestart = $true; oldPid = $result.oldPid; newPid = $restarted.Id; payloadVerified = $true }
}

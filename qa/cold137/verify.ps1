$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_ARCH -ne 'X64') { throw 'Requires hosted Windows x64.' }
$os = Get-CimInstance Win32_OperatingSystem
if ($os.Caption -notmatch 'Windows Server 2025' -or $os.ProductType -ne 3) { throw "Unexpected OS: $($os.Caption)" }
$root = New-Item -ItemType Directory -Path (Join-Path $env:RUNNER_TEMP 'kazna-cold-0500')
$proof = New-Item -ItemType Directory -Path (Join-Path $root 'proof')
$archive = Join-Path $root 'Kazna_0.50.0_x64-portable.zip'
$uri = 'https://github.com/Xoma1818/p-treasury-releases/releases/download/v0.50.0/Kazna_0.50.0_x64-portable.zip'
curl.exe --fail --silent --show-error --location --retry 3 --output $archive $uri
if ($LASTEXITCODE -ne 0) { throw 'Release download failed.' }
$zipHash = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash
if ($zipHash -ne 'b69daa13ffff4780d657182dfa195118c9e4f9cd8cec0aa95c4c3bda75eafe02') { throw 'Release ZIP SHA-256 mismatch.' }
Expand-Archive -LiteralPath $archive -DestinationPath $root
$bin = Join-Path $root 'Kazna_0.50.0_portable/Kazna.exe'
if (!(Test-Path -LiteralPath (Join-Path (Split-Path $bin) 'portable') -PathType Leaf)) { throw 'Portable marker missing.' }
$exeHash = (Get-FileHash -LiteralPath $bin -Algorithm SHA256).Hash
$product = (Get-Item -LiteralPath $bin).VersionInfo.ProductVersion
if ($exeHash -ne '295a0871875a25c11f898efa5ccbf3af1be7c6eda6cf234eef997f91a4c3f966' -or $product -ne '0.50.0') { throw 'Release EXE mismatch.' }
$webKey = 'Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
$webVersions = @(foreach ($reg in 'HKLM:\SOFTWARE\WOW6432Node','HKLM:\SOFTWARE','HKCU:\SOFTWARE') {
    $value = Get-ItemPropertyValue -LiteralPath "$reg\$webKey" -Name pv -ErrorAction SilentlyContinue
    if ($value) { $value }
})
$envData = [ordered]@{
    vm = $env:QA_VM; os = $os.Caption; build = $os.BuildNumber
    revision = (Get-ItemProperty -LiteralPath 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion').UBR
    arch = $env:RUNNER_ARCH; image = $env:ImageVersion; webView2 = $webVersions
    version = $product; sha256Exe = $exeHash; sha256Zip = $zipHash; workflow = $env:GITHUB_SHA
}
$envData | ConvertTo-Json | Set-Content -Encoding utf8 -LiteralPath (Join-Path $proof 'environment.json')
$failed = 0
$summaries = foreach ($attempt in 1..2) {
    if (Get-Process -Name Kazna -ErrorAction SilentlyContinue) { throw 'Unexpected Kazna process before launch.' }
    $folder = New-Item -ItemType Directory -Path (Join-Path $proof "attempt-$attempt")
    $log = Join-Path $folder 'output.txt'
    pwsh -NoLogo -NoProfile -NonInteractive -File "$PSScriptRoot/scripts/windows-webview-layout.ps1" -AppPath $bin -CaptureDirectory $folder -ProbeStartup 2>&1 | Tee-Object -FilePath $log | Out-Host
    $exitCode = $LASTEXITCODE
    $raw = Get-Content -Raw -LiteralPath $log
    $firstFrame = [regex]::Match($raw,'First accepted frame captured at (\d+) ms')
    $phases = @(foreach ($name in 'initial','resized','restored') { if (Test-Path -LiteralPath (Join-Path $folder "$name.png")) { $name } })
    if ($exitCode -or !$firstFrame.Success -or $phases.Count -ne 3) { $failed++ }
    [pscustomobject]@{ attempt = $attempt; exitCode = $exitCode; firstAcceptedMs = if ($firstFrame.Success) { [int]$firstFrame.Groups[1].Value } else { $null }; phases = $phases; failureCaptured = Test-Path -LiteralPath (Join-Path $folder 'failure.png') }
}
$summaries | ConvertTo-Json -Depth 5 | Set-Content -Encoding utf8 -LiteralPath (Join-Path $proof 'summary.json')
$summaries | Format-Table | Out-Host
if ($failed) { throw "$failed of 2 attempts failed. All attempts are retained." }

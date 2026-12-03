param([switch]$Rehearsal)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_ARCH -ne 'ARM64') { throw 'A disposable Windows 11 ARM64 runner is required' }
$scratch = Join-Path $env:RUNNER_TEMP 'kazna-inapp-0491-0500'
$evidence = Join-Path $scratch 'evidence'
$prepared = Get-Content -Raw -Encoding utf8 -LiteralPath (Join-Path $evidence 'prepared.json') | ConvertFrom-Json
$exe = $prepared.exe
$realVersion = (Get-Item -LiteralPath $exe).VersionInfo.ProductVersion
if ($realVersion -notmatch '^0\.50\.0(?:\.0)?$') { throw "Expected 0.50.0, got $realVersion" }
if (!$Rehearsal) {
    $restart = Get-Content -Raw -Encoding utf8 -LiteralPath (Join-Path $evidence 'restart.json') | ConvertFrom-Json
    if (!$restart.automaticRelaunch -or $restart.installedExe -ne $exe -or $restart.installedExeSha256 -ne (Get-FileHash $exe).Hash) { throw 'Not the same installed EXE as after the update' }
}
foreach ($key in 'PTREASURY_DATA_DIR','PTREASURY_BIN','PTREASURY_DB','PTREASURY_UPDATE_URL','WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS') {
    if ([Environment]::GetEnvironmentVariable($key)) { throw "Unexpected override $key" }
}
foreach ($phase in 'matrix','persist') {
    if (@(Get-Process -Name Kazna -ErrorAction SilentlyContinue).Count) { throw 'A prior application window is still open' }
    # Attach to a normally launched installed app. WebDriver launch would intentionally
    # suppress Installed shortcut scope. The browser endpoint stays on loopback.
    $port = if ($phase -eq 'matrix') {9406} else {9407}
    $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS="--remote-debugging-address=127.0.0.1 --remote-debugging-port=$port"
    $app = Start-Process -FilePath $exe -PassThru
    try {
        & node (Join-Path $PSScriptRoot 'icons.mjs') $phase $port $app.Id $exe $evidence
        if ($LASTEXITCODE -ne 0) { throw "Icon checks failed at $phase" }
    } finally {
        if (!$app.HasExited) {
            $null=$app.CloseMainWindow()
            if (!$app.WaitForExit(20000)) { throw "The installed window could not be closed after $phase" }
        }
        $app.Dispose()
        Remove-Item Env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS
    }
}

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
$db=Join-Path $env:APPDATA 'app.kazna.desktop/budget.db'
$before=Join-Path $scratch 'pre-appearance.db'
& python (Join-Path $PSScriptRoot 'fixture.py') snapshot $db $before
if ($LASTEXITCODE){throw 'Could not read pre-appearance database'}
foreach ($phase in 'matrix','persist') {
    if (@(Get-Process -Name Kazna -ErrorAction SilentlyContinue).Count) { throw 'A prior application window is still open' }
    $app = Start-Process -FilePath $exe -PassThru -WindowStyle Normal
    try {
        & powershell.exe -NoProfile -NonInteractive -ExecutionPolicy RemoteSigned -File (Join-Path $PSScriptRoot 'windows-ui.ps1') -QaDir $PSScriptRoot -Evidence $evidence -Exe $exe -OwnerId $app.Id -Phase $phase
        if($LASTEXITCODE){throw "Could not complete native icon check in $phase"}
    } finally {
        if (!$app.HasExited) {
            $null=$app.CloseMainWindow()
            if (!$app.WaitForExit(20000)) { throw "The installed window could not be closed after $phase" }
        }
        $app.Dispose()
    }
}
& (Join-Path $PSScriptRoot 'sheet.ps1') -Evidence $evidence
& python (Join-Path $PSScriptRoot 'icon-ledger.py') $before $db (Join-Path $evidence 'post-appearance-ledger.json')
if ($LASTEXITCODE){throw 'Post-appearance data check failed'}

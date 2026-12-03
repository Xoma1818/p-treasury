$ErrorActionPreference='Stop'
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:GITHUB_REF_NAME -ne 'codex/qa-icons-0500-rehearsal') { throw 'Disposable rehearsal only' }
$scratch=Join-Path $env:RUNNER_TEMP 'kazna-inapp-0491-0500'
$evidence=Join-Path $scratch 'evidence'
[void][IO.Directory]::CreateDirectory($evidence)
$data=Join-Path $env:APPDATA 'app.kazna.desktop'
if (Test-Path -LiteralPath $data) { throw 'Clean account required' }
$setup=Join-Path $scratch 'Kazna_0.49.1_x64-setup.exe'
Invoke-WebRequest 'https://github.com/Xoma1818/p-treasury-releases/releases/download/v0.49.1/Kazna_0.49.1_x64-setup.exe' -OutFile $setup -TimeoutSec 90
if ((Get-FileHash $setup).Hash -ne '0caebf8bbdb857ee3feb462ae607a0b68556a23388e7fa7a15d8e34ed0b9b0ac') { throw 'Old package mismatch' }
function Install-QA($Package) {
    $p=Start-Process -FilePath $Package -ArgumentList '/S' -WindowStyle Hidden -PassThru -Wait
    if($p.ExitCode -ne 0){throw "Installation failed exit=$($p.ExitCode)"}
}
Install-QA $setup
$exe=Join-Path $env:LOCALAPPDATA 'Kazna/Kazna.exe'
if ((Get-Item $exe).VersionInfo.ProductVersion -notmatch '^0\.49\.1(?:\.0)?$'){throw 'Missing 0.49.1 installation'}
& (Join-Path $PSScriptRoot 'links.ps1') -AppPath $exe -Evidence $evidence
& python (Join-Path $PSScriptRoot 'fixture.py') seed $env:GITHUB_WORKSPACE (Join-Path $data 'budget.db')
if($LASTEXITCODE){throw 'Invalid training budget'}
$installer=@(Get-ChildItem (Join-Path $env:RUNNER_TEMP 'candidate') -Recurse -File -Filter 'Kazna_0.50.0_x64-setup.exe')
if ($installer.Count -ne 1) {throw 'Expected one candidate installer'}
Install-QA $installer[0].FullName
@{exe=$exe;rehearsal=$true;sha256=(Get-FileHash $installer[0].FullName).Hash} | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $evidence 'prepared.json') -Encoding utf8
& (Join-Path $PSScriptRoot 'icons.ps1') -Rehearsal

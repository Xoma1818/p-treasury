param([Parameter(Mandatory)][string]$AppPath,[Parameter(Mandatory)][string]$Evidence)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') { throw 'Disposable runner required' }
$shell = New-Object -ComObject WScript.Shell
$state = [ordered]@{}
foreach ($kind in 'DesktopDirectory','Programs') {
    $folder = [Environment]::GetFolderPath($kind)
    if (!$folder) { throw "Missing known folder $kind" }
    $file = Join-Path $folder 'Kazna.lnk'
    $fromInstaller = Test-Path -LiteralPath $file -PathType Leaf
    $link = $shell.CreateShortcut($file)
    if (!$fromInstaller) {
        # A silent NSIS installation may omit a shortcut. Add a normal Shell shortcut
        # on this expendable runner before starting 0.49.1 and record its origin.
        $link.TargetPath = $AppPath
        $link.WorkingDirectory = Split-Path $AppPath
        $link.Save()
    }
    if ($link.TargetPath -ne $AppPath) { throw "Unrelated shortcut $kind" }
    $state[$kind] = [ordered]@{file=$file;target=$link.TargetPath;arguments=$link.Arguments;source=if($fromInstaller){'installer'}else{'created-before-update'};icon=$link.IconLocation}
}
$state | ConvertTo-Json -Depth 4 | Set-Content (Join-Path $Evidence 'original-links.json') -Encoding utf8

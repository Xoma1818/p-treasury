# Один временный каталог на чистой Windows GitHub Actions. Установка в систему не требуется.
param(
    [Parameter(Mandatory)][string]$CandidateExe,
    [Parameter(Mandatory)][string]$EvidenceDirectory,
    [ValidateSet('0.55.0','0.57.0','0.58.0','0.63.0','0.64.0')][string]$OldVersion = '0.64.0'
)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows') {
    throw 'Переносную версию проверяем только на одноразовой Windows GitHub Actions.'
}
if ((Test-Path Env:PTREASURY_DATA_DIR) -or (Test-Path Env:PTREASURY_VAULT_DIR) -or (Get-Process Kazna -ErrorAction SilentlyContinue)) {
    throw 'Для приёмки нужен чистый профиль без подмены путей и открытой Kazna.'
}
$repo = Split-Path $PSScriptRoot -Parent
$candidate = (Get-Item -LiteralPath $CandidateExe).FullName
$temp = (Resolve-Path -LiteralPath $env:RUNNER_TEMP).Path
$evidence = [IO.Path]::GetFullPath($EvidenceDirectory)
if ((Split-Path $evidence -Parent) -ne $temp -or (Test-Path -LiteralPath $evidence)) {
    throw 'Для отчёта нужна новая папка непосредственно в RUNNER_TEMP.'
}
$candidateVersion = (Get-Content (Join-Path $repo 'package.json') -Raw | ConvertFrom-Json).version
if ("$OldVersion-$candidateVersion" -notin '0.55.0-0.56.0','0.55.0-0.57.0','0.55.0-0.58.0','0.57.0-0.58.0',
    '0.55.0-0.62.0','0.57.0-0.62.0','0.58.0-0.62.0',
    '0.55.0-0.64.0','0.57.0-0.64.0','0.58.0-0.64.0','0.63.0-0.64.0',
    '0.55.0-0.65.0','0.57.0-0.65.0','0.58.0-0.65.0','0.63.0-0.65.0','0.64.0-0.65.0') {
    throw "Неизвестный переход переносной версии $OldVersion → $candidateVersion."
}
$candidateMarker = Get-Item -LiteralPath (Join-Path (Split-Path $candidate -Parent) 'portable')
if ($candidateMarker.PSIsContainer -or $candidateMarker.Length -ne 0) { throw 'В артефакте нет пустого маркера portable.' }
$scratch = (New-Item -ItemType Directory -Path (Join-Path $temp ('kazna-portable-' + [guid]::NewGuid().ToString('N')))).FullName
New-Item -ItemType Directory -Path $evidence | Out-Null

# Контрольные суммы из docs/testing/publication-*.md. Проверяем архив до распаковки.
if ($OldVersion -eq '0.64.0') {
    $expectedArchive = '608747e91eb92c824530abd1dd65aefcd95affe5e63e45ece07a819fc22b7ee1'
    $expectedExe = '8a186b6b500f5b203870e731a414497ce84f7e3d27ce427e041d989055c48ab4'
} elseif ($OldVersion -eq '0.63.0') {
    $expectedArchive = 'da4636ec6baf0df6c2e38c8ec561b50ffc837aaf0e496d96b95bac7ceb137600'
    $expectedExe = '801b05bc6d163c98b79ebd408bfe18ac05aa87ccad8aa5b96900fcfe4c3946cb'
} elseif ($OldVersion -eq '0.58.0') {
    $expectedArchive = '9c6b9d8751d09449b0242ae9f84456039d5640e2d1d759a52ea06b3e53c55513'
    $expectedExe = '9420799809a67e6677cfb5d9fe6811146db54c36b8b139a8f5ae6f58b4e6cb79'
} elseif ($OldVersion -eq '0.57.0') {
    $expectedArchive = '35609fc24c2a5c0c1535c3fb8dcdbf0428a9521930bac2c75965a1ad03cdf90c'
    $expectedExe = '0fedbf5cd0ba75d6d65f7476eed1889341ccc446e360709aa21c1ac4726f6e20'
} else {
    $expectedArchive = 'cbb36aa4e6b358910d6d7f3337a8af78a72745a74ac53f4f2abafd100bca80eb'
    $expectedExe = 'c3939251287d6387eb8dc42f351c1c22a7295c974f6a2a7be81a4cc5d217301c'
}
$archive = Join-Path $scratch 'source.zip'
Invoke-WebRequest -Uri "https://github.com/Xoma1818/p-treasury-releases/releases/download/v$OldVersion/Kazna_${OldVersion}_x64-portable.zip" -OutFile $archive -TimeoutSec 120
$archiveHash = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash
if ($archiveHash -ne $expectedArchive) { throw 'Не совпал SHA-256 исходного архива.' }
$unpacked = Join-Path $scratch 'Учебная флешка'
Expand-Archive -LiteralPath $archive -DestinationPath $unpacked
$folder = Join-Path $unpacked "Kazna_${OldVersion}_portable"
$exe = Join-Path $folder 'Kazna.exe'
$oldHash = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash
if ($oldHash -ne $expectedExe) { throw 'Не совпал SHA-256 исходной программы.' }
$newHash = (Get-FileHash -LiteralPath $candidate -Algorithm SHA256).Hash
if ($newHash -eq $oldHash) { throw 'Вместо кандидата передана исходная программа.' }

function Invoke-PortableCheck([string]$Phase) {
    & node (Join-Path $repo 'e2e/portable-acceptance.mjs') $Phase $exe $scratch $evidence $OldVersion
    if ($LASTEXITCODE -ne 0) { throw "Не пройден этап $Phase." }
    $limit = [DateTime]::UtcNow.AddSeconds(25)
    while (Get-Process Kazna -ErrorAction SilentlyContinue) {
        if ([DateTime]::UtcNow -gt $limit) { throw "После этапа $Phase приложение не завершилось." }
        Start-Sleep -Milliseconds 250
    }
}
$env:KAZNA_PORTABLE_QA = '1'
Invoke-PortableCheck 'seed'
# Единственная замена в распакованной папке. Маркер, бюджет и копии остаются на месте.
Copy-Item -LiteralPath $candidate -Destination $exe -Force
if ((Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -ne $newHash) { throw 'В папку не попал новый EXE.' }
Invoke-PortableCheck 'upgrade'
Invoke-PortableCheck 'reopen'
[ordered]@{
    oldVersion = $OldVersion
    version = $candidateVersion
    sourceZipSha256 = $archiveHash
    sourceExeSha256 = $oldHash
    candidateExeSha256 = $newHash
    architecture = $env:RUNNER_ARCH
    windowsBuild = [Environment]::OSVersion.Version.ToString()
    revision = $env:GITHUB_SHA
} | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $evidence 'portable.json') -Encoding utf8

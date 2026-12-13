# Один временный каталог на чистой Windows GitHub Actions. Установка в систему не требуется.
param(
    [Parameter(Mandatory)][string]$CandidateExe,
    [Parameter(Mandatory)][string]$EvidenceDirectory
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
if ((Get-Content (Join-Path $repo 'package.json') -Raw | ConvertFrom-Json).version -notin '0.56.0','0.57.0') {
    throw 'Сценарий рассчитан на переход 0.55.0 → 0.56.0 или 0.57.0.'
}
$candidateMarker = Get-Item -LiteralPath (Join-Path (Split-Path $candidate -Parent) 'portable')
if ($candidateMarker.PSIsContainer -or $candidateMarker.Length -ne 0) { throw 'В артефакте нет пустого маркера portable.' }
$scratch = (New-Item -ItemType Directory -Path (Join-Path $temp ('kazna-portable-' + [guid]::NewGuid().ToString('N')))).FullName
New-Item -ItemType Directory -Path $evidence | Out-Null

# Контрольные суммы из docs/testing/publication-0.55.0.md. Проверяем архив до распаковки.
$archive = Join-Path $scratch 'source.zip'
Invoke-WebRequest -Uri 'https://github.com/Xoma1818/p-treasury-releases/releases/download/v0.55.0/Kazna_0.55.0_x64-portable.zip' -OutFile $archive -TimeoutSec 120
$archiveHash = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash
if ($archiveHash -ne 'cbb36aa4e6b358910d6d7f3337a8af78a72745a74ac53f4f2abafd100bca80eb') { throw 'Не совпал SHA-256 исходного архива.' }
$unpacked = Join-Path $scratch 'Учебная флешка'
Expand-Archive -LiteralPath $archive -DestinationPath $unpacked
$folder = Join-Path $unpacked 'Kazna_0.55.0_portable'
$exe = Join-Path $folder 'Kazna.exe'
$oldHash = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash
if ($oldHash -ne 'c3939251287d6387eb8dc42f351c1c22a7295c974f6a2a7be81a4cc5d217301c') { throw 'Не совпал SHA-256 исходной программы.' }
$newHash = (Get-FileHash -LiteralPath $candidate -Algorithm SHA256).Hash
if ($newHash -eq $oldHash) { throw 'Вместо кандидата передана исходная программа.' }

function Invoke-PortableCheck([string]$Phase) {
    & node (Join-Path $repo 'e2e/portable-acceptance.mjs') $Phase $exe $scratch $evidence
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
    sourceZipSha256 = $archiveHash
    sourceExeSha256 = $oldHash
    candidateExeSha256 = $newHash
    architecture = $env:RUNNER_ARCH
    windowsBuild = [Environment]::OSVersion.Version.ToString()
    revision = $env:GITHUB_SHA
} | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $evidence 'portable.json') -Encoding utf8

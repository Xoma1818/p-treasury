# Только одноразовый GitHub-hosted runner. Установщик новой версии запускает сама Kazna.
param([Parameter(Mandatory)][ValidateSet('prepare','before','restart','after','verify','summary')][string]$Stage)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:RUNNER_OS -ne 'Windows' -or $env:RUNNER_ARCH -ne 'ARM64' -or
    $env:GITHUB_REF_NAME -ne 'codex/verify-inapp-0540-0550') {
    throw 'Для проверки требуется отдельная ветка и одноразовая Windows 11 ARM64 GitHub.'
}
$repo = $env:GITHUB_WORKSPACE
$env:KAZNA_QA_SCRATCH = Join-Path $env:RUNNER_TEMP 'kazna-inapp-0540-0550'
$scratch = $env:KAZNA_QA_SCRATCH
$evidence = Join-Path $scratch 'evidence'
$env:KAZNA_QA_FIXTURE = Join-Path $PSScriptRoot 'fixture.py'
$fixture = $env:KAZNA_QA_FIXTURE
$windowScript = Join-Path $PSScriptRoot 'window.mjs'
$dataDir = Join-Path $env:APPDATA 'app.kazna.desktop'
$db = Join-Path $dataDir 'budget.db'
$releaseBase = 'https://github.com/Xoma1818/p-treasury-releases/releases'
$oldInstallerSha = '6b198e989682dc4735be9f7dc5c541c0ec679c9eac972e5b80d34a9da6adb039'
$targetReleaseInfo = 'https://api.github.com/repos/Xoma1818/p-treasury-releases/releases/tags/v0.55.0'

function Get-Registration([string]$Name = 'Kazna') {
    foreach ($view in [Microsoft.Win32.RegistryView]::Registry64, [Microsoft.Win32.RegistryView]::Registry32) {
        $baseKey = [Microsoft.Win32.RegistryKey]::OpenBaseKey([Microsoft.Win32.RegistryHive]::CurrentUser, $view)
        try {
            $key = $baseKey.OpenSubKey("Software\Microsoft\Windows\CurrentVersion\Uninstall\$Name")
            if ($null -ne $key) {
                try {
                    return [ordered]@{
                        registryView = $view.ToString()
                        version = [string]$key.GetValue('DisplayVersion')
                        folder = ([string]$key.GetValue('InstallLocation')).Trim('"')
                    }
                } finally { $key.Dispose() }
            }
        } finally { $baseKey.Dispose() }
    }
}
function Write-Report([string]$Name, $Data) {
    $json = $Data | ConvertTo-Json -Depth 12
    Set-Content -LiteralPath (Join-Path $evidence "$Name.json") -Value $json -Encoding utf8
    Write-Host $json
}
function Read-Report([string]$Name) {
    Get-Content -LiteralPath (Join-Path $evidence "$Name.json") -Raw -Encoding utf8 | ConvertFrom-Json
}
function Db-Fixture {
    & python $fixture @args
    if ($LASTEXITCODE -ne 0) { throw "Ошибка Python при выполнении $($args[0])." }
}
function Get-Executable($Registration, [string]$Version) {
    if (!$Registration -or $Registration.version -ne $Version -or !$Registration.folder) {
        throw "В профиле отсутствует регистрация Kazna $Version."
    }
    $file = Get-Item -LiteralPath (Join-Path $Registration.folder 'Kazna.exe')
    if ($file.VersionInfo.ProductVersion -notmatch ('^' + [regex]::Escape($Version) + '(?:\.0)?$')) {
        throw "Версия файла $($file.VersionInfo.ProductVersion) отличается от $Version."
    }
    $file.FullName
}
function Find-OneBackup([string]$Pattern) {
    $files = @(Get-ChildItem -LiteralPath (Join-Path $expectedBackups 'system') -Filter $Pattern -File)
    if ($files.Count -ne 1) { throw "Нужна одна новая копия $Pattern. Найдено: $($files.Count)." }
    $files[0].FullName
}

if ($Stage -eq 'summary') {
    $lines = [Collections.Generic.List[string]]::new()
    $lines.Add('## Обновление Kazna из установленной 0.54.0')
    foreach ($phase in 'prepared','before','restart','after','comparison') {
        $path = Join-Path $evidence "$phase.json"
        if (Test-Path -LiteralPath $path) {
            $content = Get-Content -LiteralPath $path -Raw -Encoding utf8
            Write-Host "$phase $content"
            $lines.Add("### $phase")
            $lines.Add('```json')
            $lines.Add($content)
            $lines.Add('```')
        } else {
            $lines.Add("- $phase — отчёт отсутствует")
        }
    }
    $lines | Add-Content -LiteralPath $env:GITHUB_STEP_SUMMARY -Encoding utf8
    return
}
foreach ($overridden in 'PTREASURY_DATA_DIR','PTREASURY_DB','PTREASURY_BIN','PTREASURY_UPDATE_URL','PTREASURY_VAULT_DIR') {
    if ([Environment]::GetEnvironmentVariable($overridden)) { throw "Переопределена переменная $overridden." }
}
if ($Stage -eq 'prepare') {
    if ((Test-Path -LiteralPath $dataDir) -or (Test-Path -LiteralPath $scratch) -or
        (Get-Registration) -or (Get-Registration 'P-Treasury')) { throw 'Нужен чистый профиль.' }
    $os = Get-CimInstance Win32_OperatingSystem
    if ($os.Caption -notmatch 'Windows 11' -or [int]$os.BuildNumber -lt 22000) { throw $os.Caption }
    [void][IO.Directory]::CreateDirectory($evidence)
    foreach ($setting in @{WEBVIEW2_USER_DATA_FOLDER='webview'}.GetEnumerator()) {
        $folder = [IO.Directory]::CreateDirectory((Join-Path $scratch $setting.Value)).FullName
        "$($setting.Key)=$folder" | Add-Content -Encoding utf8 -LiteralPath $env:GITHUB_ENV
    }
    $channel = "$releaseBase/latest/download/latest.json"
    $manifestFile = Join-Path $evidence 'latest.json'
    Invoke-WebRequest -Uri $channel -OutFile $manifestFile -TimeoutSec 60
    $manifest = Get-Content -Raw -Encoding utf8 -LiteralPath $manifestFile | ConvertFrom-Json
    $manifestSha = (Get-FileHash -LiteralPath $manifestFile).Hash
    $target = "$releaseBase/download/v0.55.0/Kazna_0.55.0_x64-setup.exe"
    if ($manifest.version -ne '0.55.0') { throw "Канал предлагает $($manifest.version)." }
    foreach ($platform in 'windows-x86_64','windows-x86_64-nsis') {
        if ($manifest.platforms.$platform.url -cne $target -or !$manifest.platforms.$platform.signature) {
            throw "Отсутствует ожидаемая цель или подпись $platform."
        }
    }
    $official = Invoke-RestMethod -Uri $targetReleaseInfo -TimeoutSec 45
    if ($official.draft -or $official.prerelease -or $official.tag_name -ne 'v0.55.0') { throw 'Нужен опубликованный выпуск.' }
    $installerAsset = @($official.assets | Where-Object browser_download_url -CEQ $target)
    $manifestAsset = @($official.assets | Where-Object name -CEQ 'latest.json')
    if ($installerAsset.Count -ne 1 -or $manifestAsset.Count -ne 1 -or $installerAsset[0].digest -notmatch '^sha256:[0-9a-f]{64}$') { throw 'Нет подтверждения файлов выпуска.' }
    $signedInstallerSha = $installerAsset[0].digest.Substring(7)
    if ($manifestAsset[0].digest -ne "sha256:$manifestSha") {
        throw "Общедоступный манифест отличается от проверенного выпуска 0.55.0: $manifestSha."
    }
    $signedPackage = Join-Path $scratch 'official-0.55.0.nsis'
    Invoke-WebRequest -Uri $target -OutFile $signedPackage -TimeoutSec 120
    $downloadedPackageSha = (Get-FileHash -LiteralPath $signedPackage).Hash
    if ($downloadedPackageSha -ne $signedInstallerSha) { throw "SHA-256 подписанного установщика 0.55.0: $downloadedPackageSha." }
    # Этот файл используется только как эталон. Само обновление выполняет приложение.
    $unpacked = Join-Path $scratch 'reference-payload'
    & 7z.exe e -y "-o$unpacked" $signedPackage Kazna.exe
    if ($LASTEXITCODE -ne 0) { throw 'Не удалось прочитать Kazna.exe из опубликованного NSIS.' }
    $nsisPayloadSha = (Get-FileHash -LiteralPath (Join-Path $unpacked 'Kazna.exe')).Hash
    $setup = Join-Path $scratch 'Kazna_0.54.0_x64-setup.exe'
    Invoke-WebRequest -Uri "$releaseBase/download/v0.54.0/Kazna_0.54.0_x64-setup.exe" -OutFile $setup -TimeoutSec 120
    if ((Get-FileHash -LiteralPath $setup).Hash -ne $oldInstallerSha) { throw 'SHA-256 установщика 0.54.0.' }
    $install = Start-Process -FilePath $setup -ArgumentList '/S' -WindowStyle Hidden -PassThru -Wait
    if ($install.ExitCode -ne 0) { throw "Старая версия не установилась. Код $($install.ExitCode)." }
    $reg = Get-Registration
    $exe = Get-Executable $reg '0.54.0'
    if (Test-Path -LiteralPath (Join-Path $reg.folder 'saves/budget.db')) { throw 'Неожиданный бюджет после установки' }
    # Для проверки прежнего размещения первый запуск 0.54.0 самостоятельно переносит учебный бюджет в saves.
    Db-Fixture seed $repo $db
    $legacyVault = Join-Path ([Environment]::GetFolderPath('MyDocuments')) 'Kazna'
    if (Test-Path -LiteralPath $legacyVault) {throw 'Требуется чистое прежнее хранилище'}
    $oldCopy = Join-Path $legacyVault 'Учебная копия.ptreasury'
    Db-Fixture snapshot $db $oldCopy
    $oldExeSha = (Get-FileHash -LiteralPath $exe).Hash
    # Берём эталон из того же проверенного NSIS, который выполнил установку.
    $oldUnpacked = Join-Path $scratch 'source-payload'
    & 7z.exe e -y "-o$oldUnpacked" $setup Kazna.exe
    if ($LASTEXITCODE -ne 0) {throw 'Нет исходного EXE в NSIS'}
    $oldReference = (Get-FileHash -LiteralPath (Join-Path $oldUnpacked 'Kazna.exe')).Hash
    if ($oldExeSha -ne $oldReference) {throw "Установленный EXE 0.54.0 отличается от проверенного NSIS: $oldExeSha"}
    Write-Report 'prepared' ([ordered]@{
        windows = $os.Caption; build = $os.BuildNumber; osArchitecture = $env:RUNNER_ARCH
        workflowCommit = $env:GITHUB_SHA; registration = $reg; exe = $exe; officialInstallerSha256 = $oldInstallerSha
        originalBudget = $db; originalBudgetSha256 = (Get-FileHash -LiteralPath $db).Hash; originalBackup = $oldCopy; originalBackupSha256 = (Get-FileHash -LiteralPath $oldCopy).Hash
        oldExeSha256 = (Get-FileHash -LiteralPath $exe).Hash; endpoint = $channel
        offeredByChannel = $manifest.version; targetUrl = $target; manifestSha256 = $manifestSha
        targetInstallerBytes = $installerAsset[0].size; signedTargetInstallerSha256 = $downloadedPackageSha; expectedNsisPayloadSha256 = $nsisPayloadSha
    })
    return
}
$prepared = Read-Report 'prepared'
$exe = $prepared.exe
$installedFolder = Split-Path -Parent $exe
$expectedSave = Join-Path $installedFolder 'saves/budget.db'
$expectedBackups = Join-Path $installedFolder 'backups'
if ($Stage -in 'before','after') {
    if ($Stage -eq 'before') {
        $ui=Start-Job -FilePath (Join-Path $PSScriptRoot 'observe-setup.ps1') -ArgumentList $evidence
        # Наблюдатель фиксирует процессы. Ни установщик, ни новое окно он не запускает.
        $trace = Start-Job -ArgumentList $evidence, $env:TEMP, $prepared.targetInstallerBytes -ScriptBlock {
            param($evidence, $tempPath, $expectedBytes)
            $log = Join-Path $evidence 'process-trace.jsonl'
            foreach ($kind in 'Start','Stop') {
                $query = "SELECT * FROM Win32_Process${kind}Trace WHERE ProcessName LIKE '%Kazna%' OR ProcessName LIKE '%installer%' OR ProcessName LIKE '%.tmp'"
                Register-CimIndicationEvent -Query $query -SourceIdentifier $kind | Out-Null
            }
            $hashed = $false
            do {
                foreach ($evt in @(Get-Event)) {
                    $p = $evt.SourceEventArgs.NewEvent
                    [ordered]@{time=$evt.TimeGenerated.ToUniversalTime().ToString('o');event=$evt.SourceIdentifier;name=$p.ProcessName;pid=$p.ProcessID;parent=$p.ParentProcessID;exitStatus=$p.ExitStatus} |
                        ConvertTo-Json -Compress | Add-Content -LiteralPath $log
                    Remove-Event -EventIdentifier $evt.EventIdentifier
                }
                if (!$hashed) {
                    $package = Get-ChildItem -Path "$tempPath/Kazna-0.55.0-updater-*/Kazna-0.55.0-installer.exe" -File -ErrorAction SilentlyContinue | Select-Object -First 1
                    if ($package -and $package.Length -eq $expectedBytes) {
                        try {
                            [ordered]@{time=[DateTime]::UtcNow.ToString('o');file=$package.Name;bytes=$package.Length;sha256=(Get-FileHash -LiteralPath $package.FullName -ErrorAction Stop).Hash} |
                                ConvertTo-Json | Set-Content -LiteralPath (Join-Path $evidence 'downloaded-by-app.json')
                            $hashed = $true
                        } catch {}
                    }
                }
                Start-Sleep -Milliseconds 300
            } while (!(Test-Path -LiteralPath (Join-Path $evidence 'observation-complete')))
        }
    }
    try {
        & node $windowScript $Stage $exe $evidence
        if ($LASTEXITCODE -ne 0) { throw "Оконная проверка $Stage завершилась с кодом $LASTEXITCODE." }
    } finally {
        if ($Stage -eq 'before') {
            [IO.File]::WriteAllText((Join-Path $evidence 'observation-complete'),'')
            $null=Wait-Job $ui -Timeout 3
            Receive-Job $ui -ErrorAction Continue
            $null = Wait-Job $trace -Timeout 5
            Receive-Job $trace -ErrorAction Continue
        }
    }
    $result = Read-Report $Stage
    if ($Stage -ne 'before') {
        $closing = Get-Process -Id $result.pid -ErrorAction SilentlyContinue
        if ($closing -and $closing.Path -eq $exe -and !$closing.WaitForExit(3000)) {
            if (!$closing.CloseMainWindow() -or !$closing.WaitForExit(30000)) {
                throw "После $Stage учебное окно не закрылось штатно"
            }
        }
    }
    Write-Host ($result | ConvertTo-Json -Depth 12)
    return
}
if ($Stage -eq 'restart') {
    $oldPid = (Read-Report 'before').oldPid
    if (!$oldPid) { throw 'Неизвестен PID исходного окна.' }
    $deadline = [DateTime]::UtcNow.AddSeconds(45)
    do {
        $registration = Get-Registration
        $running = @(Get-Process -Name Kazna -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe })
        $fresh = @($running | Where-Object { $_.Id -ne $oldPid -and $_.MainWindowHandle -ne 0 })
        if ($running.Count -eq 1 -and $fresh.Count -eq 1 -and $registration.version -eq '0.55.0') { break }
        Start-Sleep -Milliseconds 500
    } while ([DateTime]::UtcNow -lt $deadline)
    $file = Get-Item -LiteralPath $exe -ErrorAction SilentlyContinue
    Write-Report 'restart-inspection' ([ordered]@{
        registration=$registration; diskVersion=$file.VersionInfo.ProductVersion
        diskSha256=if ($file){(Get-FileHash -LiteralPath $exe).Hash}
        visible=@(Get-Process | Where-Object { $_.ProcessName -like '*Kazna*' -or $_.ProcessName -like '*installer*' } | Select-Object ProcessName,Id,Path,MainWindowTitle)
        crashes=@(Get-WinEvent -FilterHashtable @{LogName='Application';Id=1000,1001;StartTime=(Get-Date).AddMinutes(-6)} -ErrorAction SilentlyContinue | Where-Object Message -match 'Kazna' | Select-Object TimeCreated,Id,Message)
    })
    if ($running.Count -ne 1 -or $fresh.Count -ne 1) {
        if ((Get-Executable $registration '0.55.0') -ne $exe -or (Get-FileHash $exe).Hash -ne $prepared.expectedNsisPayloadSha256) {
            throw 'Обновлённый файл или путь установки не подтверждены.'
        }
        if ($running.Count) { throw 'Есть процесс без подтверждённого нового окна. Второй экземпляр не открываем.' }
        Write-Report 'restart' ([ordered]@{automaticRelaunch=$false;oldPid=$oldPid;registeredVersion=$registration.version;installedExe=$exe;installedExeSha256=(Get-FileHash $exe).Hash})
        return
    }
    $restarted = $fresh[0]
    if ((Get-Executable $registration '0.55.0') -ne $exe) { throw 'Поменялся путь установки.' }
    $hash = (Get-FileHash -LiteralPath $exe).Hash
    if ($hash -ne $prepared.expectedNsisPayloadSha256) { throw "SHA-256 перезапущенного файла $hash отличается от Kazna.exe из NSIS." }
    if (!(Test-Path -LiteralPath $expectedSave -PathType Leaf)) {throw 'Не появился реальный рабочий файл рядом с программой'}
    Db-Fixture snapshot $expectedSave (Join-Path $scratch 'restarted.sqlite')
    Write-Report 'restart' ([ordered]@{
        automaticRelaunch = $true; oldPid = $oldPid; newPid = $restarted.Id; registeredVersion = $registration.version
        installedExe = $exe; installedExeSha256 = $hash; windowTitle = $restarted.MainWindowTitle
        windowHandle = $restarted.MainWindowHandle.ToInt64(); processStartUtc = $restarted.StartTime.ToUniversalTime().ToString('o')
    })
    # У учебной базы close_to_tray=0. Закрываем уже обнаруженное новое окно, затем открываем его для WebDriver.
    if (!$restarted.CloseMainWindow() -or !$restarted.WaitForExit(30000)) { throw 'Не удалось штатно закрыть новое окно.' }
    return
}
$preInstall = Find-OneBackup 'before-app-update-*.db'
$beforeSnapshot = Join-Path $scratch 'before.sqlite'
$restartSnapshot = Join-Path $scratch 'restarted.sqlite'
$afterSnapshot = Join-Path $scratch 'after.sqlite'
if (!(Test-Path -LiteralPath $afterSnapshot -PathType Leaf)) {throw 'Нет снимка после проверки обновлённого окна'}
if (!(Test-Path -LiteralPath $expectedSave -PathType Leaf)) { throw 'Не найден бюджет после обновления' }
$newBackup = Join-Path $expectedBackups 'Мой бюджет.ptreasury'
if (!(Test-Path -LiteralPath $newBackup -PathType Leaf)) {throw 'Нет новой полной копии, созданной кнопкой'}
$archived = @(Get-ChildItem -LiteralPath (Join-Path $expectedBackups 'archive') -Recurse -File -Filter 'Учебная копия.ptreasury')
if ($archived.Count -ne 1 -or (Get-FileHash -LiteralPath $archived[0].FullName).Hash -ne $prepared.originalBackupSha256 -or
    (Get-FileHash -LiteralPath $prepared.originalBackup).Hash -ne $prepared.originalBackupSha256) {throw 'Историческая копия не найдена или изменилась'}
if ((Get-FileHash -LiteralPath $db).Hash -ne $prepared.originalBudgetSha256) {throw 'Исходный бюджет изменился'}
$snapshots = [IO.Directory]::CreateDirectory((Join-Path $evidence 'snapshots')).FullName
$automatic = (Read-Report 'restart').automaticRelaunch
$copies = @($beforeSnapshot, $afterSnapshot, $preInstall)
if ($automatic) { $copies += $restartSnapshot }
foreach ($file in $copies) {
    Copy-Item -LiteralPath $file -Destination $snapshots
}
if ($automatic) { Db-Fixture verify $repo $beforeSnapshot $restartSnapshot $preInstall (Join-Path $evidence 'restart-verification.json') }
Db-Fixture verify $repo $beforeSnapshot $afterSnapshot $preInstall (Join-Path $evidence 'app-verification.json')
$capturedPackage = Join-Path $evidence 'downloaded-by-app.json'
if (!(Test-Path -LiteralPath $capturedPackage -PathType Leaf)) {throw 'Установщик, скачанный приложением, не зафиксирован'}
if (Test-Path -LiteralPath $capturedPackage) {
    $captured = Read-Report 'downloaded-by-app'
    if ($captured.sha256 -ne $prepared.signedTargetInstallerSha256) { throw 'Скачанный Kazna установщик отличается от публичного файла.' }
}
$checked = Read-Report 'app-verification'
if ((Read-Report 'before').dbPath -ne $expectedSave -or (Read-Report 'after').dbPath -ne $expectedSave) {throw 'После обновления изменился путь учебного бюджета'}
Write-Report 'comparison' ([ordered]@{
    schemaBefore = $checked.before.schema; schemaAfter = $checked.after.schema; tables = $checked.after.tablesCompared
    previousSettings = @($checked.before.allSettings.PSObject.Properties).Count
    transferSettings = $checked.after.allSettings.bank_transfer_settings | ConvertFrom-Json
    settings = @($checked.after.allSettings.PSObject.Properties).Count; transactions = $checked.after.transactionCount
    accounts = $checked.after.accounts; totalBalanceRubMinor = $checked.after.totalBalanceRubMinor
    incomeRubMinor = $checked.after.incomeRubMinor; expenseRubMinor = $checked.after.expenseRubMinor
    appBackup = $preInstall; appBackupRowsMatch = $true; automaticRestartRowsMatch = $automatic
    workingBudget = $expectedSave; archivedBackup = $archived[0].FullName; safetyBackup = $preInstall; newBackup = $newBackup
    originalBudget = $db; originalArchiveUnchanged = $true; originalBudgetUnchanged = $true; safetyBackupSha256 = (Get-FileHash -LiteralPath $preInstall).Hash
})
if (!$automatic) { throw 'Данные после открытия обновлённой программы совпали, самостоятельный перезапуск не подтверждён.' }

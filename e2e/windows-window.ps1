# Called by the E2E harness on the same desktop as its WebDriver session.
param(
    [Parameter(Mandatory)][int]$DriverId,
    [Parameter(Mandatory)][string]$AppPath,
    [int]$Width,
    [int]$Height,
    [switch]$CloseMain,
    [switch]$MeasureMemory,
    [ValidateSet('Minimize','Restore')][string]$WindowState
)
$ErrorActionPreference = 'Stop'

# EdgeDriver launches the supplied executable. A title or executable name alone
# could also match a user's independently running copy of Kazna.
$tree = @{}
foreach ($proc in (Get-CimInstance Win32_Process -Property ProcessId,ParentProcessId,ExecutablePath,CreationDate)) {
    $tree[[int]$proc.ProcessId] = $proc
}
$owner = @(foreach ($proc in $tree.Values) {
    if ($proc.ExecutablePath -ne $AppPath) { continue }
    $ancestor = $proc
    while ($parent = $tree[[int]$ancestor.ParentProcessId]) {
        if ($parent.CreationDate -gt $ancestor.CreationDate -or $parent.ProcessId -eq $ancestor.ProcessId) { break }
        if ($parent.ProcessId -eq $DriverId) { $proc; break }
        $ancestor = $parent
    }
})
if ($owner.Count -ne 1) {
    throw "Expected exactly one $AppPath owned by driver PID $DriverId, found $($owner.Count)."
}

Add-Type -Path (Join-Path $PSScriptRoot 'WindowsWebView.cs')
$app = Get-Process -Id $owner[0].ProcessId
try {
    # Keep the process object alive and check its identity across the CIM/Win32 boundary.
    $null = $app.Handle
    if ($app.HasExited -or $app.Path -ne $AppPath -or [Math]::Abs(($app.StartTime - $owner[0].CreationDate).TotalMilliseconds) -gt 1) {
        throw 'The test application process changed before measuring its window.'
    }
    if ($CloseMain) {
        [WindowsWebView]::CloseMain($app)
        'true'
        return
    }
    if ($MeasureMemory) {
        $byParent=@{}
        $views=@{}
        $all=Get-CimInstance Win32_Process -Property Name,ProcessId,ParentProcessId,CreationDate,WorkingSetSize,PrivatePageCount
        foreach ($child in $all) { $byParent[[int]$child.ParentProcessId] += @($child) }
        $queue=[Collections.Generic.Queue[object]]::new()
        $queue.Enqueue(($all | Where-Object ProcessId -eq $app.Id))
        $count=0; [long]$working=0; [long]$privateBytes=0; [long]$appPrivateBytes=0
        while ($queue.Count) {
            $current=$queue.Dequeue()
            if ($current.ProcessId -eq $app.Id -or $current.Name -ieq 'msedgewebview2.exe') {
                $count++; $working += [long]$current.WorkingSetSize; $privateBytes += [long]$current.PrivatePageCount
                if ($current.ProcessId -eq $app.Id) { $appPrivateBytes = [long]$current.PrivatePageCount }
                else { $views[[int]$current.ProcessId]=$current }
            }
            foreach ($child in $byParent[[int]$current.ProcessId]) {
                if ($child.CreationDate -ge $current.CreationDate -and $child.ProcessId -ne $current.ProcessId) { $queue.Enqueue($child) }
            }
        }
        # Report only the roles of the test window's WebViews, never their command lines.
        $byKind=@{}
        if ($views.Count) {
            $filter=($views.Keys | ForEach-Object { "ProcessId=$_" }) -join ' OR '
            foreach ($view in Get-CimInstance Win32_Process -Filter $filter -Property ProcessId,CommandLine,CreationDate) {
                $idKey=[int]$view.ProcessId
                if ($view.CreationDate -ne $views[$idKey].CreationDate) { continue }
                $kind='browser'
                if (!$view.CommandLine) { $kind='unknown' }
                elseif ($view.CommandLine -match '(?:^|\s)--type=([a-z-]+)') { $kind=$Matches[1] }
                $byKind[$kind]=[long]$byKind[$kind]+[long]$views[$idKey].PrivatePageCount
                $views.Remove($idKey)
            }
            foreach ($missing in $views.Values) { $byKind['unknown']=[long]$byKind['unknown']+[long]$missing.PrivatePageCount }
        }
        @{
            processes=$count; workingSetBytes=$working; privateBytes=$privateBytes
            webviewPrivateBytesByType=$byKind
            appPrivateBytes=$appPrivateBytes; webviewPrivateBytes=($privateBytes - $appPrivateBytes)
        } | ConvertTo-Json -Compress
        return
    }
    if ($WindowState) {
        [WindowsWebView]::SetMinimized($app, $WindowState -eq 'Minimize')
        'true'
        return
    }
    $size = [WindowsWebView]::MeasureOrResize($app, $Width, $Height)
    @{width=$size[0]; height=$size[1]} | ConvertTo-Json -Compress
} finally { $app.Dispose() }

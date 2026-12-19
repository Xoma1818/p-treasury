# Run on a Windows test desktop. Launch the release build with its own data and WebView profile.
param([Parameter(Mandatory)][string]$AppPath, [string]$CaptureDirectory, [switch]$ProbeStartup)
$ErrorActionPreference = 'Stop'
if ($ProbeStartup -and !$CaptureDirectory) { throw 'ProbeStartup requires CaptureDirectory.' }
$exe = (Resolve-Path -LiteralPath $AppPath).Path
$profileDir = Join-Path ([IO.Path]::GetTempPath()) ('kazna-layout-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $profileDir
Add-Type -Path (Join-Path $PSScriptRoot '../e2e/WindowsWebView.cs')
if ($CaptureDirectory) {
    $null = New-Item -ItemType Directory -Path $CaptureDirectory -Force
    Add-Type -AssemblyName System.Drawing
    Add-Type -Namespace KaznaTest -Name WindowCapture -MemberDefinition @'
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern bool PrintWindow(System.IntPtr hwnd, System.IntPtr dc, uint flags);
[System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential)]
public struct ClientBounds { public int left, top, right, bottom; }
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern bool GetClientRect(System.IntPtr hwnd, out ClientBounds rect);
'@
}

function Test-OnboardingFrame([Drawing.Bitmap]$image) {
    if ($image.Width -lt 128 -or $image.Height -lt 128) { return $false }
    # Pulse 2 has different colors at opposite corners. A gradient changes smoothly
    # along each edge, whereas an exposed strip of the parent creates an abrupt step.
    # MeasureOrResize separately checks all four physical bounds to within one pixel.
    foreach ($horizontal in $true, $false) {
        $length, $breadth = if ($horizontal) { $image.Width, $image.Height } else { $image.Height, $image.Width }
        foreach ($offset in 12, ($breadth - 13)) {
            $previous = $null
            for ($i = 0; $i -lt $length + 11; $i += 12) {
                $position = [Math]::Min($i, ($length - 1))
                $pixel = if ($horizontal) { $image.GetPixel($position, $offset) }
                         else { $image.GetPixel($offset, $position) }
                if ($previous -and (
                    [Math]::Abs([int]$pixel.R - $previous.R) -gt 8 -or
                    [Math]::Abs([int]$pixel.G - $previous.G) -gt 8 -or
                    [Math]::Abs([int]$pixel.B - $previous.B) -gt 8
                )) { return $false }
                $previous = $pixel
            }
        }
    }
    # The gradient alone has many colors. Require sharp text/control contrast
    # on several scan lines in the middle of the first-run card as well.
    $colors = [Collections.Generic.HashSet[int]]::new()
    $paintedRows = 0
    $left = [int]($image.Width / 4)
    for ($y = [int]($image.Height / 4); $y -lt $image.Height * 0.75; $y += 9) {
        $previous = $image.GetPixel($left, $y).GetBrightness()
        $hasContrast = $false
        for ($x = $left + 6; $x -lt $image.Width - $left; $x += 6) {
            $pixel = $image.GetPixel($x, $y)
            $null = $colors.Add($pixel.ToArgb())
            $brightness = $pixel.GetBrightness()
            if ([Math]::Abs($brightness - $previous) -gt 0.25) { $hasContrast = $true }
            $previous = $brightness
        }
        if ($hasContrast) { $paintedRows++ }
        if ($paintedRows -ge 3 -and $colors.Count -ge 8) { return $true }
    }
    return $false
}

function Save-ClientImage($app, [string]$phase, [IntPtr]$probeWindow = [IntPtr]::Zero) {
    if (!$CaptureDirectory) { return }
    if ($app.HasExited) { throw "Kazna closed before capturing $phase." }
    $hwnd = [WindowsWebView]::GetMainWindow($app, $false)
    if ($probeWindow -ne [IntPtr]::Zero -and $hwnd -ne $probeWindow) { throw 'The original test window changed.' }
    $bounds = [KaznaTest.WindowCapture+ClientBounds]::new()
    if (![KaznaTest.WindowCapture]::GetClientRect($hwnd, [ref]$bounds) -or $bounds.right -le 25 -or $bounds.bottom -le 25) {
        throw "Cannot capture client bounds for $phase."
    }
    $image = [Drawing.Bitmap]::new($bounds.right, $bounds.bottom)
    try {
        $timer = [Diagnostics.Stopwatch]::StartNew()
        do {
            $graphics = [Drawing.Graphics]::FromImage($image)
            try {
                $dc = $graphics.GetHdc()
                try { $captured = [KaznaTest.WindowCapture]::PrintWindow($hwnd, $dc, 3) }
                finally { $graphics.ReleaseHdc($dc) }
            } finally { $graphics.Dispose() }
            if ($probeWindow -ne [IntPtr]::Zero) {
                if (!$captured) { throw "PrintWindow failed at $phase." }
                $image.Save((Join-Path $CaptureDirectory "$phase.png"), [Drawing.Imaging.ImageFormat]::Png)
                return (Test-OnboardingFrame $image)
            }
            if ($captured -and ($phase -eq 'failure' -or (Test-OnboardingFrame $image))) {
                $image.Save((Join-Path $CaptureDirectory "$phase.png"), [Drawing.Imaging.ImageFormat]::Png)
                return
            }
            if ($phase -eq 'failure') { return }
            Start-Sleep -Milliseconds 200
        } while ($timer.Elapsed.TotalSeconds -lt 15)
        throw "No painted first-run screen with matching client edges at $phase."
    } finally { $image.Dispose() }
}

function Write-StartupMarkers([string]$phase) {
    Write-Host "SQLite startup markers at $phase"
    try {
        $helper = Join-Path $PSScriptRoot 'probe-webview-startup.py'
        & python -B $helper (Join-Path $profileDir 'budget.db')
        if ($LASTEXITCODE -ne 0) { Write-Warning "Marker helper exited $LASTEXITCODE." }
    } catch { Write-Warning "Startup markers unavailable: $_" }
}

function Test-ProbePhase($app, [IntPtr]$window, [string]$phase) {
    $detail = ''
    $aligned = [WindowsWebView]::ProbeSurface($app, $window, [ref]$detail)
    $painted = Save-ClientImage $app "probe-$phase" $window
    Write-Host "Probe $phase | PID=$($app.Id) HWND=$window aligned=$aligned painted=$painted $detail"
    return ($aligned -and $painted)
}

function Invoke-StartupProbe($app) {
    $window = [WindowsWebView]::GetMainWindow($app, $false)
    if (Test-ProbePhase $app $window 'after-failure-capture') { return }
    Write-Host 'Probe action: wait 3 seconds.'
    Start-Sleep -Seconds 3
    if (Test-ProbePhase $app $window 'after-wait') { return }
    Write-Host 'Probe action: post WM_NULL to the same main window three times at 250ms intervals.'
    for ($n = 0; $n -lt 3; $n++) {
        [WindowsWebView]::PostProbeWake($app, $window)
        Start-Sleep -Milliseconds 250
    }
    if (Test-ProbePhase $app $window 'after-wm-null') { return }
    $request = [WindowsWebView]::PostProbeResize($app, $window)
    Write-Host "Probe action: resize the same main window ($request), then wait 1 second."
    Start-Sleep -Seconds 1
    $null = Test-ProbePhase $app $window 'after-resize'
}

function Write-WebViewDiagnostics($app) {
    $clientKey = 'Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
    $registered = foreach ($root in 'HKLM:\SOFTWARE\WOW6432Node', 'HKLM:\SOFTWARE', 'HKCU:\SOFTWARE') {
        Get-ItemPropertyValue -LiteralPath "$root\$clientKey" -Name pv -ErrorAction SilentlyContinue
    }
    if (!$registered) { $registered = 'unknown' }
    Write-Warning "Registered WebView2 version(s): $($registered -join ', ')."
    $tree = @{}
    foreach ($proc in (Get-CimInstance Win32_Process -Property Name,ProcessId,ParentProcessId,CreationDate)) {
        $tree[[int]$proc.ProcessId] = $proc
    }
    $children = foreach ($edge in $tree.Values) {
        if ($edge.Name -ne 'msedgewebview2.exe') { continue }
        $node = $edge
        while ($parent = $tree[[int]$node.ParentProcessId]) {
            if ($parent.ProcessId -eq $node.ProcessId -or $parent.CreationDate -gt $node.CreationDate) { break }
            if ($parent.ProcessId -eq $app.Id) {
                $version = (Get-Process -Id $edge.ProcessId -ErrorAction SilentlyContinue).ProductVersion
                if (!$version) { $version = 'unknown' }
                "PID $($edge.ProcessId) (version $version)"
                break
            }
            $node = $parent
        }
    }
    if (!$children) { $children = 'none' }
    Write-Warning "Live msedgewebview2 descendants: $($children -join ', ')."
}

$info = [Diagnostics.ProcessStartInfo]::new($exe)
$info.UseShellExecute = $false
$info.WorkingDirectory = Split-Path -Parent $exe
$info.EnvironmentVariables['PTREASURY_DATA_DIR'] = $profileDir
$info.EnvironmentVariables['PTREASURY_VAULT_DIR'] = Join-Path $profileDir 'vault'
$info.EnvironmentVariables['WEBVIEW2_USER_DATA_FOLDER'] = Join-Path $profileDir 'webview'
$info.EnvironmentVariables.Remove('WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS')
$process = [Diagnostics.Process]::Start($info)
$stage = 'initial geometry'
$layoutFailed = $false
try {
    # The Chromium child can appear after the native window, especially on a fresh runner.
    $deadline = [Diagnostics.Stopwatch]::StartNew()
    do {
        if ($process.HasExited) { throw "Kazna exited during startup (code $($process.ExitCode))." }
        try {
            $initial = [WindowsWebView]::MeasureOrResize($process, 0, 0)
            break
        } catch {
            if ($deadline.Elapsed.TotalSeconds -ge 30) { throw }
            Start-Sleep -Milliseconds 250
        }
    } while ($true)
    Write-Output "Initial client and WebView aligned: $($initial[0]) x $($initial[1]) DIPs."
    $stage = 'initial image'
    Save-ClientImage $process 'initial'
    if ($ProbeStartup) { Write-StartupMarkers 'healthy initial frame' }
    $stage = 'resized geometry'
    $small = [WindowsWebView]::MeasureOrResize($process, 1120, 720)
    Write-Output "Resized client and WebView aligned: $($small[0]) x $($small[1]) DIPs."
    $stage = 'resized image'
    Save-ClientImage $process 'resized'
    $stage = 'restored geometry'
    $restored = [WindowsWebView]::MeasureOrResize($process, $initial[0], $initial[1])
    Write-Output "Restored client and WebView aligned: $($restored[0]) x $($restored[1]) DIPs."
    $stage = 'restored image'
    Save-ClientImage $process 'restored'
} catch {
    $layoutFailed = $true
    Write-Warning "Failed at $stage after $($deadline.ElapsedMilliseconds) ms (Kazna PID $($process.Id))."
    $probeFailure = $ProbeStartup -and $stage -in 'initial geometry', 'initial image'
    if ($probeFailure) { Write-StartupMarkers "$stage failure" }
    try { Write-WebViewDiagnostics $process } catch { Write-Warning 'WebView2 diagnostics unavailable.' }
    try { Save-ClientImage $process 'failure' } catch { Write-Warning "Could not capture failure: $_" }
    if ($probeFailure -and !$process.HasExited) {
        try { Invoke-StartupProbe $process } catch { Write-Warning "Startup probe incomplete: $_" }
    }
    throw
} finally {
    try {
        if (!$process.HasExited) {
            try { [WindowsWebView]::CloseMain($process) } catch { Write-Warning "Could not close the main window: $_" }
            if (!$process.WaitForExit(5000)) {
                $process.Kill()
                $process.WaitForExit()
            }
        }
    } catch {
        if (!$layoutFailed) { throw }
        Write-Warning "Could not stop Kazna PID $($process.Id): $_"
    } finally { $process.Dispose() }
}

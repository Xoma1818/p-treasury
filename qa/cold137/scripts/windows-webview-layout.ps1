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
[System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential)]
public struct ClientPoint { public int x, y; }
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern bool ClientToScreen(System.IntPtr hwnd, ref ClientPoint point);
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern System.IntPtr GetForegroundWindow();
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern System.IntPtr WindowFromPoint(ClientPoint point);
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern System.IntPtr GetAncestor(System.IntPtr window, uint flags);
'@
}

function Test-OnboardingFrame([Drawing.Bitmap]$image) {
    # The fresh profile shows a centered card on a solid background in both themes.
    # A blank frame has no card. A displaced WebView exposes a different background at one edge.
    $background = $image.GetPixel(12, 12).ToArgb()
    foreach ($x in @(12, ($image.Width - 13))) {
        foreach ($y in @(12, ($image.Height - 13))) {
            if ($image.GetPixel($x, $y).ToArgb() -ne $background) { return $false }
        }
    }
    $colors = [Collections.Generic.HashSet[int]]::new()
    for ($y = 12; $y -lt $image.Height; $y += 9) {
        for ($x = 12; $x -lt $image.Width; $x += 9) {
            $null = $colors.Add($image.GetPixel($x, $y).ToArgb())
            if ($colors.Count -ge 8) { return $true }
        }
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

function Test-FirstRunForm([Drawing.Bitmap]$bitmap) {
    # Standard dark first-run form: panel, fields and accent button. The logo splash lacks this combination.
    $panel=0; $field=0; $accent=0; $samples=0
    for ($y=2; $y -lt $bitmap.Height; $y+=5) {
        for ($x=2; $x -lt $bitmap.Width; $x+=5) {
            $rgb = $bitmap.GetPixel($x,$y).ToArgb() -band 0xFFFFFF
            if ($rgb -eq 0x192A30) { $panel++ }
            if ($rgb -eq 0x20363D) { $field++ }
            if ($rgb -eq 0x9EDBE4) { $accent++ }
            $samples++
        }
    }
    return $panel -gt $samples / 25 -and $field -gt $samples / 50 -and $accent -ge 15
}

function Save-VisibleClient($app, [string]$phase, [switch]$Required) {
    try {
        $handle = [WindowsWebView]::GetMainWindow($app, $false)
        $bounds = [KaznaTest.WindowCapture+ClientBounds]::new()
        $origin = [KaznaTest.WindowCapture+ClientPoint]::new()
        if (![KaznaTest.WindowCapture]::GetClientRect($handle,[ref]$bounds) -or
            ![KaznaTest.WindowCapture]::ClientToScreen($handle,[ref]$origin)) { throw 'Client geometry unavailable.' }
        Add-Type -AssemblyName System.Windows.Forms
        $client = [Drawing.Rectangle]::new($origin.x,$origin.y,$bounds.right,$bounds.bottom)
        $screen = [Windows.Forms.SystemInformation]::VirtualScreen
        $region = [Drawing.Rectangle]::Intersect($client,$screen)
        if ($region.Width -lt 320 -or $region.Height -lt 250) { throw 'Visible client area is too small.' }
        $point = [KaznaTest.WindowCapture+ClientPoint]::new()
        $point.x = $region.X + [int]($region.Width / 2)
        $point.y = $region.Y + [int]($region.Height / 2)
        $watch = [Diagnostics.Stopwatch]::StartNew()
        $bitmap = [Drawing.Bitmap]::new($region.Width,$region.Height)
        try {
            do {
                $foreground = [KaznaTest.WindowCapture]::GetForegroundWindow() -eq $handle
                $centerOwned = [KaznaTest.WindowCapture]::GetAncestor([KaznaTest.WindowCapture]::WindowFromPoint($point),2) -eq $handle
                if ($foreground -and $centerOwned) {
                    $graphics = [Drawing.Graphics]::FromImage($bitmap)
                    try { $graphics.CopyFromScreen($region.Location,[Drawing.Point]::Empty,$region.Size) }
                    finally { $graphics.Dispose() }
                    $painted = Test-FirstRunForm $bitmap
                    if ($painted -or !$Required -or $watch.Elapsed.TotalSeconds -ge 15) {
                        $atMs = $launchClock.ElapsedMilliseconds
                        $bitmap.Save((Join-Path $CaptureDirectory "desktop-$phase.png"),[Drawing.Imaging.ImageFormat]::Png)
                        [ordered]@{ osCapture='CopyFromScreen'; phase=$phase; painted=$painted; captureMs=$atMs; pid=$app.Id;
                            foregroundOwned=$foreground; centerBelongsToWindow=$centerOwned; client=$client.ToString();
                            screen=$screen.ToString(); capturedRect=$region.ToString() } | ConvertTo-Json |
                            Set-Content -Encoding utf8 -LiteralPath (Join-Path $CaptureDirectory "desktop-$phase.json")
                        if (!$painted -and $Required) { throw 'Visible desktop had no accepted first-run frame within 15 s after geometry.' }
                        return
                    }
                }
                if (!$Required) { break }
                Start-Sleep -Milliseconds 180
            } while ($watch.Elapsed.TotalSeconds -le 15.5)
            throw 'Could not capture the foreground and verify its owner.'
        } finally { $bitmap.Dispose() }
    } catch { if ($Required) {throw}; Write-Warning "Visible capture $phase unavailable: $_" }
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
$launchClock = [Diagnostics.Stopwatch]::StartNew()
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
    $stage = 'visible desktop initial frame'
    Save-VisibleClient $process 'initial' -Required
    $stage = 'initial image'
    Save-ClientImage $process 'initial'
    Write-Host "First accepted frame captured at $($launchClock.ElapsedMilliseconds) ms from launch."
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
    Save-VisibleClient $process 'failure'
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

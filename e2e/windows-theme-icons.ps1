# Observe the live HWND and the shell-rendered icon of an isolated Windows shortcut.
param(
    [Parameter(Mandatory)][string]$DataDir,
    [Parameter(Mandatory)][string]$AppPath,
    [switch]$CreateLinks,
    [switch]$SetLegacyIcon,
    [int]$AppPid,
    [string]$Variant,
    [string]$Label,
    [string]$TileColor,
    [string]$MarkColor
)
$ErrorActionPreference = 'Stop'
$links = New-Object -ComObject WScript.Shell
$desktop = Join-Path $DataDir 'Desktop/Kazna.lnk'
$programs = Join-Path $DataDir 'Programs/Kazna.lnk'
$custom = "$env:SystemRoot\System32\shell32.dll,4"
$description = 'Kazna theme QA'
$arguments = '--data-dir="' + $DataDir + '"'
if ($CreateLinks) {
    foreach ($path in $desktop, $programs) {
        New-Item -ItemType Directory -Path (Split-Path $path) -ErrorAction Stop | Out-Null
        $link = $links.CreateShortcut($path)
        $link.TargetPath = $AppPath
        $link.Arguments = $arguments
        $link.Description = $description
        if ($path -eq $programs) { $link.IconLocation = $custom }
        $link.Save()
    }
    return
}
if ($SetLegacyIcon) {
    # NSIS 0.49.0 sets this location in the installed Desktop shortcut.
    $oldIcon = Join-Path (Split-Path $AppPath) 'kazna-fold.ico'
    $link = $links.CreateShortcut($desktop)
    if ($link.TargetPath -ne $AppPath -or !(Test-Path -LiteralPath $oldIcon -PathType Leaf)) {
        throw 'The previous standard icon or the expected test target is missing.'
    }
    $link.IconLocation = "$oldIcon,0"
    $link.Save()
    if ($links.CreateShortcut($desktop).IconLocation -ne "$oldIcon,0") { throw 'Could not stage the previous standard icon.' }
    return
}

Add-Type -Path (Join-Path $PSScriptRoot 'WindowsWebView.cs')
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class KaznaThemeIconProbe {
    [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)]
    struct FileInfo {
        public IntPtr icon; public int index; public uint attributes;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst=260)] public string display;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst=80)] public string type;
    }
    [DllImport("shell32", CharSet=CharSet.Unicode)] static extern IntPtr SHGetFileInfo(string path, uint attributes, out FileInfo info, uint size, uint flags);
    [DllImport("user32")] public static extern bool DestroyIcon(IntPtr icon);
    [DllImport("user32")] public static extern IntPtr SendMessageTimeout(IntPtr hwnd, uint message, IntPtr w, IntPtr l, uint flags, uint timeout, out IntPtr result);
    public static IntPtr ShellIcon(string path) {
        FileInfo info;
        if (SHGetFileInfo(path, 0, out info, (uint)Marshal.SizeOf(typeof(FileInfo)), 0x100) == IntPtr.Zero)
            throw new InvalidOperationException("SHGetFileInfo failed: " + path);
        return info.icon;
    }
}
'@

function Get-IconEvidence([IntPtr]$handle, [string]$name) {
    if ($handle -eq [IntPtr]::Zero) { throw "Empty $name HICON." }
    $icon = [Drawing.Icon]::FromHandle($handle)
    $bitmap = $icon.ToBitmap()
    try {
        $tile = [Convert]::ToInt32($TileColor, 16)
        $mark = [Convert]::ToInt32($MarkColor, 16)
        $tilePixels = 0
        $markPixels = 0
        for ($y = 0; $y -lt $bitmap.Height; $y++) {
            for ($x = 0; $x -lt $bitmap.Width; $x++) {
                $pixel = $bitmap.GetPixel($x, $y)
                if ($pixel.A -lt 250) { continue }
                $rgb = $pixel.ToArgb() -band 0xffffff
                if ($rgb -eq $tile) { $tilePixels++ }
                if ($rgb -eq $mark) { $markPixels++ }
            }
        }
        $total = $bitmap.Width * $bitmap.Height
        $path = Join-Path $DataDir "$Label-$name.png"
        $bitmap.Save($path, [Drawing.Imaging.ImageFormat]::Png)
        return @{ tile=$tilePixels; mark=$markPixels; pixels=$total; matches=($tilePixels -gt $total * 0.15 -and $markPixels -gt $total * 0.04) }
    } finally { $bitmap.Dispose(); $icon.Dispose() }
}

$app = Get-Process -Id $AppPid
try {
    if ($app.Path -ne $AppPath) { throw 'Window owner does not match the test binary.' }
    $hwnd = [WindowsWebView]::GetMainWindow($app)
    $iconPath = Join-Path $DataDir "appearance-icons/$Variant.ico"
    $deadline = [Diagnostics.Stopwatch]::StartNew()
    do {
        $link = $links.CreateShortcut($desktop)
        if ($link.TargetPath -ne $AppPath -or $link.Description -cne $description -or $link.Arguments -cne $arguments) {
            throw 'Desktop shortcut properties changed.'
        }
        $customLink = $links.CreateShortcut($programs)
        if ($customLink.IconLocation -ne $custom) { throw 'The custom icon changed.' }
        $observed = [ordered]@{ variant=$Variant; hwnd=$hwnd.ToInt64(); pid=$app.Id; location=$link.IconLocation }
        # 0 = ICON_SMALL (title bar); 1 = ICON_BIG (window switcher).
        foreach ($kind in 0, 1) {
            $name = @('title', 'window')[$kind]
            $windowIcon = [IntPtr]::Zero
            if ([KaznaThemeIconProbe]::SendMessageTimeout($hwnd, 0x7F, [IntPtr]$kind, [IntPtr]0, 2, 2000, [ref]$windowIcon) -eq [IntPtr]::Zero) {
                throw 'WM_GETICON timed out.'
            }
            if ($windowIcon -ne [IntPtr]::Zero) { $observed[$name] = Get-IconEvidence $windowIcon $name }
        }
        $shellIcon = [KaznaThemeIconProbe]::ShellIcon($desktop)
        try { $observed.desktopIcon = Get-IconEvidence $shellIcon 'desktop' }
        finally { [void][KaznaThemeIconProbe]::DestroyIcon($shellIcon) }
        if ($link.IconLocation -eq "$iconPath,0" -and $observed.title.matches -and $observed['window'].matches -and $observed.desktopIcon.matches) {
            $observed | ConvertTo-Json -Depth 3 -Compress
            return
        }
        Start-Sleep -Milliseconds 200
    } while ($deadline.Elapsed.TotalSeconds -lt 8)
    throw ("Unexpected icon pixels or shortcut location: " + ($observed | ConvertTo-Json -Depth 3 -Compress))
} finally { $app.Dispose() }

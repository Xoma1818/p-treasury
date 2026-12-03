param([Parameter(Mandatory)][string]$DataDir,[Parameter(Mandatory)][string]$AppPath,[Parameter(Mandatory)][int]$AppPid,[Parameter(Mandatory)][string]$Label,[Parameter(Mandatory)][string]$Variant,[Parameter(Mandatory)][string]$TileColor,[Parameter(Mandatory)][string]$MarkColor)
$ErrorActionPreference = 'Stop'
Add-Type -Path (Join-Path $PSScriptRoot '../../e2e/WindowsWebView.cs')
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

$process = Get-Process -Id $AppPid
if ($process.Path -ne $AppPath) { throw 'Unexpected window owner' }
$hwnd = [WindowsWebView]::GetMainWindow($process)
$iconPath = Join-Path (Join-Path $env:APPDATA 'app.kazna.desktop/appearance-icons') "$Variant.ico"
$original = Get-Content -LiteralPath (Join-Path (Split-Path $DataDir) 'original-links.json') -Raw -Encoding utf8 | ConvertFrom-Json
$shell = New-Object -ComObject WScript.Shell
$clock = [Diagnostics.Stopwatch]::StartNew()
do {
    $ok = $true
    $state = [ordered]@{variant=$Variant;label=$Label;pid=$AppPid;hwnd=$hwnd.ToInt64();tile=$TileColor;mark=$MarkColor}
    foreach ($index in 0,1) {
        $handle = [IntPtr]::Zero
        if ([KaznaThemeIconProbe]::SendMessageTimeout($hwnd,0x7F,[IntPtr]$index,[IntPtr]::Zero,2,2000,[ref]$handle) -eq [IntPtr]::Zero) { throw 'WM_GETICON timeout' }
        $key = @('title','window')[$index]
        if ($handle -eq [IntPtr]::Zero) {$ok=$false;continue}
        $state[$key] = Get-IconEvidence $handle $key
        $ok = $ok -and $state[$key].matches
    }
    foreach ($folder in 'DesktopDirectory','Programs') {
        $key = if ($folder -eq 'Programs') {'start'} else {'desktop'}
        $item = Join-Path ([Environment]::GetFolderPath($folder)) 'Kazna.lnk'
        if (!(Test-Path -LiteralPath $item -PathType Leaf)) { throw "Missing $key shortcut" }
        $link = $shell.CreateShortcut($item)
        if ($link.TargetPath -ne $AppPath -or $link.Arguments -ne $original.$folder.arguments) { throw "Changed target or arguments of $key" }
        $h = [KaznaThemeIconProbe]::ShellIcon($item)
        try { $state[$key] = Get-IconEvidence $h $key } finally {[void][KaznaThemeIconProbe]::DestroyIcon($h)}
        $state[$key].location = $link.IconLocation
        $ok = $ok -and $state[$key].matches -and ($link.IconLocation -eq "$iconPath,0")
    }
    if ($ok) { $state | ConvertTo-Json -Depth 4 -Compress; return }
    Start-Sleep -Milliseconds 250
} while ($clock.Elapsed.TotalSeconds -lt 15)
throw ("Expected live title, window and both shell links to match the selected logo: " + ($state | ConvertTo-Json -Depth 4 -Compress))

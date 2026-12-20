# Windows PowerShell, called only by check-native-import.mjs.
# All actions target the file picker in the test process. No global input or clipboard.
param(
    [Parameter(Mandatory)][int]$AppId,
    [Parameter(Mandatory)][int]$RunnerId,
    [Parameter(Mandatory)][string]$AppPath,
    [Parameter(Mandatory)][string]$DataDir,
    [switch]$Cancel
)
$ErrorActionPreference = 'Stop'
$file = Join-Path $DataDir 'native-preview.csv'
if ((Split-Path $DataDir -Leaf) -notlike 'kazna-picker-*' -or !(Test-Path -LiteralPath $file -PathType Leaf)) {
    throw 'Expected the synthetic CSV in an isolated test directory.'
}
$app = Get-Process -Id $AppId
$null = $app.Handle
$process = Get-CimInstance Win32_Process -Filter "ProcessId=$AppId"
$driver = Get-CimInstance Win32_Process -Filter "ProcessId=$($process.ParentProcessId)"
if ($app.Path -ne $AppPath -or $app.HasExited -or
    !$process.CommandLine.Replace('"', '').Contains("--data-dir=$DataDir") -or
    $driver.Name -ne 'msedgedriver.exe' -or $driver.ParentProcessId -ne $RunnerId -or
    $driver.CreationDate -gt $process.CreationDate) {
    throw 'This is not the application launched by our WebDriver session.'
}

Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
public static class TestPicker {
    private delegate bool Visit(IntPtr hwnd, IntPtr data);
    [DllImport("user32")] private static extern bool EnumThreadWindows(int tid, Visit cb, IntPtr arg);
    [DllImport("user32")] private static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32")] private static extern int GetWindowThreadProcessId(IntPtr hwnd, out int pid);
    [DllImport("user32", CharSet=CharSet.Unicode)] private static extern int GetClassName(IntPtr hwnd, StringBuilder cls, int size);
    [DllImport("user32")] private static extern bool EnumChildWindows(IntPtr hwnd, Visit cb, IntPtr arg);
    [DllImport("user32")] private static extern int GetDlgCtrlID(IntPtr hwnd);
    [DllImport("user32")] private static extern bool IsWindowEnabled(IntPtr hwnd);
    [DllImport("user32", CharSet=CharSet.Unicode)] private static extern IntPtr SendMessageTimeout(IntPtr hwnd, uint msg, IntPtr wp, string lp, uint flags, uint timeout, out IntPtr result);
    public static IntPtr Control(IntPtr parent, int appId, int id, string className) {
        var list = new List<IntPtr>();
        EnumChildWindows(parent, delegate(IntPtr hwnd,IntPtr ignored) {
            var name = new StringBuilder(64);
            int pid;
            GetWindowThreadProcessId(hwnd, out pid);
            if(pid == appId && GetDlgCtrlID(hwnd) == id && IsWindowVisible(hwnd) &&
                GetClassName(hwnd, name, 64) > 0 && name.ToString() == className) list.Add(hwnd);
            return true;
        }, IntPtr.Zero);
        if(list.Count > 1) throw new InvalidOperationException("Ambiguous test control.");
        return list.Count == 1 && IsWindowEnabled(list[0]) ? list[0] : IntPtr.Zero;
    }
    public static void Choose(IntPtr dialog, int pid, string file, bool cancel) {
        IntPtr edit = Control(dialog,pid,1148,"Edit");
        IntPtr action = Control(dialog,pid,cancel ? 2 : 1,"Button");
        if(edit == IntPtr.Zero || action == IntPtr.Zero) throw new InvalidOperationException("Dialog changed.");
        IntPtr result;
        // WM_SETTEXT on the file name only, then BM_CLICK on the dialog button.
        if(!cancel && (SendMessageTimeout(edit, 12, IntPtr.Zero, file, 2, 3000, out result) == IntPtr.Zero ||
                         result == IntPtr.Zero)) throw new InvalidOperationException("Cannot fill file name.");
        if(SendMessageTimeout(action, 245, IntPtr.Zero, null, 2, 5000, out result) == IntPtr.Zero)
            throw new InvalidOperationException("Cannot invoke file picker button.");
    }
    public static IntPtr[] Dialogs(Process app) {
        app.Refresh();
        var matches = new List<IntPtr>();
        foreach (ProcessThread thread in app.Threads)
            EnumThreadWindows(thread.Id, delegate(IntPtr hwnd, IntPtr unused) {
                var name = new StringBuilder(32);
                int pid;
                GetWindowThreadProcessId(hwnd, out pid);
                if (pid == app.Id && IsWindowVisible(hwnd) && GetClassName(hwnd, name, 32) > 0 && name.ToString() == "#32770")
                    matches.Add(hwnd);
                return true;
            }, IntPtr.Zero);
        return matches.ToArray();
    }
}
'@
$timer = [Diagnostics.Stopwatch]::StartNew()
do {
    Start-Sleep -Milliseconds 100
    if ($app.HasExited) { throw 'Test application exited before selecting the file.' }
    $dialogs = [TestPicker]::Dialogs($app)
    if ($dialogs.Count -gt 1) { throw 'More than one dialog in the test application.' }
    if (!$dialogs.Count) { continue }
    $edit = [TestPicker]::Control($dialogs[0], $AppId, 1148, 'Edit')
    if ($edit -eq [IntPtr]::Zero) { continue }
    [TestPicker]::Choose($dialogs[0], $AppId, $file, [bool]$Cancel)
    do { Start-Sleep -Milliseconds 100 } until (![TestPicker]::Dialogs($app).Count -or $timer.Elapsed.TotalSeconds -ge 20)
    if ($app.HasExited -or [TestPicker]::Dialogs($app).Count) { throw 'Test dialog did not close normally.' }
    'OK'
    return
} while ($timer.Elapsed.TotalSeconds -lt 15)
throw 'The test file picker or its File name control did not appear.'

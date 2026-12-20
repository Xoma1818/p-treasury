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

Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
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
function Find-PickerControl($element, $id) {
    $condition = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, [string]$id)
    $element.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
}
$timer = [Diagnostics.Stopwatch]::StartNew()
do {
    Start-Sleep -Milliseconds 100
    if ($app.HasExited) { throw 'Test application exited before selecting the file.' }
    $dialogs = [TestPicker]::Dialogs($app)
    if ($dialogs.Count -gt 1) { throw 'More than one dialog in the test application.' }
    if (!$dialogs.Count) { continue }
    $dialog = [System.Windows.Automation.AutomationElement]::FromHandle($dialogs[0])
    if ($dialog.Current.ProcessId -ne $AppId) { throw 'File dialog changed ownership.' }
    $hostControl = Find-PickerControl $dialog 'FileNameControlHost'
    $edit = Find-PickerControl $dialog '1148'
    if ($hostControl -and $edit.Current.ControlType -ne [System.Windows.Automation.ControlType]::Edit) {
        $edit = $hostControl.FindFirst([System.Windows.Automation.TreeScope]::Descendants,
            [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty,
                [System.Windows.Automation.ControlType]::Edit))
    }
    $action = if ($Cancel) { '2' } else { '1' }
    $button = Find-PickerControl $dialog $action
    if (!$edit -or !$button -or !$button.Current.IsEnabled) { continue }
    if ($edit.Current.ControlType -ne [System.Windows.Automation.ControlType]::Edit -or
        $button.Current.ControlType -ne [System.Windows.Automation.ControlType]::Button -or
        $edit.Current.ProcessId -ne $AppId -or $button.Current.ProcessId -ne $AppId -or $app.HasExited) {
        throw 'Unexpected controls in test dialog.'
    }
    if (!$Cancel) {
        $value = $edit.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
        $value.SetValue($file)
        if ($value.Current.Value -ne $file) { throw 'The file name was not accepted.' }
    }
    $button.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
    do { Start-Sleep -Milliseconds 100 } until (![TestPicker]::Dialogs($app).Count -or $timer.Elapsed.TotalSeconds -ge 20)
    if ($app.HasExited -or [TestPicker]::Dialogs($app).Count) { throw 'Test dialog did not close normally.' }
    'OK'
    return
} while ($timer.Elapsed.TotalSeconds -lt 15)
throw 'The test file picker or its File name control did not appear.'

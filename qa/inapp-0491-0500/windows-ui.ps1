param([string]$QaDir,[string]$Evidence,[string]$Exe,[int]$OwnerId,[string]$Phase)
$ErrorActionPreference='Stop'
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes,System.Windows.Forms,System.Drawing
Add-Type -Path (Join-Path $QaDir '../../e2e/WindowsWebView.cs')
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class KaznaCaptionQA {
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd,IntPtr dc,uint flags);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x,int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags,uint x,uint y,uint data,UIntPtr extra);
}
'@
$e=[Windows.Automation.AutomationElement]
$scope=[Windows.Automation.TreeScope]::Descendants
$process=Get-Process -Id $OwnerId
$hwnd=[IntPtr]::Zero
for($i=0;$i -lt 150 -and !$hwnd.ToInt64();$i++){try{$hwnd=[WindowsWebView]::GetMainWindow($process)}catch{}; if(!$hwnd.ToInt64()){Start-Sleep -Milliseconds 180}}
if(!$hwnd.ToInt64()){throw 'Kazna window not found'}
$root=$e::FromHandle($hwnd)
[void][KaznaCaptionQA]::SetForegroundWindow($hwnd)
$paletteNames=@{petrol='Петроль и фарфор';plum='Слива и шампань';cobalt='Кобальт и мел'}
$themes=@{light='Светлая';dark='Тёмная'}
$data=Join-Path $Evidence 'icons'
[void][IO.Directory]::CreateDirectory($data)
function Find-Element($title,$role){
    $condName=[Windows.Automation.PropertyCondition]::new($e::NameProperty,$title)
    $condType=[Windows.Automation.PropertyCondition]::new($e::ControlTypeProperty,$role)
    $all=$root.FindAll($scope,[Windows.Automation.AndCondition]::new($condName,$condType))
    foreach($el in $all){if($el.Current.IsEnabled){return $el}}
}
function Wait-Ui($read){
    $timer=[Diagnostics.Stopwatch]::StartNew()
    do { $v=& $read;if($null -ne $v){return $v};Start-Sleep -Milliseconds 150 }while($timer.Elapsed.TotalSeconds -lt 11)
    throw "Unresolved UIA element: $read"
}
function Activate($el){
    $pattern=$null
    if($el.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern,[ref]$pattern)){$pattern.Invoke();return}
    if($el.TryGetCurrentPattern([Windows.Automation.SelectionItemPattern]::Pattern,[ref]$pattern)){$pattern.Select();return}
    $el.SetFocus();[System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
}
function Current-Value($el){
    $pattern=$null
    if($el.TryGetCurrentPattern([Windows.Automation.ValuePattern]::Pattern,[ref]$pattern)){return [string]$pattern.Current.Value}
    if($el.TryGetCurrentPattern([Windows.Automation.SelectionPattern]::Pattern,[ref]$pattern)){
        $selected=@($pattern.Current.GetSelection());if($selected.Count){return [string]$selected[0].Current.Name}
    }
    return ''
}
function Real-Click($el){
    $pt=$el.GetClickablePoint()
    if(![KaznaCaptionQA]::SetCursorPos([int]$pt.X,[int]$pt.Y)){throw 'Cannot place cursor on the control'}
    [KaznaCaptionQA]::mouse_event(2,0,0,0,[UIntPtr]::Zero)
    Start-Sleep -Milliseconds 55
    [KaznaCaptionQA]::mouse_event(4,0,0,0,[UIntPtr]::Zero)
}
function Select-Setting($label,$choice,$index){
    $el=Wait-Ui {Find-Element $label ([Windows.Automation.ControlType]::ComboBox)}
    $initial=Current-Value $el
    if($initial -eq $choice){return}
    $el.SetFocus()
    for($attempt=0;$attempt -lt 4;$attempt++){
        $expand=$null
        if(!$el.TryGetCurrentPattern([Windows.Automation.ExpandCollapsePattern]::Pattern,[ref]$expand)){throw "Missing choice list for $label"}
        $item=Find-Element $choice ([Windows.Automation.ControlType]::ListItem)
        if(!$item){
            try{$expand.Expand()}catch{Write-Host "Open $label from $($expand.Current.ExpandCollapseState): $_"}
            for($i=0;$i -lt 8 -and !$item;$i++){$item=Find-Element $choice ([Windows.Automation.ControlType]::ListItem);if(!$item){Start-Sleep -Milliseconds 100}}
        }
        if(!$item){
            try{Real-Click $el}catch{[System.Windows.Forms.SendKeys]::SendWait('%{DOWN}')}
            for($i=0;$i -lt 8 -and !$item;$i++){$item=Find-Element $choice ([Windows.Automation.ControlType]::ListItem);if(!$item){Start-Sleep -Milliseconds 100}}
        }
        if($item){
            try{Real-Click $item;Write-Host "Clicked $choice"}catch{
                Activate $item
                [System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
                Write-Host "Confirmed $choice with Enter"
            }
            Start-Sleep -Milliseconds 300
            $observed=Current-Value $el
            Write-Host "$label '$initial' -> '$observed' (expected '$choice', attempt $attempt)"
            if($observed -eq $choice){return}
        }
        try{$expand.Collapse()}catch{}
        $el=Find-Element $label ([Windows.Automation.ControlType]::ComboBox)
        $el.SetFocus()
        [System.Windows.Forms.SendKeys]::SendWait('{HOME}')
        for($i=0;$i -lt $index;$i++){[System.Windows.Forms.SendKeys]::SendWait('{DOWN}')}
        [System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
        Start-Sleep -Milliseconds 250
        if((Current-Value $el) -eq $choice){return}
    }
    throw "Could not select $label $choice"
}
$css=Get-Content -Raw -Encoding utf8 -LiteralPath (Join-Path $QaDir '../../src/graphite.css')
$colors=@{}
foreach($rule in [regex]::Matches($css,'(?m)^(:root[^\n{]*)\{([^}]+)\}')){
    $tile=[regex]::Match($rule.Groups[2].Value,'--palette-accent:\s*#([0-9a-fA-F]{6})\s*;')
    $mark=[regex]::Match($rule.Groups[2].Value,'--palette-on-accent:\s*#([0-9a-fA-F]{6})\s*;')
    if($tile.Success -and $mark.Success){$colors[$rule.Groups[1].Value.Trim()]=@($tile.Groups[1].Value,$mark.Groups[1].Value)}
}
$states=[Collections.Generic.List[object]]::new()
function Capture($label){
    $b=$root.Current.BoundingRectangle
    if($b.Width -lt 5 -or $b.Height -lt 5 -or $b.Width -gt 4000 -or $b.Height -gt 2500){return}
    $bmp=[Drawing.Bitmap]::new([int]$b.Width,[int]$b.Height)
    try{
        $graphics=[Drawing.Graphics]::FromImage($bmp)
        try{
            $dc=$graphics.GetHdc()
            try{$ok=[KaznaCaptionQA]::PrintWindow($hwnd,$dc,2)}finally{$graphics.ReleaseHdc($dc)}
        }finally{$graphics.Dispose()}
        if($ok){$bmp.Save((Join-Path $data "$label-view.png"),[Drawing.Imaging.ImageFormat]::Png)}
    }finally{$bmp.Dispose()}
}
function Observe($palette,$mode,$label){
    $selector=':root'
    if($palette -ne 'petrol'){$selector+='[data-palette="'+$palette+'"]'}
    if($mode -eq 'dark'){$selector+='[data-theme="dark"]'}
    $colorsFor=$colors[$selector];if(!$colorsFor){throw "Absent palette $selector"}
    # Start a fresh probe process so shell caching within this tool cannot hide a change.
    $observed=& powershell.exe -NoProfile -NonInteractive -ExecutionPolicy RemoteSigned -File (Join-Path $QaDir 'probe.ps1') -DataDir $data -AppPath $Exe -AppPid $OwnerId -Label $label -Variant "$palette-$mode" -TileColor $colorsFor[0] -MarkColor $colorsFor[1]
    if($LASTEXITCODE){throw "Pixel check failed for $label"}
    $states.Add(($observed|ConvertFrom-Json))
    Capture $label
    ConvertTo-Json -Depth 5 -InputObject @($states.ToArray()) | Set-Content (Join-Path $Evidence "observations-$Phase.json") -Encoding utf8
    Write-Host "$label - confirmed four native icon surfaces"
}
try{
    $null=Wait-Ui {Find-Element 'Настройки' ([Windows.Automation.ControlType]::Button)}
    if($Phase -eq 'persist'){Observe 'cobalt' 'dark' 'restart-cobalt-dark'; return}
    Activate (Find-Element 'Настройки' ([Windows.Automation.ControlType]::Button))
    $tab=Wait-Ui {Find-Element 'Оформление и Главная' ([Windows.Automation.ControlType]::TabItem)}
    Activate $tab
    $n=0
    foreach($palette in 'petrol','plum','cobalt'){
        Select-Setting 'Палитра' $paletteNames[$palette] $n
        $m=0
        foreach($mode in 'light','dark'){
            Select-Setting 'Тема' $themes[$mode] $m
            Observe $palette $mode "$palette-$mode"
            $m++
        }
        $n++
    }
    if(@($states.ToArray() | ForEach-Object tile | Sort-Object -Unique).Count -ne 6) {throw 'Expected six distinct colours'}
}catch{
    Capture 'ui-diagnostic'
    $scopeAll=$root.FindAll($scope,[Windows.Automation.Condition]::TrueCondition)
    @($scopeAll|ForEach-Object{[ordered]@{name=$_.Current.Name;role=$_.Current.ControlType.ProgrammaticName;id=$_.Current.AutomationId}}) |
      ConvertTo-Json -Depth 3 | Set-Content (Join-Path $Evidence 'ui-diagnostic.json') -Encoding utf8
    throw
}

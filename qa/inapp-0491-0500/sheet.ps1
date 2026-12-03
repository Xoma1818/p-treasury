param([Parameter(Mandatory)][string]$Evidence)
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing
$tiles=Join-Path $Evidence 'icons'
$sheet=[Drawing.Bitmap]::new(748,424)
$canvas=[Drawing.Graphics]::FromImage($sheet)
$regular=[Drawing.Font]::new('Segoe UI',11)
$title=[Drawing.Font]::new('Segoe UI',15,[Drawing.FontStyle]::Bold)
$main=[Drawing.SolidBrush]::new([Drawing.ColorTranslator]::FromHtml('#1d343a'))
$bright=[Drawing.SolidBrush]::new([Drawing.ColorTranslator]::FromHtml('#f5f7f9'))
$dark=[Drawing.SolidBrush]::new([Drawing.ColorTranslator]::FromHtml('#233238'))
try {
    $canvas.Clear([Drawing.ColorTranslator]::FromHtml('#f4f6f7'))
    $canvas.TextRenderingHint=[Drawing.Text.TextRenderingHint]::ClearTypeGridFit
    $canvas.DrawString('Kazna 0.50.0 в Windows 11',$title,$main,20,12)
    $columns=@(260,390,525,645)
    $heads=@('Заголовок','Окно','Рабочий стол','Пуск')
    foreach($c in 0..3){$canvas.DrawString($heads[$c],$regular,$main,$columns[$c]-8,55)}
    $row=0
    foreach($palette in 'petrol','plum','cobalt') {
        $name=@{petrol='Петроль и фарфор';plum='Слива и шампань';cobalt='Кобальт и мел'}[$palette]
        foreach($mode in 'light','dark') {
            $y=86+$row*55
            $ink=$main
            if($mode -eq 'dark'){$canvas.FillRectangle($dark,0,$y,748,55);$ink=$bright}
            $theme=if($mode -eq 'dark'){'тёмная'}else{'светлая'}
            $canvas.DrawString($name,$regular,$ink,20,$y+5)
            $canvas.DrawString($theme,$regular,$ink,20,$y+27)
            $c=0
            foreach($kind in 'title','window','desktop','start'){
                $img=[Drawing.Image]::FromFile((Join-Path $tiles "$palette-$mode-$kind.png"))
                try{$canvas.DrawImage($img,[Drawing.Rectangle]::new($columns[$c],$y+10,32,32))}
                finally{$img.Dispose()}
                $c++
            }
            $row++
        }
    }
    $sheet.Save((Join-Path $Evidence 'installed-theme-icons.png'),[Drawing.Imaging.ImageFormat]::Png)
} finally {$regular.Dispose();$title.Dispose();$main.Dispose();$bright.Dispose();$dark.Dispose();$canvas.Dispose();$sheet.Dispose()}

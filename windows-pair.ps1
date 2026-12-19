$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
[System.Windows.Forms.Application]::EnableVisualStyles()
$view = [Console]::ReadLine() | ConvertFrom-Json
$n = $view.rows.Count
if ($n -lt 21 -or $n -gt 65 -or $view.pin -notmatch '^[0-9]{6}$') { exit 1 }
$scale = [int][Math]::Floor(340 / ($n + 8))
$side = ($n + 8) * $scale
$bitmap = [System.Drawing.Bitmap]::new($side, $side)
$graphics = [System.Drawing.Graphics]::FromImage($bitmap)
$graphics.Clear([System.Drawing.Color]::White)
for ($y = 0; $y -lt $n; $y++) {
    for ($x = 0; $x -lt $n; $x++) {
        if ($view.rows[$y][$x] -eq '1') {
            $graphics.FillRectangle([System.Drawing.Brushes]::Black, ($x+4)*$scale, ($y+4)*$scale, $scale, $scale)
        }
    }
}
$graphics.Dispose()
$window = [System.Windows.Forms.Form]::new()
$window.Text = '剪桥 · 配对 iPhone'
$window.StartPosition = 'CenterScreen'
$window.FormBorderStyle = 'FixedDialog'
$window.MaximizeBox = $false
$window.BackColor = [System.Drawing.Color]::White
$window.ClientSize = [System.Drawing.Size]::new(400, 508)
function Add-PairLabel([int]$top, [int]$height, [int]$size, [string]$text) {
    $label = [System.Windows.Forms.Label]::new()
    $label.SetBounds(0, $top, 400, $height)
    $label.TextAlign = 'MiddleCenter'
    $label.Font = [System.Drawing.Font]::new('Microsoft YaHei UI', $size, [System.Drawing.FontStyle]::Regular, [System.Drawing.GraphicsUnit]::Pixel)
    $label.ForeColor = [System.Drawing.Color]::FromArgb(8,105,93)
    $label.Text = $text
    $window.Controls.Add($label)
    return $label
}
$title = Add-PairLabel 10 44 21 '用 iPhone 相机扫码'
$picture = [System.Windows.Forms.PictureBox]::new()
$picture.SetBounds(30, 54, 340, 340)
$picture.SizeMode = 'CenterImage'
$picture.Image = $bitmap
$window.Controls.Add($picture)
$code = Add-PairLabel 394 48 27 ('确认码   ' + $view.pin)
$countdown = Add-PairLabel 444 42 15 ''
$timer = [System.Windows.Forms.Timer]::new()
$timer.Interval = 250
$update = {
    $left = [Math]::Ceiling(($view.deadline - [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()) / 1000)
    if ($left -le 0) { $window.Close(); return }
    $countdown.Text = "剩余 $left 秒  ·  请勿截图或分享"
}
$timer.Add_Tick($update)
$window.Add_Shown($update)
$timer.Start()
try { [void]$window.ShowDialog() }
finally { $timer.Dispose(); $window.Dispose(); $bitmap.Dispose() }

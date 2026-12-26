# Draws the app icon into a file: tools/icon.ps1 <file.ico>
param([Parameter(Mandatory)][string]$Path)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing

# The exe holds no icon. This is the one from `icon` in src/app.rs, on its grid of 32.
function New-IconPicture([int]$Size) {
    $bitmap = [Drawing.Bitmap]::new($Size, $Size)
    $g = [Drawing.Graphics]::FromImage($bitmap)
    $g.SmoothingMode = 'AntiAlias'
    $g.ScaleTransform($Size / 32, $Size / 32)
    $square = [Drawing.Drawing2D.GraphicsPath]::new()
    $square.AddArc(1, 1, 14, 14, 180, 90)
    $square.AddArc(17, 1, 14, 14, 270, 90)
    $square.AddArc(17, 17, 14, 14, 0, 90)
    $square.AddArc(1, 17, 14, 14, 90, 90)
    $square.CloseFigure()
    $g.FillPath([Drawing.SolidBrush]::new([Drawing.Color]::FromArgb(14, 90, 94)), $square)
    $pen = [Drawing.Pen]::new([Drawing.Color]::White, 4)
    $pen.StartCap = $pen.EndCap = $pen.LineJoin = 'Round'
    $g.DrawLines($pen, [Drawing.PointF[]]@([Drawing.PointF]::new(9, 16.5), [Drawing.PointF]::new(14, 21.5), [Drawing.PointF]::new(23, 11)))
    $g.Dispose()
    $png = [IO.MemoryStream]::new()
    $bitmap.Save($png, [Drawing.Imaging.ImageFormat]::Png)
    $bitmap.Dispose()
    , $png.ToArray()
}
$sizes = 16, 32, 48, 256
$pictures = foreach ($size in $sizes) { , (New-IconPicture $size) }
$file = [IO.BinaryWriter]::new([IO.File]::Create($Path))
foreach ($n in 0, 1, $sizes.Count) { $file.Write([uint16]$n) }
$offset = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
    $side = [byte]($sizes[$i] % 256)   # 0 means 256
    foreach ($b in $side, $side, 0, 0) { $file.Write([byte]$b) }
    foreach ($n in 1, 32) { $file.Write([uint16]$n) }
    foreach ($n in $pictures[$i].Length, $offset) { $file.Write([uint32]$n) }
    $offset += $pictures[$i].Length
}
foreach ($picture in $pictures) { $file.Write([byte[]]$picture) }
$file.Close()

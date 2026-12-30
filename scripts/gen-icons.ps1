# Generates the desktop app icons from the AntX mark (Logo C).
# Usage: pwsh -File scripts/gen-icons.ps1
Add-Type -AssemblyName System.Drawing

$outDir = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot "..\src-tauri\icons"))
New-Item -ItemType Directory -Force -Path $outDir | Out-Null

function New-AntXIcon {
    param([int]$Size)

    $bmp = [System.Drawing.Bitmap]::new($Size, $Size, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    $g.Clear([System.Drawing.Color]::Transparent)

    $s = [single]($Size / 32.0)

    # Rounded dark tile
    $bg = [System.Drawing.Drawing2D.GraphicsPath]::new()
    $d = [single](14.0 * $s)
    $w = [single]$Size
    $bg.AddArc(0, 0, $d, $d, 180, 90)
    $bg.AddArc($w - $d, 0, $d, $d, 270, 90)
    $bg.AddArc($w - $d, $w - $d, $d, $d, 0, 90)
    $bg.AddArc(0, $w - $d, $d, $d, 90, 90)
    $bg.CloseFigure()

    $bgBrush = [System.Drawing.SolidBrush]::new([System.Drawing.Color]::FromArgb(255, 14, 16, 22))
    $g.FillPath($bgBrush, $bg)
    $borderPen = [System.Drawing.Pen]::new([System.Drawing.Color]::FromArgb(255, 38, 42, 58), [single][Math]::Max(1.0, 0.6 * $s))
    $g.DrawPath($borderPen, $bg)

    # Gateway lines converging on the centre node (viewBox 32 x 32)
    $topColor = [System.Drawing.Color]::FromArgb(255, 110, 115, 247)
    $bottomColor = [System.Drawing.Color]::FromArgb(255, 122, 130, 152)
    $stroke = [single](2.0 * $s)

    $lines = @(
        @{ Color = $topColor;    Points = @(6.0, 7.5, 11.5, 9.5, 14.0, 12.5, 16.0, 16.0) },
        @{ Color = $topColor;    Points = @(26.0, 7.5, 20.5, 9.5, 18.0, 12.5, 16.0, 16.0) },
        @{ Color = $bottomColor; Points = @(6.0, 24.5, 11.5, 22.5, 14.0, 19.5, 16.0, 16.0) },
        @{ Color = $bottomColor; Points = @(26.0, 24.5, 20.5, 22.5, 18.0, 19.5, 16.0, 16.0) }
    )

    foreach ($line in $lines) {
        $p = $line.Points
        $path = [System.Drawing.Drawing2D.GraphicsPath]::new()
        $path.AddBezier(
            [single]($p[0] * $s), [single]($p[1] * $s),
            [single]($p[2] * $s), [single]($p[3] * $s),
            [single]($p[4] * $s), [single]($p[5] * $s),
            [single]($p[6] * $s), [single]($p[7] * $s)
        )
        $pen = [System.Drawing.Pen]::new($line.Color, $stroke)
        $pen.StartCap = [System.Drawing.Drawing2D.LineCap]::Round
        $pen.EndCap = [System.Drawing.Drawing2D.LineCap]::Round
        $pen.LineJoin = [System.Drawing.Drawing2D.LineJoin]::Round
        $g.DrawPath($pen, $path)
        $pen.Dispose()
        $path.Dispose()
    }

    $nodeBrush = [System.Drawing.SolidBrush]::new($topColor)
    $nodeR = [single](3.2 * $s)
    $center = [single](16.0 * $s)
    $g.FillEllipse($nodeBrush, $center - $nodeR, $center - $nodeR, 2 * $nodeR, 2 * $nodeR)

    $nodeBrush.Dispose()
    $borderPen.Dispose()
    $bgBrush.Dispose()
    $bg.Dispose()
    $g.Dispose()
    return $bmp
}

$targets = @(
    @{ Name = "32x32.png"; Size = 32 },
    @{ Name = "128x128.png"; Size = 128 },
    @{ Name = "128x128@2x.png"; Size = 256 },
    @{ Name = "icon.png"; Size = 512 }
)
foreach ($t in $targets) {
    $bmp = New-AntXIcon -Size $t.Size
    $bmp.Save((Join-Path $outDir $t.Name), [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
}

# Multi-size icon.ico with PNG-compressed entries.
$icoSizes = @(16, 24, 32, 48, 64, 128, 256)
$pngBytes = @()
foreach ($size in $icoSizes) {
    $bmp = New-AntXIcon -Size $size
    $ms = [System.IO.MemoryStream]::new()
    $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
    $pngBytes += , $ms.ToArray()
    $ms.Dispose()
    $bmp.Dispose()
}

$icoPath = Join-Path $outDir "icon.ico"
$fs = [System.IO.File]::Create($icoPath)
$bw = [System.IO.BinaryWriter]::new($fs)
$bw.Write([uint16]0)
$bw.Write([uint16]1)
$bw.Write([uint16]$icoSizes.Count)
$offset = 6 + 16 * $icoSizes.Count
for ($i = 0; $i -lt $icoSizes.Count; $i++) {
    $size = $icoSizes[$i]
    $bytes = $pngBytes[$i]
    $bw.Write([byte]$(if ($size -ge 256) { 0 } else { $size }))
    $bw.Write([byte]$(if ($size -ge 256) { 0 } else { $size }))
    $bw.Write([byte]0)
    $bw.Write([byte]0)
    $bw.Write([uint16]1)
    $bw.Write([uint16]32)
    $bw.Write([uint32]$bytes.Length)
    $bw.Write([uint32]$offset)
    $offset += $bytes.Length
}
foreach ($bytes in $pngBytes) {
    $bw.Write($bytes)
}
$bw.Dispose()
$fs.Dispose()

Write-Output "Icons written to $outDir"
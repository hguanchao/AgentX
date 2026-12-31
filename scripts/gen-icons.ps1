# Generates desktop app icons from the exact AgentX source artwork.
# Usage: pwsh -File scripts/gen-icons.ps1
Add-Type -AssemblyName System.Drawing

$outDir = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot "../src-tauri/icons"))
$sourcePath = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot "../frontend/src/assets/agentx-logo.png"))
New-Item -ItemType Directory -Force -Path $outDir | Out-Null

$sourceImage = [System.Drawing.Image]::FromFile($sourcePath)

function New-AgentXIcon {
    param([int]$Size)

    $bmp = [System.Drawing.Bitmap]::new($Size, $Size, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CompositingMode = [System.Drawing.Drawing2D.CompositingMode]::SourceOver
    $g.CompositingQuality = [System.Drawing.Drawing2D.CompositingQuality]::HighQuality
    $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
    $g.Clear([System.Drawing.Color]::Transparent)
    $g.DrawImage($sourceImage, 0, 0, $Size, $Size)
    $g.Dispose()

    return $bmp
}

$targets = @(
    @{ Name = "32x32.png"; Size = 32 },
    @{ Name = "128x128.png"; Size = 128 },
    @{ Name = "128x128@2x.png"; Size = 256 },
    @{ Name = "icon.png"; Size = 512 }
)
foreach ($target in $targets) {
    $bmp = New-AgentXIcon -Size $target.Size
    $bmp.Save((Join-Path $outDir $target.Name), [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
}

$icoSizes = @(16, 24, 32, 48, 64, 128, 256)
$pngBytes = @()
foreach ($size in $icoSizes) {
    $bmp = New-AgentXIcon -Size $size
    $memoryStream = [System.IO.MemoryStream]::new()
    $bmp.Save($memoryStream, [System.Drawing.Imaging.ImageFormat]::Png)
    $pngBytes += , $memoryStream.ToArray()
    $memoryStream.Dispose()
    $bmp.Dispose()
}

$icoPath = Join-Path $outDir "icon.ico"
$fileStream = [System.IO.File]::Create($icoPath)
$writer = [System.IO.BinaryWriter]::new($fileStream)
$writer.Write([uint16]0)
$writer.Write([uint16]1)
$writer.Write([uint16]$icoSizes.Count)
$offset = 6 + 16 * $icoSizes.Count
for ($index = 0; $index -lt $icoSizes.Count; $index++) {
    $size = $icoSizes[$index]
    $bytes = $pngBytes[$index]
    $dimension = [byte]$(if ($size -ge 256) { 0 } else { $size })
    $writer.Write($dimension)
    $writer.Write($dimension)
    $writer.Write([byte]0)
    $writer.Write([byte]0)
    $writer.Write([uint16]1)
    $writer.Write([uint16]32)
    $writer.Write([uint32]$bytes.Length)
    $writer.Write([uint32]$offset)
    $offset += $bytes.Length
}
foreach ($bytes in $pngBytes) {
    $writer.Write($bytes)
}
$writer.Dispose()
$fileStream.Dispose()
$sourceImage.Dispose()

Write-Output "Icons written to $outDir"

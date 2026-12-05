param(
    [string]$Output = (Join-Path $PSScriptRoot '..\dist\aramgg-lite')
)

$ErrorActionPreference = 'Stop'
$root = Resolve-Path (Join-Path $PSScriptRoot '..')
$outputPath = [System.IO.Path]::GetFullPath($Output)

Write-Host "Building aramgg-lite (release)..."
& cargo build --release --manifest-path (Join-Path $root 'Cargo.toml')
if ($LASTEXITCODE -ne 0) {
    throw "cargo build failed with exit code $LASTEXITCODE"
}

New-Item -ItemType Directory -Force (Join-Path $outputPath 'resources\ocr') | Out-Null
Copy-Item (Join-Path $root 'target\release\aramgg-lite.exe') (Join-Path $outputPath 'aramgg-lite.exe') -Force
Copy-Item (Join-Path $root 'resources\augments.json') (Join-Path $outputPath 'resources\augments.json') -Force
Copy-Item (Join-Path $root 'resources\ocr\rec.onnx') (Join-Path $outputPath 'resources\ocr\rec.onnx') -Force
Copy-Item (Join-Path $root 'resources\ocr\rec.yml') (Join-Path $outputPath 'resources\ocr\rec.yml') -Force

# Some ort/ONNX Runtime builds place a runtime DLL next to the executable.
Get-ChildItem (Join-Path $root 'target\release') -Filter 'onnxruntime*.dll' -ErrorAction SilentlyContinue |
    ForEach-Object { Copy-Item $_.FullName (Join-Path $outputPath $_.Name) -Force }

$files = Get-ChildItem $outputPath -Recurse -File
$total = ($files | Measure-Object -Property Length -Sum).Sum
Write-Host ("Packaged {0} files, {1:N1} MB -> {2}" -f $files.Count, ($total / 1MB), $outputPath)

# 配布アーカイブ（zip / 7z）を作る。使い方: pwsh tools\package.ps1 [-SkipBuild] [-PdfiumDir <フォルダ>]
param(
    [switch]$SkipBuild,
    [string]$PdfiumDir = ''
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
if (-not $PdfiumDir) { $PdfiumDir = Join-Path $root 'dist\dev' }

# 1. バージョンを Cargo.toml の [package] から読む
$version = $null
$inPackage = $false
foreach ($line in Get-Content -LiteralPath (Join-Path $root 'src-tauri\Cargo.toml') -Encoding UTF8) {
    $t = $line.Trim()
    if ($t.StartsWith('[')) { $inPackage = ($t -eq '[package]'); continue }
    if ($inPackage -and $t -match '^version\s*=\s*"([^"]+)"') { $version = $Matches[1]; break }
}
if (-not $version) { throw 'src-tauri\Cargo.toml からバージョンを読み取れませんでした。' }
Write-Host "バージョン: $version"

# 2. ビルド
if (-not $SkipBuild) {
    Push-Location $root
    try {
        npm run tauri build -- --no-bundle
        if ($LASTEXITCODE -ne 0) { throw "ビルドに失敗しました (終了コード $LASTEXITCODE)。" }
    } finally {
        Pop-Location
    }
}

# 7-Zip を探す
$sevenZip = $null
$cmd = Get-Command 7z.exe -ErrorAction SilentlyContinue
if ($cmd) { $sevenZip = $cmd.Source }
elseif (Test-Path 'C:\Program Files\7-Zip\7z.exe') { $sevenZip = 'C:\Program Files\7-Zip\7z.exe' }
if (-not $sevenZip) { throw '7-Zip (7z.exe) が見つかりません。インストールするか PATH を通してください。' }

# 3. ステージング
$exe = Join-Path $root 'src-tauri\target\release\llm-file-rename.exe'
if (-not (Test-Path -LiteralPath $exe)) { throw "ビルド済みの exe が見つかりません: $exe" }
$pdfiumDll = Join-Path $PdfiumDir 'pdfium.dll'
$pdfiumLic = Join-Path $PdfiumDir 'pdfium-licenses'
if (-not (Test-Path -LiteralPath $pdfiumDll)) { throw "pdfium.dll が見つかりません: $pdfiumDll (-PdfiumDir で指定できます)" }
if (-not (Test-Path -LiteralPath $pdfiumLic)) { throw "pdfium-licenses フォルダが見つかりません: $pdfiumLic (-PdfiumDir で指定できます)" }

$dist = Join-Path $root 'dist'
$stage = Join-Path $dist 'LLMFileRename'
if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
New-Item -ItemType Directory -Path $stage | Out-Null

Copy-Item -LiteralPath $exe -Destination (Join-Path $stage 'LLMFileRename.exe')
Copy-Item -LiteralPath $pdfiumDll -Destination (Join-Path $stage 'pdfium.dll')
Copy-Item -LiteralPath $pdfiumLic -Destination (Join-Path $stage 'pdfium-licenses') -Recurse
Copy-Item -LiteralPath (Join-Path $root 'LICENSE') -Destination (Join-Path $stage 'LICENSE.txt')

python (Join-Path $PSScriptRoot 'third_party_licenses.py') (Join-Path $stage 'THIRD_PARTY_LICENSES.txt')
if ($LASTEXITCODE -ne 0) { throw 'THIRD_PARTY_LICENSES.txt の生成に失敗しました。' }

$guide = Join-Path $root 'docs\LLMFileRename_使い方ガイド.pptx'
if (Test-Path -LiteralPath $guide) {
    Copy-Item -LiteralPath $guide -Destination $stage
} else {
    Write-Warning '使い方ガイド (docs\LLMFileRename_使い方ガイド.pptx) が無いため、アーカイブに含めません。'
}

$presets = Join-Path $root 'presets'
if (Test-Path -LiteralPath $presets) {
    Copy-Item -LiteralPath $presets -Destination (Join-Path $stage 'presets') -Recurse
} else {
    Write-Host 'presets フォルダが無いため、含めません。'
}

$samples = Join-Path $root 'samples'
if (Test-Path -LiteralPath $samples) {
    Copy-Item -LiteralPath $samples -Destination (Join-Path $stage 'samples') -Recurse
}

# 4. アーカイブ作成（解凍すると LLMFileRename\ フォルダが 1 つできる）
$base = "LLMFileRename-v$version-windows-x64"
$zipPath = Join-Path $dist "$base.zip"
$sevenPath = Join-Path $dist "$base.7z"
foreach ($p in @($zipPath, $sevenPath)) {
    if (Test-Path -LiteralPath $p) { Remove-Item -LiteralPath $p -Force }
}

Compress-Archive -LiteralPath $stage -DestinationPath $zipPath -CompressionLevel Optimal

Push-Location $dist
try {
    & $sevenZip a -t7z -mx=9 $sevenPath 'LLMFileRename' | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "7z の作成に失敗しました (終了コード $LASTEXITCODE)。" }
} finally {
    Pop-Location
}

# 5. 結果表示
Write-Host ''
Write-Host '作成したアーカイブ:'
foreach ($p in @($zipPath, $sevenPath)) {
    $size = (Get-Item -LiteralPath $p).Length
    Write-Host ('  {0}  ({1:N1} MB)' -f $p, ($size / 1MB))
}

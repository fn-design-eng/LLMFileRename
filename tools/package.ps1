# 配布アーカイブ（zip / 7z）を作る。使い方: pwsh tools\package.ps1 [-Edition All|Standard|Business] [-SkipBuild] [-PdfiumDir <フォルダ>] [-Replace]
# 通常版（LLMFileRename）と Business 版（LLMFileRenameBusiness、Amazon Bedrock 専用）を、版ごとにビルドしてアーカイブにする。
# 同じ版のアーカイブが既にあるときは止まる。-Replace を付けると、新しいものを別名で作り終えてから置き換える。
param(
    [ValidateSet('All', 'Standard', 'Business')]
    [string]$Edition = 'All',
    [switch]$SkipBuild,
    [string]$PdfiumDir = '',
    [switch]$Replace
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

# 版ごとの設定。通常版はサブスク接続だけ（既定の feature subscription）、Business 版は Amazon Bedrock だけ
# （--no-default-features --features bedrock）で、使わない側の接続のコードを含めない。Business 版は識別子・製品名も分ける
# （tauri.business.conf.json）。通常版の exe を上書きしないよう、ビルドの出力先も分ける。
$editions = @(
    [pscustomobject]@{ Key = 'Standard'; Name = 'LLMFileRename'; TargetDir = (Join-Path $root 'src-tauri\target'); Args = @() },
    [pscustomobject]@{
        Key = 'Business'; Name = 'LLMFileRenameBusiness'; TargetDir = (Join-Path $root 'src-tauri\target\business')
        Args = @('--config', (Join-Path $root 'src-tauri\tauri.business.conf.json'), '--', '--no-default-features', '--features', 'bedrock')
    }
) | Where-Object { $Edition -eq 'All' -or $_.Key -eq $Edition }

# どの環境でビルドしても同じ表記になるよう、ソースのパスを短い名前にそろえる rustc の指定。
# 後の指定ほど優先されるので、広いフォルダから順に並べる。
function Get-RemapFlags {
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
    $rustupHome = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $env:USERPROFILE '.rustup' }
    @(
        "--remap-path-prefix=$($env:USERPROFILE)=home"
        "--remap-path-prefix=$root=app"
        "--remap-path-prefix=$rustupHome=rustup"
        "--remap-path-prefix=$cargoHome=cargo"
    )
}

function Invoke-EditionBuild($ed) {
    $saved = $env:CARGO_TARGET_DIR
    $savedFlags = $env:CARGO_ENCODED_RUSTFLAGS
    try {
        $env:CARGO_TARGET_DIR = $ed.TargetDir
        $env:CARGO_ENCODED_RUSTFLAGS = (Get-RemapFlags) -join [char]0x1f
        npm run tauri build -- --no-bundle @($ed.Args)
        if ($LASTEXITCODE -ne 0) { throw "$($ed.Name) のビルドに失敗しました (終了コード $LASTEXITCODE)。" }
    } finally {
        $env:CARGO_TARGET_DIR = $saved
        $env:CARGO_ENCODED_RUSTFLAGS = $savedFlags
    }
}

# 配布するファイルに、ビルド環境に依存するパスが残っていないことを確かめる。
# 区切りは \ / \\、文字コードは UTF-8 と UTF-16、大文字・小文字は区別しない。Office の文書は展開して調べる。
function Assert-PortablePaths($dir) {
    $latin1 = [System.Text.Encoding]::Latin1
    $user = Split-Path $env:USERPROFILE -Leaf
    $patterns = foreach ($sep in @('\', '/', '\\')) {
        foreach ($enc in @([System.Text.Encoding]::UTF8, [System.Text.Encoding]::Unicode)) {
            $latin1.GetString($enc.GetBytes("Users$sep$user"))
        }
    }
    $check = {
        param($name, [byte[]]$bytes)
        $text = $latin1.GetString($bytes)
        foreach ($pattern in $patterns) {
            if ($text.IndexOf($pattern, [System.StringComparison]::OrdinalIgnoreCase) -ge 0) {
                throw "配布するファイルに、ビルド環境に依存するパスが残っています: $name"
            }
        }
    }
    foreach ($file in Get-ChildItem -LiteralPath $dir -Recurse -File) {
        & $check $file.Name ([System.IO.File]::ReadAllBytes($file.FullName))
        if ($file.Extension -in @('.pptx', '.docx', '.xlsx', '.zip')) {
            $archive = [System.IO.Compression.ZipFile]::OpenRead($file.FullName)
            try {
                foreach ($entry in $archive.Entries) {
                    $stream = $entry.Open()
                    $memory = [System.IO.MemoryStream]::new()
                    try { $stream.CopyTo($memory) } finally { $stream.Dispose() }
                    & $check "$($file.Name) / $($entry.FullName)" $memory.ToArray()
                }
            } finally {
                $archive.Dispose()
            }
        }
    }
}

# exe が版どおりにビルドされているかを確かめる（使わない側の接続のコードが入っていないこと）。
# それぞれの接続のコードにだけある文字列で見分ける。
function Assert-Edition($ed, $exe) {
    $text = [System.Text.Encoding]::Latin1.GetString([System.IO.File]::ReadAllBytes($exe))
    $subscription = @('LLMFR_ADAPTER_KIND', 'claude-agent-acp', 'mcp__llmfr__') | Where-Object { $text.Contains($_) }
    $bedrock = @('export-credentials', 'bedrock-runtime') | Where-Object { $text.Contains($_) }
    $hasBusinessId = $text.Contains('local.llmfilerename.business')
    # 第三者のライセンス一覧が埋め込まれているか（作れなかったときは案内の文だけになる）
    if (-not $text.Contains('Mozilla Public License Version 2.0')) { throw "$($ed.Name) の exe に第三者のライセンス一覧が埋め込まれていません（ビルドの警告を確かめてください）。" }
    if ($ed.Key -eq 'Business') {
        if ($subscription) { throw "Business 版の exe にサブスク接続のコードが含まれています（$($subscription -join ', ')）。ビルドの指定を確かめてください。" }
        if (-not $bedrock -or -not $hasBusinessId) { throw 'Business 版の exe が Business 版としてビルドされていません。ビルドの指定を確かめてください。' }
    } else {
        if ($bedrock) { throw "通常版の exe に Amazon Bedrock のコードが含まれています（$($bedrock -join ', ')）。ビルドの指定を確かめてください。" }
        if (-not $subscription -or $hasBusinessId) { throw '通常版の exe が通常版としてビルドされていません。ビルドの指定を確かめてください。' }
    }
}

# 7-Zip を探す
$sevenZip = $null
$cmd = Get-Command 7z.exe -ErrorAction SilentlyContinue
if ($cmd) { $sevenZip = $cmd.Source }
elseif (Test-Path 'C:\Program Files\7-Zip\7z.exe') { $sevenZip = 'C:\Program Files\7-Zip\7z.exe' }
if (-not $sevenZip) { throw '7-Zip (7z.exe) が見つかりません。インストールするか PATH を通してください。' }

# 先に、すべての版について既存のアーカイブを確かめる（途中の版で止まらないように）
foreach ($ed in $editions) {
    foreach ($ext in @('zip', '7z')) {
        $p = Join-Path $root "dist\$($ed.Name)-v$version-windows-x64.$ext"
        if ((Test-Path -LiteralPath $p) -and -not $Replace) {
            throw "同じ版のアーカイブが既にあります（$p）。作り直すときは -Replace を付けてください。"
        }
    }
}

foreach ($ed in $editions) {
    Write-Host ''
    Write-Host "== $($ed.Name) =="
    $base = "$($ed.Name)-v$version-windows-x64"
    $zipPath = Join-Path $root "dist\$base.zip"
    $sevenPath = Join-Path $root "dist\$base.7z"
    $existing = @($zipPath, $sevenPath) | Where-Object { Test-Path -LiteralPath $_ }
    if ($existing -and -not $Replace) {
        throw "同じ版のアーカイブが既にあります（$($existing -join ', ')）。作り直すときは -Replace を付けてください。"
    }

    # 2. ビルド
    if (-not $SkipBuild) {
        Push-Location $root
        try {
            Invoke-EditionBuild $ed
        } finally {
            Pop-Location
        }
    }

    # 3. ステージング
    $exe = Join-Path $ed.TargetDir 'release\llm-file-rename.exe'
    if (-not (Test-Path -LiteralPath $exe)) { throw "ビルド済みの exe が見つかりません: $exe" }
    Assert-Edition $ed $exe
    $pdfiumDll = Join-Path $PdfiumDir 'pdfium.dll'
    $pdfiumLic = Join-Path $PdfiumDir 'pdfium-licenses'
    if (-not (Test-Path -LiteralPath $pdfiumDll)) { throw "pdfium.dll が見つかりません: $pdfiumDll (-PdfiumDir で指定できます)" }
    if (-not (Test-Path -LiteralPath $pdfiumLic)) { throw "pdfium-licenses フォルダが見つかりません: $pdfiumLic (-PdfiumDir で指定できます)" }

    $dist = Join-Path $root 'dist'
    $stage = Join-Path $dist $ed.Name
    if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
    New-Item -ItemType Directory -Path $stage | Out-Null

    Copy-Item -LiteralPath $exe -Destination (Join-Path $stage "$($ed.Name).exe")
    Copy-Item -LiteralPath $pdfiumDll -Destination (Join-Path $stage 'pdfium.dll')
    Copy-Item -LiteralPath $pdfiumLic -Destination (Join-Path $stage 'pdfium-licenses') -Recurse
    Copy-Item -LiteralPath (Join-Path $root 'LICENSE') -Destination (Join-Path $stage 'LICENSE.txt')

    python (Join-Path $PSScriptRoot 'third_party_licenses.py') (Join-Path $stage 'THIRD_PARTY_LICENSES.txt') --edition ($ed.Key.ToLowerInvariant())
    if ($LASTEXITCODE -ne 0) { throw 'THIRD_PARTY_LICENSES.txt の生成に失敗しました。' }

    # 使い方ガイドは版ごとに別（docs\<版の名前>_使い方ガイド.pptx）
    $guideName = "$($ed.Name)_使い方ガイド.pptx"
    $guide = Join-Path $root "docs\$guideName"
    if (Test-Path -LiteralPath $guide) {
        Copy-Item -LiteralPath $guide -Destination $stage
    } else {
        Write-Warning "使い方ガイド (docs\$guideName) が無いため、アーカイブに含めません。"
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

    Assert-PortablePaths $stage

    # 4. アーカイブ作成（解凍すると版のフォルダ（LLMFileRename\ または LLMFileRenameBusiness\）が 1 つできる）
    # まず別名（.new）で両方を作り、両方できてから置き換える（途中で失敗しても既存のアーカイブは残る）。
    $zipNew = "$zipPath.new.zip"
    $sevenNew = "$sevenPath.new.7z"
    foreach ($p in @($zipNew, $sevenNew)) {
        if (Test-Path -LiteralPath $p) { Remove-Item -LiteralPath $p -Force }
    }
    try {
        Compress-Archive -LiteralPath $stage -DestinationPath $zipNew -CompressionLevel Optimal
        Push-Location $dist
        try {
            & $sevenZip a -t7z -mx=9 $sevenNew $ed.Name | Out-Null
            if ($LASTEXITCODE -ne 0) { throw "7z の作成に失敗しました (終了コード $LASTEXITCODE)。" }
        } finally {
            Pop-Location
        }
        & $sevenZip t $zipNew | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "作成した zip の検査に失敗しました (終了コード $LASTEXITCODE)。" }
        & $sevenZip t $sevenNew | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "作成した 7z の検査に失敗しました (終了コード $LASTEXITCODE)。" }
    } catch {
        foreach ($p in @($zipNew, $sevenNew)) {
            if (Test-Path -LiteralPath $p) { Remove-Item -LiteralPath $p -Force }
        }
        throw
    }
    Move-Item -LiteralPath $zipNew -Destination $zipPath -Force
    Move-Item -LiteralPath $sevenNew -Destination $sevenPath -Force

    # 5. 結果表示
    Write-Host ''
    Write-Host '作成したアーカイブ:'
    foreach ($p in @($zipPath, $sevenPath)) {
        $size = (Get-Item -LiteralPath $p).Length
        Write-Host ('  {0}  ({1:N1} MB)' -f $p, ($size / 1MB))
    }
}

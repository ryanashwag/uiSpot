# Builds dist\uiSpot-Setup.exe. Run from anywhere: powershell -File scripts\build.ps1
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$root = Split-Path $PSScriptRoot -Parent
$app = Join-Path $root 'dist\uiSpot'
$vendor = Join-Path $root 'vendor'
$python = Join-Path $root '.venv\Scripts\python.exe'

function Assert-Ok($what) { if ($LASTEXITCODE -ne 0) { throw "$what failed ($LASTEXITCODE)" } }

function Get-Verified($url, $sumUrl, $file) {
    if (Test-Path $file) { return }
    Invoke-WebRequest $url -OutFile "$file.part" -UseBasicParsing
    $sumFile = "$file.sha256"
    Invoke-WebRequest $sumUrl -OutFile $sumFile -UseBasicParsing
    $want = [regex]::Match((Get-Content $sumFile -Raw), '(?i)\b[0-9a-f]{64}\b').Value
    $got = (Get-FileHash "$file.part" -Algorithm SHA256).Hash
    if (-not $want -or $got -ne $want) { throw "Checksum mismatch for $url" }
    Move-Item "$file.part" $file
}

if (-not (Test-Path $python)) {
    python -m venv (Join-Path $root '.venv'); Assert-Ok 'venv'
}
& $python -m pip install -q -r (Join-Path $root 'engine\requirements.txt'); Assert-Ok 'pip install'

# Start from an empty folder, so nothing left from an earlier build is shipped.
if (Test-Path $app) { Remove-Item $app -Recurse -Force }

# Bundled tools
New-Item -ItemType Directory -Force $vendor, "$app\tools" | Out-Null
$ffmpegZip = Join-Path $vendor 'ffmpeg.zip'
$ffmpegUrl = 'https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip'
Get-Verified $ffmpegUrl "$ffmpegUrl.sha256" $ffmpegZip
$denoZip = Join-Path $vendor 'deno.zip'
$denoUrl = 'https://github.com/denoland/deno/releases/latest/download/deno-x86_64-pc-windows-msvc.zip'
Get-Verified $denoUrl "$denoUrl.sha256sum" $denoZip

Add-Type -AssemblyName System.IO.Compression.FileSystem
function Expand-One($zip, $name, $dest) {
    $archive = [IO.Compression.ZipFile]::OpenRead($zip)
    try {
        $entry = $archive.Entries | Where-Object Name -eq $name | Select-Object -First 1
        if (-not $entry) { throw "$name not found in $zip" }
        [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, (Join-Path $dest $name), $true)
    } finally { $archive.Dispose() }
}
Expand-One $ffmpegZip 'ffmpeg.exe' "$app\tools"
Expand-One $denoZip 'deno.exe' "$app\tools"

# Draws the window. Part of Windows 11; the installer adds it where it is missing.
# Microsoft publishes no checksum, so the signature is checked instead.
$webview = Join-Path $vendor 'MicrosoftEdgeWebview2Setup.exe'
if (-not (Test-Path $webview)) {
    Invoke-WebRequest 'https://go.microsoft.com/fwlink/p/?LinkId=2124703' -OutFile "$webview.part.exe" -UseBasicParsing
    $signature = Get-AuthenticodeSignature "$webview.part.exe"
    if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation') {
        throw 'The WebView2 installer is not signed by Microsoft'
    }
    Move-Item "$webview.part.exe" $webview
}

# Engine
& $python -m PyInstaller --noconfirm --clean --onedir --console --name engine `
    --distpath $app --workpath (Join-Path $root 'build') --specpath (Join-Path $root 'build') `
    --collect-all spotdl --collect-all yt_dlp --collect-all yt_dlp_ejs --collect-all ytmusicapi `
    --collect-all pykakasi --collect-all spotapi --collect-all SpotipyFree `
    --collect-all tls_client --collect-all curl_cffi `
    --exclude-module pymongo --exclude-module redis --exclude-module fastapi `
    --exclude-module uvicorn --exclude-module spotdl.console `
    (Join-Path $root 'engine\engine.py')
Assert-Ok 'PyInstaller'

# App. The build number is how the Update button knows a build is newer.
$latest = Join-Path $root 'dist\latest.json'
Remove-Item $latest -ErrorAction SilentlyContinue
$env:UISPOT_BUILD = (Get-Date).ToUniversalTime().ToString('yyyyMMddHHmmss')
# The compiler writes source paths into the program; keep the builder's folders out of it.
# This variable replaces the flags in .cargo\config.toml, so crt-static is repeated.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$env:CARGO_ENCODED_RUSTFLAGS = @(
    '-C', 'target-feature=+crt-static',
    "--remap-path-prefix=$cargoHome=cargo",
    "--remap-path-prefix=$root=uiSpot"
) -join [char]0x1f
Push-Location $root
try { cargo build --release; Assert-Ok 'cargo build' }
finally { Pop-Location; Remove-Item Env:CARGO_ENCODED_RUSTFLAGS }
$built = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes((Join-Path $root 'target\release\uispot.exe')))
foreach ($private in $env:USERPROFILE, $root) {
    if ($built.IndexOf($private, [StringComparison]::OrdinalIgnoreCase) -ge 0) { throw "uispot.exe contains $private" }
}
Copy-Item (Join-Path $root 'target\release\uispot.exe') (Join-Path $app 'uiSpot.exe') -Force
# The picture beside the name on the finished notification.
Copy-Item (Join-Path $root 'assets\icon.png') $app

# Credits and license texts, installed with the app.
& $python (Join-Path $root 'scripts\notices.py'); Assert-Ok 'notices'

# Installer
$iscc = @("$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe", "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe") |
    Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup 6 is not installed' }
& $iscc /Qp "/DBuild=$env:UISPOT_BUILD" (Join-Path $root 'installer\uispot.iss'); Assert-Ok 'Inno Setup'

# Written last, so the app never sees a half-built setup file. The app runs the
# installer only if it matches this checksum.
$sum = (Get-FileHash (Join-Path $root 'dist\uiSpot-Setup.exe') -Algorithm SHA256).Hash.ToLower()
Set-Content $latest "{`"build`": $env:UISPOT_BUILD, `"sha256`": `"$sum`"}" -Encoding ascii

Get-Item (Join-Path $root 'dist\uiSpot-Setup.exe') | Select-Object FullName, @{n='MB';e={[math]::Round($_.Length/1MB,1)}}

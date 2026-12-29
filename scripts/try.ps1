# Rebuilds only the app and opens it from dist\uiSpot, without installing anything.
# The engine there comes from the last full build (scripts\build.ps1).
param([switch]$NoRun)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$app = Join-Path $root 'dist\uiSpot'
$exe = Join-Path $app 'uiSpot.exe'

if (-not (Test-Path (Join-Path $app 'engine\engine.exe'))) {
    throw 'Run scripts\build.ps1 once first: it makes the download engine.'
}
Push-Location $root
try { cargo build --profile try; if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($LASTEXITCODE)" } }
finally { Pop-Location }

# Close the test copy if it is open. An installed uiSpot is left alone.
foreach ($running in Get-Process uispot -ErrorAction SilentlyContinue | Where-Object Path -eq $exe) {
    [void]$running.CloseMainWindow()
    if (-not $running.WaitForExit(10000)) { throw 'Close the test copy of uiSpot, then try again.' }
}
# Only one uiSpot runs at a time, so an open one would come forward instead.
if (-not $NoRun -and (Get-Process uispot -ErrorAction SilentlyContinue)) {
    throw 'Close the installed uiSpot, then try again.'
}
Copy-Item (Join-Path $root 'target\try\uispot.exe') $exe -Force
# The notification's picture, which a build from before it has not got.
Copy-Item (Join-Path $root 'assets\icon.png') $app -Force
if (-not $NoRun) { Start-Process $exe }

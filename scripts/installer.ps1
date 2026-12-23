$ErrorActionPreference = "Stop"
$root = Resolve-Path (Join-Path $PSScriptRoot "..")
$dll = Join-Path $root "target\release\obs_gt_title.dll"
if (-not (Test-Path $dll)) {
    throw "Release build not found. Run: cargo build -p obs-gt-title --release"
}

$version = if ($env:GT_TITLE_VERSION) { $env:GT_TITLE_VERSION } else { "0.1.0" }
if ($version -notmatch '^\d+\.\d+\.\d+$') {
    throw "GT_TITLE_VERSION must look like X.Y.Z. Got: $version"
}

$iscc = @(
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
    "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) {
    throw "Inno Setup 6 (ISCC.exe) was not found."
}

$outDir = Join-Path $root "dist\obs-gt-title-windows-installer"
New-Item -ItemType Directory -Force -Path $outDir | Out-Null

$dllArg = (Resolve-Path $dll).Path.Replace('\', '/')

# 1. Main (OBS 33+ ProgramData) installer
$issMain = Join-Path $root "installer\obs-gt-title.iss"
& $iscc "/DMyAppVersion=$version" "/DDllSource=$dllArg" $issMain
if ($LASTEXITCODE -ne 0) {
    throw "ISCC (main) exited with $LASTEXITCODE"
}
$setupMain = Join-Path $outDir "obs-gt-title-$version-windows-setup.exe"
if (-not (Test-Path $setupMain)) {
    throw "Main installer was not written to $setupMain"
}
Write-Host "Built $setupMain"

# 2. Legacy (OBS 30-32 / OBS 33 Legacy) installer
$issLegacy = Join-Path $root "installer\obs-gt-title-legacy.iss"
& $iscc "/DMyAppVersion=$version" "/DDllSource=$dllArg" $issLegacy
if ($LASTEXITCODE -ne 0) {
    throw "ISCC (legacy) exited with $LASTEXITCODE"
}
$setupLegacy = Join-Path $outDir "obs-gt-title-$version-windows-legacy-setup.exe"
if (-not (Test-Path $setupLegacy)) {
    throw "Legacy installer was not written to $setupLegacy"
}
Write-Host "Built $setupLegacy"

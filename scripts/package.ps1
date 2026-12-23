$ErrorActionPreference = "Stop"
$root = Resolve-Path (Join-Path $PSScriptRoot "..")
$dll = Join-Path $root "target\release\obs_gt_title.dll"
if (-not (Test-Path $dll)) {
    throw "Release build not found. Run: cargo build -p obs-gt-title --release"
}

# 1. Main (OBS 33+ ProgramData plugin layout: C:\ProgramData\obs-studio\plugins\obs_gt_title\obs_gt_title.dll)
$mainDest = Join-Path $root "dist\obs-gt-title-windows"
if (Test-Path $mainDest) {
    Remove-Item -Recurse -Force $mainDest
}
$mainPluginDir = Join-Path $mainDest "obs_gt_title"
$mainDataDir = Join-Path $mainPluginDir "data"
New-Item -ItemType Directory -Force -Path $mainPluginDir | Out-Null
New-Item -ItemType Directory -Force -Path $mainDataDir | Out-Null
Copy-Item $dll (Join-Path $mainPluginDir "obs_gt_title.dll") -Force
Write-Host "Packaged OBS 33+ (ProgramData) plugin to $mainDest"

# 2. Legacy (OBS 30-32 / OBS 33 Legacy layout: C:\Program Files\obs-studio\obs-plugins\64bit\obs_gt_title.dll)
$legacyDest = Join-Path $root "dist\obs-gt-title-windows-legacy"
if (Test-Path $legacyDest) {
    Remove-Item -Recurse -Force $legacyDest
}
$legacyPluginDir = Join-Path $legacyDest "obs-plugins\64bit"
New-Item -ItemType Directory -Force -Path $legacyPluginDir | Out-Null
Copy-Item $dll (Join-Path $legacyPluginDir "obs_gt_title.dll") -Force
Write-Host "Packaged Legacy (obs-plugins\64bit) plugin to $legacyDest"

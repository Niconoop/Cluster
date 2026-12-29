<#
.SYNOPSIS
    Baut das eigenständige Offline-Tacho-Plugin Cluster.dll (Rust-Kern + C++-Plugin) und kopiert es nach Cluster\dist\.
#>
param(
    [switch]$SkipTests,
    [switch]$SkipCore,
    [switch]$KeepCache
)

$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot

# Der Updater ist bei allen Plugins gleich; hier liegt eine Kopie, damit das Repository für sich baut
$shared = "$root\..\shared\plugin-update"
if (Test-Path $shared) { Copy-Item "$shared\selfupdate.h", "$shared\selfupdate.cpp" "$root\plugin\src\" -Force }

if (-not $SkipTests) {
    Write-Host "[1/4] Rust-Core Unit-Tests ausführen..." -ForegroundColor Cyan
    cargo test --manifest-path "$root\core\Cargo.toml"
    if ($LASTEXITCODE -ne 0) { throw "Rust unit tests failed" }
}

if (-not $SkipCore) {
    Write-Host "[2/4] cluster_core.lib (Release, +crt-static) bauen..." -ForegroundColor Cyan
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    cargo build --manifest-path "$root\core\Cargo.toml" --release --lib
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
}

Write-Host "[3/4] Cluster.dll (Release x64) mit MSBuild bauen..." -ForegroundColor Cyan
$msbuild = @(
    'C:\Program Files\Microsoft Visual Studio\2022\Community\MSBuild\Current\Bin\MSBuild.exe',
    'C:\Program Files\Microsoft Visual Studio\2022\Professional\MSBuild\Current\Bin\MSBuild.exe',
    'C:\Program Files\Microsoft Visual Studio\2022\Enterprise\MSBuild\Current\Bin\MSBuild.exe',
    'C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\MSBuild\Current\Bin\MSBuild.exe'
) | Where-Object { Test-Path $_ } | Select-Object -First 1

if (-not $msbuild) { throw "MSBuild.exe (VS 2022) nicht gefunden." }

& $msbuild "$root\plugin\Cluster.sln" /p:Configuration=Release /p:Platform=x64 /m /v:minimal
if ($LASTEXITCODE -ne 0) { throw "MSBuild failed" }

Write-Host "[4/4] Cluster.dll nach dist kopieren und prüfen..." -ForegroundColor Cyan
New-Item -ItemType Directory -Force -Path "$root\dist" | Out-Null
$srcDll = "$root\plugin\x64\Release\Cluster.dll"
$dstDll = "$root\dist\Cluster.dll"
Copy-Item $srcDll $dstDll -Force

$hash = (Get-FileHash $dstDll -Algorithm SHA256).Hash
$mb = [math]::Round((Get-Item $dstDll).Length / 1MB, 2)
Write-Host "Fertig: $dstDll ($mb MB, SHA256=$hash)" -ForegroundColor Green

# Build-Cache des Rust-Kerns wegräumen (sonst wächst core\target auf GB); -KeepCache behält ihn für -SkipCore
if (-not $KeepCache) {
    Remove-Item "$root\core\target" -Recurse -Force -ErrorAction SilentlyContinue
    Write-Host "Build-Cache entfernt: $root\core\target" -ForegroundColor DarkGray
}

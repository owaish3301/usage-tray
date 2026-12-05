# Builds the app and publishes a GitHub release that installed copies auto-update to.
# Usage: .\scripts\release.ps1            (uses the version in Cargo.toml)
#        .\scripts\release.ps1 -Notes "What changed"
param([string]$Notes = "")
# Native tools write progress to stderr; rely on exit codes instead of stopping on it.
$ErrorActionPreference = "Continue"
Set-Location (Split-Path $PSScriptRoot -Parent)

$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
$tag = "v$version"
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "target" }

cargo build --release
if ($LASTEXITCODE -ne 0) { throw "build failed" }

New-Item -ItemType Directory -Force release | Out-Null
$exeName = "UsageTray-$version.exe"
$exe = Join-Path release $exeName
Copy-Item (Join-Path $target "release\usage-tray.exe") $exe -Force
$hash = (Get-FileHash $exe -Algorithm SHA256).Hash.ToLower()
$sums = Join-Path release "SHA256SUMS.txt"
"$hash  $exeName" | Set-Content $sums -Encoding ascii -NoNewline

if (-not $Notes) { $Notes = "Usage Tray $version" }
gh release create $tag $exe $sums --title "Usage Tray $version" --notes $Notes
if ($LASTEXITCODE -ne 0) { throw "release failed" }
Write-Host "Published $tag ($exeName, sha256 $hash)"


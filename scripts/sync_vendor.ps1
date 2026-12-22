# Sync the canonical ridgeforge-core library sources into ridgeforge-horizon/src/core
# so the .hmod package stays self-contained with zero drift.
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$src = Join-Path $root "ridgeforge-core\src"
$dst = Join-Path $root "ridgeforge-horizon\src\core"

if (Test-Path $dst) {
    Remove-Item $dst -Recurse -Force
}
New-Item -ItemType Directory -Path $dst -Force | Out-Null
Copy-Item (Join-Path $src "*.rs") $dst -Force
Rename-Item (Join-Path $dst "lib.rs") "mod.rs" -Force
Write-Host "Synced ridgeforge-core\src\*.rs -> ridgeforge-horizon\src\core\"

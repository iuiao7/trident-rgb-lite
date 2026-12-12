# Assembles the portable TridentRGB Lite folder inside ./dist
param(
    [switch]$DebugBuild
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
$Dist = Join-Path $Root "dist"
New-Item -ItemType Directory -Force -Path $Dist | Out-Null

Push-Location $Root
try {
    if ($DebugBuild) {
        cargo build
        $ExePath = Join-Path $Root "target\debug\TridentRgbLite.exe"
    } else {
        cargo build --release
        $ExePath = Join-Path $Root "target\release\TridentRgbLite.exe"
    }

    Copy-Item $ExePath (Join-Path $Dist "TridentRgbLite.exe") -Force
    Copy-Item (Join-Path $Root "assets\SmbusPIIX4.bin") (Join-Path $Dist "SmbusPIIX4.bin") -Force

    $PawnIoDll = "C:\Program Files\PawnIO\PawnIOLib.dll"
    if (Test-Path $PawnIoDll) {
        Copy-Item $PawnIoDll (Join-Path $Dist "PawnIOLib.dll") -Force
    } else {
        Write-Warning "PawnIOLib.dll not found at $PawnIoDll; ensure PawnIO is installed on target system."
    }

    Write-Output "Portable bundle assembled at: $Dist"
} finally {
    Pop-Location
}

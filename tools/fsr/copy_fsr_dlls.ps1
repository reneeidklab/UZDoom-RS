# copy_fsr_dlls.ps1
#
# Copies the signed AMD FidelityFX runtime DLLs used by the Vulkan FSR 3 upscaler
# next to the UZDoom executable.
#
# Usage (PowerShell, from C:\UZDoomRS\UZDoom-RS):
#   .\tools\fsr\copy_fsr_dlls.ps1                 # copies to .\bin
#   .\tools\fsr\copy_fsr_dlls.ps1 -Destination ".\build\Release"

param(
    [string]$Destination = (Join-Path $PSScriptRoot "..\..\bin")
)

$ErrorActionPreference = "Stop"

$sdkBin = Join-Path $PSScriptRoot "..\..\libraries\FidelityFX-SDK\Kits\FidelityFX\signedbin"
$files = @(
    "amd_fidelityfx_loader_vk.dll",
    "amd_fidelityfx_upscaler_vk.dll"
)

if (-not (Test-Path $sdkBin)) {
    throw "FidelityFX signedbin not found: $sdkBin. Clone the SDK into libraries\FidelityFX-SDK first."
}

if (-not (Test-Path $Destination)) {
    New-Item -ItemType Directory -Path $Destination | Out-Null
}

foreach ($file in $files) {
    $source = Join-Path $sdkBin $file
    if (-not (Test-Path $source)) {
        throw "Missing $file in $sdkBin"
    }
    Copy-Item -Path $source -Destination $Destination -Force
    Write-Host "Copied $file -> $Destination"
}

Write-Host "FSR runtime DLLs are in place. Enable it in the console with: vk_fsr 1 (and vk_fsr_preset 0-4)."

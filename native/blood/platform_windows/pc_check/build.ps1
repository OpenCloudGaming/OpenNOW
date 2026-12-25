# Builds the program for testers: build.ps1 -Target x86_64-pc-windows-msvc -Out opennow-windows-check.exe
# `blood build` always needs the C runtime's DLLs, which a clean Windows does not have. So Blood writes
# LLVM code here, and Clang links it with the C runtime inside.
param([Parameter(Mandatory)][string]$Target, [Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = "Stop"
$PSNativeCommandUseErrorActionPreference = $true

$Out = [System.IO.Path]::GetFullPath($Out, (Get-Location).Path)
$code = Join-Path ([System.IO.Path]::GetTempPath()) "opennow-pc-check"
if (Test-Path $code) { Remove-Item $code -Recurse -Force }
Push-Location (Split-Path $PSScriptRoot)
blood build windows_pc_check.main --emit ir --target $Target -o $code
Pop-Location

Push-Location $code
$manifest = Get-Content MANIFEST.txt
function Get-Flags([string]$name) {
    $line = $manifest | Where-Object { $_.StartsWith("${name}: ") } | Select-Object -First 1
    $line.Substring($name.Length + 2).Replace("-fms-runtime-lib=dll", "-fms-runtime-lib=static") -split " "
}
New-Item -ItemType Directory objects | Out-Null
$objects = @()
foreach ($file in Get-ChildItem -File *.ll) {
    $objects += "objects/$($file.BaseName).obj"
    clang.exe @(Get-Flags "cflags") -c $file.Name -o $objects[-1]
}
foreach ($file in Get-ChildItem -File -Recurse native -Filter *.c) {
    $objects += "objects/$($file.BaseName)-c.obj"
    clang.exe @(Get-Flags "native-cflags") -c $file.FullName -o $objects[-1]
}
$libraries = "kernel32", "synchronization", "bcrypt", "ws2_32", "legacy_stdio_definitions", "d3d11", "d3d12",
    "dxgi", "d3dcompiler", "ole32", "user32", "winmm" | ForEach-Object { "-l$_" }
clang.exe "--target=$Target" -fms-runtime-lib=static -fuse-ld=lld "-Wl,/STACK:8388608" "-Wl,/OPT:REF" `
    "-Wl,/MANIFEST:NO" -o $Out @objects (Get-Item *.res).FullName @libraries
Pop-Location

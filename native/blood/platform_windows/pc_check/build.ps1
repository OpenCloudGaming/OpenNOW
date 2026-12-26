# Builds the program for testers: build.ps1 -Target x86_64-pc-windows-msvc -Out opennow-windows-check.exe
param([Parameter(Mandatory)][string]$Target, [Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = "Stop"
$PSNativeCommandUseErrorActionPreference = $true

$Out = [System.IO.Path]::GetFullPath($Out, (Get-Location).Path)
python "$PSScriptRoot/../../static_crt.py" windows_pc_check.main $Target $Out `
    --libs d3d11 d3d12 dxgi d3dcompiler ole32 user32 winmm

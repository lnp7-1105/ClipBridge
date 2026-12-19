# Run once in a fresh Windows PowerShell process. No endpoint or identity overrides.
#requires -Version 5.1
param([switch]$Read)
$ErrorActionPreference = 'Stop'
if (!$Read -or $args.Count -or $PSVersionTable.PSEdition -ne 'Desktop') {
    Write-Output 'Use Windows PowerShell 5.1 with -NoProfile -File Read-Diagnostics.ps1 -Read'
    exit 2
}
try {
    $source = Join-Path $PSScriptRoot 'Diagnostics.cs'
    $exe = Join-Path (Split-Path $PSScriptRoot -Parent) 'ClipBridge-Text.exe'
    Add-Type -Path $source -ReferencedAssemblies System.Net.Http.dll,System.Web.Extensions.dll
    exit [ClipBridgeDiagnostics]::Read($exe)
} catch {
    Write-Output 'Diagnostics unavailable'
    exit 1
}

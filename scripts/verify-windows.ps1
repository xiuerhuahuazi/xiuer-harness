#Requires -Version 7.5
# Keep the original Windows entry point for existing checkouts and scripts.
if (-not $IsWindows) { throw 'This build targets Windows x64.' }
& "$PSScriptRoot/verify-desktop.ps1"

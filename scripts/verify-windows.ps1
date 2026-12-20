#Requires -Version 7.5
# Same locked installation, tests and native build on the developer machine and in CI.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

if (-not $IsWindows) { throw 'This build targets Windows x64.' }
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    $engines = (Get-Content -Raw -LiteralPath package.json | ConvertFrom-Json).engines
    $nodeVersion = (node --version).TrimStart('v')
    $npmVersion = npm.cmd --version
    if ($nodeVersion -ne $engines.node -or $npmVersion -ne $engines.npm) {
        throw "Expected Node $($engines.node) and npm $($engines.npm), got $nodeVersion and $npmVersion."
    }
    $compiler = rustc -Vv
    $channel = (Select-String '^channel = "(.+)"' rust-toolchain.toml).Matches[0].Groups[1].Value
    if ("release: $channel" -notin $compiler -or 'host: x86_64-pc-windows-msvc' -notin $compiler) {
        throw "Use Rust $channel with the Windows x64 MSVC host."
    }
    Write-Output "Node $nodeVersion, npm $npmVersion, $($compiler[0])"

    npm.cmd ci --ignore-scripts --no-audit --no-fund
    npm.cmd run typecheck
    npm.cmd test
    npm.cmd run build

    # Tauri embeds the generated front end and icon even when compiling its tests.
    cargo fmt --all -- --check
    cargo clippy --locked --workspace --all-targets -- -D warnings
    cargo test --locked --workspace
    cargo build --locked --workspace --release

    foreach ($file in 'apps/desktop/ui/dist/index.html', 'packages/pi-worker/dist/index.js', 'target/release/xiuer-desktop.exe') {
        if ((Get-Item -LiteralPath $file).Length -eq 0) { throw "Empty build output $file" }
        Write-Output "Built $file"
    }
} finally {
    Pop-Location
}

#Requires -Version 7.5
# Same locked installation, tests and native build on the developer machine and in CI.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

if ($IsWindows) {
    $hosts = @('x86_64-pc-windows-msvc')
    $npm = 'npm.cmd'
    $binary = 'target/release/xiuer-desktop.exe'
} elseif ($IsMacOS) {
    $hosts = @('aarch64-apple-darwin', 'x86_64-apple-darwin')
    $npm = 'npm'
    $binary = 'target/release/xiuer-desktop'
} else {
    throw 'Use Windows x64 or macOS.'
}
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    $engines = (Get-Content -Raw -LiteralPath package.json | ConvertFrom-Json).engines
    $nodeVersion = (node --version).TrimStart('v')
    $npmVersion = & $npm --version
    if ($nodeVersion -ne $engines.node -or $npmVersion -ne $engines.npm) {
        throw "Expected Node $($engines.node) and npm $($engines.npm), got $nodeVersion and $npmVersion."
    }
    $compiler = rustc -Vv
    $channel = (Select-String '^channel = "(.+)"' rust-toolchain.toml).Matches[0].Groups[1].Value
    $rustHost = ($compiler | Select-String '^host: (.+)$').Matches[0].Groups[1].Value
    if ("release: $channel" -notin $compiler -or $rustHost -notin $hosts) {
        throw "Use Rust $channel with one of these hosts: $($hosts -join ', ')."
    }
    Write-Output "Node $nodeVersion, npm $npmVersion, $($compiler[0]), $rustHost"

    & $npm ci --ignore-scripts --no-audit --no-fund
    & $npm run typecheck
    & $npm test
    & $npm run build

    # Tauri embeds the generated front end and icon even when compiling its tests.
    cargo fmt --all -- --check
    cargo clippy --locked --workspace --all-targets -- -D warnings
    cargo test --locked --workspace
    # Only the normal Release catalog hides demo models while retaining their histories.
    cargo test --locked --release -p xiuer-desktop --test workbench
    cargo clippy --locked --release -p xiuer-desktop --example installed --features acceptance -- -D warnings
    cargo build --locked --release -p xiuer-desktop --example installed --features acceptance
    cargo build --locked -p xiuer-desktop
    cargo build --locked --workspace --release
    & "$PSScriptRoot/package-desktop.ps1" -RustHost $rustHost
    & ./target/release/bundle/acceptance/verify-installed.ps1

    foreach ($file in @('apps/desktop/ui/dist/index.html', 'packages/pi-worker/dist/index.js',
        'packages/pi-worker/dist/mock.js', 'packages/pi-worker/dist/sdk.js', $binary)) {
        if ((Get-Item -LiteralPath $file).Length -eq 0) { throw "Empty build output $file" }
        Write-Output "Built $file"
    }
} finally {
    Pop-Location
}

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
    # The demo uses the development toolchain. Release builds only trust installed resources.
    cargo build --locked -p xiuer-desktop
    cargo build --locked --workspace --release

    if ($IsMacOS) {
        # Package only the local app. Ad hoc signing uses no developer identity.
        Push-Location apps/desktop
        try {
            & ../../node_modules/.bin/tauri bundle --ci --bundles app --no-sign --no-binary-patching
            & ../../node_modules/.bin/tauri bundle --debug --ci --bundles app --no-sign --no-binary-patching
        } finally {
            Pop-Location
        }
        foreach ($profile in 'release', 'debug') {
            $app = "target/$profile/bundle/macos/xiuer-harness.app"
            codesign --force --sign - $app
            codesign --verify --strict $app
            Write-Output "Verified $app"
        }
    }

    foreach ($file in @('apps/desktop/ui/dist/index.html', 'packages/pi-worker/dist/index.js',
        'packages/pi-worker/dist/mock.js', 'packages/pi-worker/dist/sdk.js', $binary)) {
        if ((Get-Item -LiteralPath $file).Length -eq 0) { throw "Empty build output $file" }
        Write-Output "Built $file"
    }
} finally {
    Pop-Location
}

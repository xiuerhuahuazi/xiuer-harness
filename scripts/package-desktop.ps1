#Requires -Version 7.5
# Called after the locked build. The acceptance runner is never copied into the product.
param([Parameter(Mandatory)][string]$RustHost)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

$bundle = [IO.Path]::GetFullPath('target/release/bundle', $PWD.Path)
$kit = Join-Path $bundle 'acceptance'
$null = New-Item -ItemType Directory -Force -Path $kit
$npm = if ($IsWindows) { 'npm.cmd' } else { 'npm' }
$env:XIUER_TARGET_ARCH = if ($RustHost.StartsWith('aarch64')) { 'arm64' } else { 'x64' }
$env:XIUER_STAGE = 'runtime-' + [guid]::NewGuid().ToString('N')
$payload = [IO.Path]::GetFullPath("target/$env:XIUER_STAGE", $PWD.Path)
try {
    & $npm run stage-runtime
    Copy-Item "$payload/manifest.json" "$kit/manifest.json"
    Copy-Item "$PSScriptRoot/check-install.mjs", "$PSScriptRoot/verify-installed.ps1" $kit
    $revision = git rev-parse HEAD
    if (git status --porcelain) { $revision += '-dirty' }
    $revision | Set-Content "$kit/revision.txt"
    if ($IsMacOS) {
        Push-Location apps/desktop
        try {
            & ../../node_modules/.bin/tauri bundle --ci --bundles app --no-sign --no-binary-patching
            & ../../node_modules/.bin/tauri bundle --debug --ci --bundles app --no-sign --no-binary-patching
        } finally {
            Pop-Location
        }
        foreach ($profile in 'release', 'debug') {
            $app = "target/$profile/bundle/macos/xiuer-harness.app"
            if ($profile -eq 'release') {
                ditto $payload "$app/Contents/Resources/runtime"
            }
            codesign --force --sign - $app
            codesign --verify --strict $app
            Write-Output "Verified $app"
        }
        Copy-Item 'target/release/examples/installed' $kit
    } elseif ($IsWindows) {
        $iscc = Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6/ISCC.exe'
        if (!(Test-Path -LiteralPath $iscc)) { $iscc = (Get-Command ISCC.exe).Source }
        $version = (Select-String '^version = "(.+)"' Cargo.toml).Matches[0].Groups[1].Value
        $source = "$PSScriptRoot/desktop.iss"
        & $iscc /Q "/DPayload=$payload" "/DBuildVersion=$version" '/DOutputName=xiuer-harness-setup' $source
        # Separate, random uninstall identity. Never upgrade the developer's own installation.
        $id = 'xiuer-test-' + [guid]::NewGuid().ToString('N')
        $id | Set-Content "$kit/test-id.txt"
        foreach ($item in @{ old = '0.0.9'; new = $version }.GetEnumerator()) {
            & $iscc /Q "/DPayload=$payload" "/DTestId=$id" "/DBuildVersion=$($item.Value)" "/DOutputName=$($item.Key)" "/O$kit" $source
        }
        Copy-Item 'target/release/examples/installed.exe' $kit
        Write-Output 'Built target/release/bundle/windows/xiuer-harness-setup.exe'
    }
} finally {
    Remove-Item Env:XIUER_TARGET_ARCH, Env:XIUER_STAGE
    if (Test-Path -LiteralPath $payload) { Remove-Item -LiteralPath $payload -Force -Recurse }
}

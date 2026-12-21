#Requires -Version 7.5
# Run from any directory, with new files staged so the index matches the intended PR.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
. "$PSScriptRoot/policy.ps1"
& "$PSScriptRoot/test-policy.ps1"

$root = Split-Path -Parent $PSScriptRoot
$files = @(git -C $root -c core.quotepath=false ls-files)
foreach ($required in @(
    'README.md', 'CONTRIBUTING.md', 'SPEC.md', 'BRIDGE.md', 'DELIVERY.md',
    'contracts/bridge.v1.schema.json', 'contracts/verify.ps1',
    '.github/rulesets/main.json', '.github/workflows/ci.yml', '.github/workflows/candidate.yml'
)) {
    if ($files -cnotcontains $required) { throw "Missing tracked file $required" }
}
$patterns = @(
    '-----BEGIN (?:[A-Z0-9]+ )*PRIVATE KEY-----',
    '(?:gh[pousr]_|github_pat_|sk-)[A-Za-z0-9_-]{20,}',
    '(?:[A-Z]:[\\/]+Users[\\/]+|/(?:Users|home)/)[^\\/\s]+[\\/]',
    'https?://[^\s/@:]+:[^\s/@]+@'
)
foreach ($file in $files) {
    if (Test-PrivatePath $file) { throw "Blocked private path at index entry $([array]::IndexOf($files, $file))" }
    $path = Join-Path $root $file
    if ($file -notmatch '\.(md|jsonl?|ps1|ya?ml|toml|rs|c|m|tsx?|m?jsx?)$') { continue }
    $content = Get-Content -LiteralPath $path -Raw -Encoding utf8
    foreach ($pattern in $patterns) {
        if ($content -match $pattern) { throw "Remove possible credentials or local paths from $file" }
    }
    if ($file -match '\.json$' -and -not (Test-Json -Json $content)) { throw "Invalid JSON in $file" }
    if ($file -notmatch '\.md$') { continue }
    foreach ($link in [regex]::Matches($content, '\]\(([^)#\s]+)(?:#[^)]*)?\)')) {
        $target = $link.Groups[1].Value
        if ($target -match '^https?://') { continue }
        $full = [IO.Path]::GetFullPath($target, (Split-Path -Parent $path))
        $relative = [IO.Path]::GetRelativePath($root, $full).Replace('\','/').TrimEnd('/')
        if ($files -cnotcontains $relative -and -not ($files.Where({ $_.StartsWith("$relative/", [StringComparison]::Ordinal) }, 'First'))) {
            throw "Untracked or missing link target in $file"
        }
    }
}
Write-Output "PASS  $($files.Count) tracked paths, selected text patterns, JSON and local Markdown links."
& "$root/contracts/verify.ps1"

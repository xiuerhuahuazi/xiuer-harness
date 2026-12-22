#Requires -Version 7.5
# Run the copy in bundle/acceptance. The Windows kit can be moved to a clean test machine.
param([switch]$LocalQwen, [switch]$RequireTargets)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
if ($LocalQwen -and $env:CI) { throw 'Real models are disabled in CI.' }
$root = [IO.Directory]::CreateTempSubdirectory('xiuer-').FullName
$install = Join-Path $root '秀儿 工作台'
$data = Join-Path $root '本机 历史'
$tmp = Join-Path $root 'temporary'
$null = New-Item -ItemType Directory -Path $tmp
$old = @{}
foreach ($key in 'PATH','TEMP','TMP','TMPDIR','NODE_PATH','NODE_OPTIONS') {
    $old[$key] = [Environment]::GetEnvironmentVariable($key)
}
function Invoke-XiuerSetup([string]$Program, [string]$Arguments) {
    $process = Start-Process -FilePath $Program -ArgumentList ("/VERYSILENT /SUPPRESSMSGBOXES /NORESTART " + $Arguments) -PassThru -Wait
    if ($process.ExitCode -ne 0) { throw "Setup returned $($process.ExitCode)" }
}
function Install-XiuerFixture([string]$Version) {
    if ($IsWindows) {
        Invoke-XiuerSetup "$PSScriptRoot/$Version.exe" ('/DIR="' + $install + '"')
        if (!(Test-Path -LiteralPath "$install/xiuer-desktop.exe")) { throw 'Desktop executable missing' }
        $id = (Get-Content -Raw "$PSScriptRoot/test-id.txt").Trim()
        $entry = "HKCU:/Software/Microsoft/Windows/CurrentVersion/Uninstall/${id}_is1"
        $actual = (Get-ItemProperty -LiteralPath $entry).DisplayVersion
        if (($Version -eq 'old') -ne ($actual -eq '0.0.9')) { throw 'Unexpected installed version' }
    } else {
        if ($Version -eq 'new') {
            Move-Item -LiteralPath $app -Destination "$root/previous.app"
        }
        ditto "$PSScriptRoot/../macos/xiuer-harness.app" $app
        codesign --verify --strict $app
    }
}

Push-Location $root
try {
    $env:TMPDIR = $env:TEMP = $env:TMP = $tmp
    $env:NODE_PATH = $env:NODE_OPTIONS = $null
    if ($IsWindows) {
        $env:PATH = "$env:SystemRoot\System32;$env:SystemRoot"
        $resources = $install
        $node = "$resources/runtime/node.exe"
        $probe = "$PSScriptRoot/installed.exe"
    } elseif ($IsMacOS) {
        $env:PATH = '/usr/bin:/bin:/usr/sbin'
        $app = "$install/xiuer-harness.app"
        $resources = "$app/Contents/Resources"
        $node = "$resources/runtime/node"
        $probe = "$PSScriptRoot/installed"
    } else { throw 'Unsupported OS' }
    if (Get-Command node, pi -CommandType Application -ErrorAction SilentlyContinue) {
        throw 'Expected no system Node or Pi on the test PATH'
    }
    $check = Join-Path $PSScriptRoot 'check-install.mjs'
    & $probe missing $tmp "$root/missing"
    Install-XiuerFixture old
    & $probe seed $resources $data
    & $node $check legacy $data
    $history = Get-Item -Path "$data/history/pi/*.jsonl"
    $treeHash = (Get-FileHash -LiteralPath $history.FullName).Hash

    Install-XiuerFixture new
    if ((Get-FileHash "$resources/runtime/manifest.json").Hash -ne (Get-FileHash "$PSScriptRoot/manifest.json").Hash) {
        throw 'Installed manifest differs from build'
    }
    & $node $check verify
    if ($IsWindows -and $env:RUNNER_ENVIRONMENT -eq 'github-hosted' -and $env:GITHUB_ACTIONS -eq 'true') {
        # Only the disposable runner launches the production binary against its OS profile.
        $desktop = Start-Process -FilePath "$install/xiuer-desktop.exe" -PassThru
        try {
            # In PowerShell even [IntPtr]::Zero evaluates to true.
            $deadline = [DateTime]::UtcNow.AddSeconds(20)
            do {
                Start-Sleep -Milliseconds 100
                $desktop.Refresh()
                if ($desktop.HasExited) { throw "Desktop exited before showing a window, code $($desktop.ExitCode)" }
                if ([DateTime]::UtcNow -ge $deadline) { throw 'Timed out waiting for the installed main window' }
            } until ($desktop.MainWindowHandle -ne [IntPtr]::Zero -and $desktop.MainWindowTitle -eq 'xiuer-harness')
            if (!$desktop.WaitForInputIdle(15000)) { throw 'Installed main window did not become idle' }
            if (!$desktop.CloseMainWindow()) { throw 'Installed main window did not accept close' }
            if (!$desktop.WaitForExit(15000)) { throw 'Timed out closing installed desktop' }
            if ($desktop.ExitCode -ne 0) { throw "Installed desktop returned $($desktop.ExitCode)" }
            Write-Output 'PASS  A26 installed Windows desktop opened and closed'
        } finally {
            if (!$desktop.HasExited) { $desktop.Kill() }
        }
    }
    # Induce a late DDL conflict in a disposable clone. Recover from the saved
    # snapshot, remove only the synthetic conflict and read the original Pi tree.
    $damaged = Join-Path $root 'failure'
    Copy-Item -LiteralPath $data -Destination $damaged -Recurse
    & $node $check conflict $damaged
    & $probe migration-error $resources $damaged
    Move-Item "$damaged/history/index.sqlite3" "$damaged/history/failed.sqlite3"
    Move-Item "$damaged/history/pre-v2.sqlite3" "$damaged/history/index.sqlite3"
    & $node $check repair $damaged
    & $probe resume $resources $damaged
    Write-Output 'PASS  A26 recovered the old SDK session from the migration failure snapshot'
    & $probe resume $resources $data
    & $node $check upgraded $data
    if ((Get-FileHash -LiteralPath $history.FullName).Hash -ne $treeHash -or
        (Test-Path "$data/history/pre-v2.sqlite3")) { throw 'Migration modified the tree or left a stale copy' }

    if ($LocalQwen) {
        & $probe --local-qwen $resources "$root/qwen"
        Write-Output 'PASS  Installed local Qwen, one fixed prompt, completion and restart'
    } else {
        & $probe stress $resources "$root/stress"
        $rows = foreach ($i in 1..30) {
            $launch = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
            $line = & $probe sample $resources "$root/run-$i" $launch
            $sample = $line | ConvertFrom-Json
            if ($sample.cold -le 0 -or $sample.first -le 0 -or $sample.stop -le 0 -or
                $sample.settled -gt 5000) { throw "Invalid sample $i" }
            Write-Host "A24 $i $line"
            $sample
        }
        if ($rows.Count -ne 30) { throw 'Incomplete sample' }
        $p95 = [ordered]@{}
        $met = $true
        foreach ($entry in @{ cold = 4000; first = 150; stop = 200 }.GetEnumerator()) {
            $ms = ($rows.($entry.Key) | Sort-Object)[28]
            $p95[$entry.Key] = $ms
            if ($ms -gt $entry.Value) { $met = $false }
        }
        $result = [ordered]@{
            revision = (Get-Content -Raw "$PSScriptRoot/revision.txt").Trim()
            system = [Runtime.InteropServices.RuntimeInformation]::OSDescription
            arch = [Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
            logicalProcessors = [Environment]::ProcessorCount
            ci = [bool]$env:CI
            runtime = (Get-FileHash "$PSScriptRoot/manifest.json").Hash
            samplesMs = $rows
            p95Ms = $p95
            meetsTargets = $met
        }
        if ($IsWindows) {
            $result.memoryGiB = [math]::Round((Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory / 1GB, 1)
            $result.cpuCores = (Get-CimInstance Win32_Processor | Measure-Object -Property NumberOfCores -Sum).Sum
        } else {
            $result.memoryGiB = [math]::Round([double](sysctl -n hw.memsize) / 1GB, 1)
            $result.cpuCores = [int](sysctl -n hw.physicalcpu)
        }
        $result | ConvertTo-Json -Depth 5 | Set-Content "$PSScriptRoot/A24.json"
        Write-Output "A24 P95 ms $($p95 | ConvertTo-Json -Compress) targets met=$met"
        if (!$met -and $env:GITHUB_ACTIONS) {
            Write-Output '::warning title=A24 performance::A hosted P95 exceeded the target. See A24.json for all 30 samples.'
        }
        if ($RequireTargets -and !$met) { throw 'A24 performance limits exceeded' }
    }
    if ($IsWindows) {
        Invoke-XiuerSetup "$install/unins000.exe" ''
        if ((Test-Path "$install/xiuer-desktop.exe") -or (Test-Path $node)) { throw 'Incomplete uninstall' }
    } else {
        Remove-Item -LiteralPath $app -Force -Recurse
    }
    if ((Get-Content -Raw "$root/测试 项目/README.md") -cne 'synthetic' -or
        (Get-FileHash -LiteralPath $history.FullName).Hash -ne $treeHash) { throw 'Project or history changed' }
    Write-Output 'PASS  A26 isolated Chinese path, install, v1 upgrade, offline SDK history and uninstall'
} finally {
    try {
        if ($IsWindows -and (Test-Path "$install/unins000.exe")) {
            Invoke-XiuerSetup "$install/unins000.exe" ''
        }
    } finally {
        Pop-Location
        foreach ($key in $old.Keys) { [Environment]::SetEnvironmentVariable($key, $old[$key]) }
    }
    $deadline = [DateTime]::UtcNow.AddSeconds(3)
    while (Test-Path -LiteralPath $root) {
        try {
            Remove-Item -LiteralPath $root -Force -Recurse
        } catch [System.IO.IOException] {
            if (!$IsWindows -or ($_.Exception.HResult -band 0xffff) -ne 32 -or [DateTime]::UtcNow -ge $deadline) { throw }
            Start-Sleep -Milliseconds 50
        }
    }
}

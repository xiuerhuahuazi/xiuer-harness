#Requires -Version 7.5
# Read-only checks for the supplied bridge v1 fixtures. No Pi process or network.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$schema = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'bridge.v1.schema.json') -Raw -Encoding utf8
$examples = Join-Path $PSScriptRoot 'examples'
$knownKinds = (ConvertFrom-Json -InputObject $schema -AsHashtable).properties.kind.enum
function Assert-Contract([bool]$Condition, [string]$Reason) {
    if (-not $Condition) { throw "Contract: $Reason" }
}
function Get-TextDigest([string]$Text) {
    $bytes = [Text.Encoding]::UTF8.GetBytes($Text)
    return [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes)).ToLowerInvariant()
}
function Test-ExampleSequence([array]$Frames, [bool]$ExpectedDrop) {
    $first = $Frames[0]
    $phase = 'initial'
    $counters = @{rust=0; pi=0}
    $activeRun = ''
    $tools = @{}
    $reads = @{}
    $buffers = @{}
    $finals = @{}
    $history = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $writeCount = 0
    $verified = $null
    $outcome = ''
    $callResult = ''
    $offered = @('workspace_list','workspace_read')
    if ($first.body.mode -ceq 'confirm') { $offered += 'workspace_patch' }
    foreach ($f in $Frames) {
        $b = $f.body
        $side = $f.from
        $counters[$side]++
        Assert-Contract ($counters[$side] -eq $f.seq) 'sequence gap or duplicate'
        Assert-Contract ($first.epoch -ceq $f.epoch -and $first.sessionId -ceq $f.sessionId) 'cross-session frame'
        if ($f.Contains('runId') -and $f.kind -cne 'run.start') {
            Assert-Contract ($activeRun -ceq $f.runId) 'wrong run'
        }
        switch -CaseSensitive ($f.kind) {
            'session.open' {
                Assert-Contract ($phase -eq 'initial') 'open order'
                $phase = 'opening'
            }
            'history.item' {
                Assert-Contract ($phase -eq 'opening' -and $first.body.intent -eq 'resume') 'invalid history'
                Assert-Contract ($history.Count -lt 100 -and $history.Add($b.messageId)) 'duplicate or excess history'
            }
            'session.ready' {
                Assert-Contract ($phase -eq 'opening') 'ready order'
                Assert-Contract ($b.sdkVersion -ceq '1.10.0' -and $b.model -ceq $first.body.model -and $b.provider -ceq $first.body.provider) 'runtime mismatch'
                Assert-Contract (-not (Compare-Object -ReferenceObject $offered -DifferenceObject $b.activeTools -CaseSensitive)) 'tool set mismatch'
                if ($first.body.intent -eq 'resume') {
                    Assert-Contract ($first.body.piSessionId -ceq $b.piSessionId) 'wrong history'
                    Assert-Contract ($history.Count -gt 0) 'missing history'
                }
                Assert-Contract (-not $b.historyTruncated -or $history.Count -eq 100) 'invalid truncation'
                $phase = 'ready'
            }
            'run.start' {
                Assert-Contract ($phase -eq 'ready') 'run before ready'
                Assert-Contract ([Text.Encoding]::UTF8.GetByteCount($b.text) -le 32768 -and $b.text.Trim().Length -gt 0) 'invalid prompt'
                $activeRun = $f.runId
                $phase = 'starting'
            }
            'run.started' {
                Assert-Contract ($phase -eq 'starting') 'start ack order'
                $phase = 'running'
            }
            'run.retrying' { Assert-Contract ($phase -eq 'running') 'retry order' }
            'text.delta' {
                Assert-Contract ($phase -eq 'running' -and -not $finals.ContainsKey($b.messageId)) 'delta after final or outside run'
                $buffers[$b.messageId] += $b.delta
            }
            'message.final' {
                Assert-Contract ($phase -eq 'running' -and -not $finals.ContainsKey($b.messageId)) 'duplicate or misplaced final'
                # These fixtures have a lossless stream. A live UI uses the authoritative final.
                Assert-Contract ($buffers[$b.messageId] -ceq $b.text) 'example delta mismatch'
                $finals[$b.messageId]=$true
            }
            'tool.request' {
                Assert-Contract ($phase -eq 'running' -and $offered -ccontains $b.name) 'unauthorized tool'
                Assert-Contract (-not $tools.ContainsKey($b.toolCallId)) 'repeated tool request'
                if ($b.name -eq 'workspace_patch') {
                    Assert-Contract ($reads.ContainsKey($b.args.readToken)) 'unknown read token'
                    $base = $reads[$b.args.readToken]
                    Assert-Contract ($base.path -ceq $b.args.path) 'cross-file read token'
                    Assert-Contract ([regex]::Matches($base.text,[regex]::Escape($b.args.oldText)).Count -eq 1) 'example patch mismatch'
                }
                $tools[$b.toolCallId]=$b
            }
            'tool.result' {
                if ($b.name -eq 'workspace_patch' -and $b.ok -and $null -ne $verified) {
                    Assert-Contract ($verified.toolCallId -ceq $b.toolCallId -and
                        $verified.result.operationId -ceq $b.result.operationId -and
                        $verified.result.sha256 -ceq $b.result.sha256) 'conflicting receipt'
                    break
                }
                Assert-Contract ($tools.ContainsKey($b.toolCallId)) 'unmatched tool result'
                $request = $tools[$b.toolCallId]
                Assert-Contract ($request.name -ceq $b.name) 'tool name mismatch'
                if ($phase -eq 'cancelling') {
                    Assert-Contract (-not $b.ok -and $b.error.code -eq 'CANCELLED') 'late grant'
                }
                if ($b.ok -and $b.name -eq 'workspace_read') {
                    Assert-Contract ((Get-TextDigest $b.result.text) -ceq $b.result.sha256) 'read hash'
                    $reads[$b.result.readToken]=@{path=$request.args.path; text=$b.result.text}
                }
                if ($b.ok -and $b.name -eq 'workspace_patch') {
                    $a=$request.args
                    $after=$reads[$a.readToken].text.Replace($a.oldText,$a.newText)
                    Assert-Contract ((Get-TextDigest $after) -ceq $b.result.sha256) 'write hash'
                    $verified=$b
                    $writeCount++
                    Assert-Contract ($writeCount -eq 1) 'second write'
                    $callResult='VERIFIED'
                }
                if (-not $b.ok) { $callResult=$b.error.code }
                $tools.Remove($b.toolCallId)
            }
            'run.cancel' {
                Assert-Contract ($phase -in @('starting','running')) 'cancel order'
                $phase='cancelling'
            }
            'run.settled' {
                Assert-Contract ($phase -in @('running','cancelling','starting') -and $tools.Count -eq 0) 'unfinished call'
                if ($phase -eq 'cancelling') { Assert-Contract ($b.outcome -eq 'cancelled') 'cancel result' }
                $outcome=$b.outcome
                $phase='settled'
            }
            'session.close' {
                if ($phase -eq 'ready' -and $first.body.intent -eq 'resume') {
                    $outcome = 'inspected'
                } else {
                    Assert-Contract ($phase -eq 'settled') 'close before settle'
                }
                $phase='closing'
            }
            'session.closed' {
                Assert-Contract ($phase -eq 'closing') 'unexpected close'
                $phase='closed'
            }
            'worker.error' {
                Assert-Contract ($phase -eq 'opening') 'fixture startup error order'
                $outcome='fatal'
                $phase='fatal'
            }
            default { throw "Unknown kind $($f.kind)" }
        }
    }
    if ($ExpectedDrop) {
        Assert-Contract ($phase -eq 'running' -and $tools.Count -eq 1 -and $tools['t2'].name -eq 'workspace_patch') 'wrong interruption point'
        return 'interrupted/pending'
    }
    Assert-Contract ($phase -in @('closed','fatal')) 'incomplete trace'
    return "$outcome/$callResult"
}
$expected=@('completed/VERIFIED','cancelled/CANCELLED','completed/CONFLICT','completed/DENIED','interrupted/pending','completed/','fatal/','failed/','completed/','inspected/','completed/','completed/DENIED','completed/APPROVAL_EXPIRED','completed/VERIFIED','failed/')
$traces=@(Get-ChildItem -LiteralPath $examples -Filter '*.jsonl' -File | Where-Object Name -Match '^[0-9]{2}-' | Sort-Object Name)
Assert-Contract ($traces.Count -eq $expected.Count) 'fixture inventory'
$seen=@{}
$valid=0
$index=0
foreach ($file in $traces) {
    $frames = @(foreach ($line in (Get-Content -LiteralPath $file.FullName -Encoding utf8)) {
        Assert-Contract (Test-Json -Json $line -Schema $schema) "invalid $($file.Name)"
        $record = ConvertFrom-Json -InputObject $line -AsHashtable
        $seen[$record.kind]=$true
        $valid++
        $record
    })
    $actual=Test-ExampleSequence $frames ($index -eq 4)
    Assert-Contract ($expected[$index] -ceq $actual) "wrong outcome $($file.Name)"
    Write-Output "OK  $($file.Name)  $actual"
    $index++
}
Assert-Contract (-not (Compare-Object $knownKinds @($seen.Keys) -CaseSensitive)) 'incomplete kind coverage'
$invalid=0
foreach ($line in (Get-Content -LiteralPath (Join-Path $examples 'invalid-frames.jsonl') -Encoding utf8)) {
    Assert-Contract (Test-Json -Json $line) 'fixture must contain parseable JSON'
    Assert-Contract (-not (Test-Json -Json $line -Schema $schema -ErrorAction SilentlyContinue)) 'bad frame accepted'
    $invalid++
}
Assert-Contract ($valid -eq 160 -and $invalid -eq 24) 'fixture count'
$mutations=@('sequence gap or duplicate','cross-session frame','tool set mismatch','unknown read token','conflicting receipt','cross-file read token','example patch mismatch','late grant','unmatched tool result','runtime mismatch','wrong history','duplicate or excess history','invalid truncation')
foreach ($check in $mutations) {
    $fixture = if ($check -eq 'conflicting receipt') { 13 } elseif ($check -in @('wrong history','duplicate or excess history','invalid truncation')) { 9 } else { 0 }
    $f=@(Get-Content -LiteralPath $traces[$fixture].FullName -Encoding utf8 | ForEach-Object {ConvertFrom-Json -InputObject $_ -AsHashtable})
    switch ($check) {
        'sequence gap or duplicate' { $f[3].seq=44 }
        'cross-session frame' { $f[4].epoch='obsolete' }
        'tool set mismatch' { $f[1].body.activeTools=@('workspace_list','workspace_read') }
        'unknown read token' { $f[6].body.args.readToken='unseen' }
        'conflicting receipt' { $f[8].body.result.operationId='another' }
        'cross-file read token' { $f[6].body.args.path='other.md' }
        'example patch mismatch' { $f[6].body.args.oldText='absent' }
        'late grant' {
            $cancel=ConvertFrom-Json -InputObject (Get-Content -LiteralPath $traces[1].FullName -Encoding utf8)[7] -AsHashtable
            $cancel.epoch=$f[0].epoch
            $cancel.runId=$f[2].runId
            $f[7].seq++
            $f[12].seq++
            $f=@($f[0..6]) + @($cancel) + @($f[7..13])
        }
        'unmatched tool result' { $f[7].body.toolCallId='t1' }
        'runtime mismatch' { $f[1].body.model='sdk-fixture' }
        'wrong history' { $f[3].body.piSessionId='unrelated' }
        'duplicate or excess history' { $f[2].body.messageId=$f[1].body.messageId }
        'invalid truncation' { $f[3].body.historyTruncated=$true }
    }
    $reason=''
    try { $null=Test-ExampleSequence $f $false } catch { $reason=$_.Exception.Message }
    Assert-Contract ($reason -ceq "Contract: $check") "unexpected mutation response $check $reason"
}
Write-Output "PASS  $valid valid frames, $invalid invalid frames, $($seen.Count) message kinds, $($mutations.Count) sequence checks."

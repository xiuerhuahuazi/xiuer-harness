#Requires -Version 7.5
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/policy.ps1"

$valid = @{
    head = @{ ref = 'codex/12-update-fixtures' }
    title = 'test(bridge): cover interrupted runs'
    body = @'
Closes #12

## 改动
添加样例
## 验收
通过离线检查
## 回退
通过 PR 撤销变更
'@
}
Assert-PullRequestRecord $valid
$invalid = @(
    @{ head = @{ ref = 'main' } }
    @{ title = 'update' }
    @{ body = $valid.body.Replace('Closes #12', 'Closes #') }
    @{ body = $valid.body.Replace('添加样例', '') }
    @{ body = $valid.body.Replace('通过离线检查', '<!-- pending -->') }
    @{ body = $valid.body.Replace('## 回退', '## 其他') }
)
foreach ($change in $invalid) {
    $record = $valid.Clone()
    foreach ($key in $change.Keys) { $record[$key] = $change[$key] }
    try { Assert-PullRequestRecord $record } catch { continue }
    throw 'Accepted an incomplete PR record.'
}
foreach ($path in 'app/.env.local','Auth.JSON','.ssh/config','cache/run.jsonl','store.sqlite-wal','local/test.pfx','data/app.log') {
    if (-not (Test-PrivatePath $path)) { throw "Missed private test path $path" }
}
foreach ($path in '.env.example','contracts/examples/01-approved.jsonl','Cargo.lock','docs/keys.md') {
    if (Test-PrivatePath $path) { throw "Unexpected rejection of test path $path" }
}
Write-Output 'PASS  PR record and private path tests.'

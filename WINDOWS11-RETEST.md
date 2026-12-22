# Windows 11 实机复测

[任务 #31](https://github.com/xiuerhuahuazi/xiuer-harness/issues/31) 承接 [#29](https://github.com/xiuerhuahuazi/xiuer-harness/issues/29) 和 [PR #30](https://github.com/xiuerhuahuazi/xiuer-harness/pull/30#issuecomment-7947017996)。本次基线为 `f4bdd15bef8ca60b2a2b9d46d9869dba816bb7ef`，复测分支只增加文档。上次 Windows Server 的首段显示 P95 为 406.39 毫秒，4 轮超过 150 毫秒。请保留本次所有轮次，包括超限样本。

**分开构建和验收。** 在有工具链的 Windows 开发环境构建，复制到无全局 Node 和 Pi 的 Windows 11 x64 干净测试用户。只做确定性离线测试，无需密钥、Ollama 或真实项目。首次构建会联网下载锁定的依赖。不要在常用账号上进行卸载或升级测试。

## 1. 在 Windows 构建机拉取

使用 PowerShell 7.5 以上和 Git，在空目录中执行。按[源码运行说明](README.md)准备 Node 24.23.0、npm 11.21.3、Rust 1.100.1 MSVC x64、Visual Studio C++ 桌面开发工具、Windows SDK、WebView2、Inno Setup 6.7。拉取后将完整提交号与 PR 中的复测版本核对。

```powershell
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
git clone --single-branch --branch codex/31-windows11-retest https://github.com/xiuerhuahuazi/xiuer-harness.git xiuer-win11
Set-Location ./xiuer-win11
git rev-parse HEAD
git diff --exit-code f4bdd15bef8ca60b2a2b9d46d9869dba816bb7ef HEAD -- . ':(exclude)WINDOWS11-RETEST.md'
if (git status --porcelain) { throw '请使用干净的复测副本' }
./scripts/check.ps1
./scripts/verify-desktop.ps1
```

构建机也会运行一次安装与性能检查。把 `target/release/bundle` 中的以下两项完整复制到测试机的同一空目录，保留目录结构。只在可信机器间转移，无需将程序上传到 Issue。

- 整个 `acceptance` 目录，含测试安装器、脚本、校验清单和构建号。
- `windows/xiuer-harness-setup.exe`，供实际候选包安装复核。

## 2. A24 指定机器的 30 轮测量

在 Windows 11 x64、4 核、16 GB、SSD、WebView2、PowerShell 7.5 以上的交互桌面执行。核对实际系统版本、物理核心数、内存和测试目录及临时目录所在磁盘。配置不符时，结果标为补充测量。保持桌面解锁。进入复制后的目录，确认 `acceptance` 和 `windows` 并列。

```powershell
$ErrorActionPreference = 'Stop'
if (!$IsWindows -or $env:CI) { throw '请使用本机 Windows 交互桌面' }
if (Get-Command node, pi -ErrorAction SilentlyContinue) { throw '请换用无全局 Node 和 Pi 的干净测试用户' }
$kit = (Resolve-Path ./acceptance).Path
$revision = (Get-Content -Raw -LiteralPath "$kit/revision.txt").Trim()
if ($revision -cnotmatch '^[a-f0-9]{40}$') { throw '请使用干净构建' }
$revision
(Get-FileHash -LiteralPath ./windows/xiuer-harness-setup.exe -Algorithm SHA256).Hash
$results = New-Item -ItemType Directory -Path ("results-" + [guid]::NewGuid().ToString('N'))
$sample = Join-Path $kit 'A24.json'
if (Test-Path -LiteralPath $sample) {
    Move-Item -LiteralPath $sample -Destination "$results/before-run.json"
}
try {
    & "$kit/verify-installed.ps1" -RequireTargets
} finally {
    if (Test-Path -LiteralPath $sample) {
        Copy-Item -LiteralPath $sample -Destination "$results/A24.json"
        $data = Get-Content -Raw -LiteralPath "$results/A24.json" | ConvertFrom-Json
        if ($data.revision -cne $revision -or $data.ci -or $data.samplesMs.Count -ne 30) {
            throw '构建号、运行环境或样本数不符'
        }
        foreach ($key in 'cold','first','stop') {
            $p95 = ($data.samplesMs.$key | Sort-Object)[28]
            if ($p95 -ne $data.p95Ms.$key) { throw "P95 不一致 $key" }
            "$key = $p95 ms"
        }
    } else {
        Write-Warning '本轮没有产生 A24.json，不能使用构建机或上一轮的结果'
    }
    $results.Name
}
```

[随包脚本](scripts/verify-installed.ps1)每轮启动新进程，按每列升序的第 29 个值计算 P95。上限分别为冷启动 4000、首段显示 150、停止反馈 200 毫秒。超限会报错，仍保留本轮 `results-*/A24.json`。不要提交 `before-run.json`。若脚本在性能检查处失败，卸载后的保留断言可能未执行，不能据此填 A26 通过。

## 3. A26 实际候选包与 A22 代理

1. **A26 安装**。使用全新 Windows 11 测试用户，运行 `windows/xiuer-harness-setup.exe`，选含空格和中文的独立目录。从开始菜单打开，关闭后重新打开。确认可以启动而无需全局 Node 或 Pi。
2. **A26 升级**。另在有真实旧版和合成会话的隔离用户中，退出旧版并备份测试历史。在原位置升级，确认旧会话可读、项目未变。退出后从「已安装的应用」卸载，检查项目与历史仍保留。缺少旧版时将该项记为未测。随包的 `old.exe` 和 `new.exe` 使用同一程序模拟旧数据，仅供自动化验证。
3. **A22 代理**。在已预设手动 HTTP 代理的隔离用户里启动候选版。打开「设置 → 网络诊断」，记录「在线模型代理」的来源。只在应用内填入测试代理并点击「应用」，应显示「本次应用指定」。点击「恢复跟随系统」，应回到「系统手动代理」。比较前后系统设置，确认一致。不要点击「测试连接」、提交消息、添加密钥或更改系统代理。若环境使用 PAC 或命中系统例外，单列实际状态。

## 4. 回填到原任务

在 [#31](https://github.com/xiuerhuahuazi/xiuer-harness/issues/31) 留下以下结果，关联 [#23](https://github.com/xiuerhuahuazi/xiuer-harness/issues/23)、[#25](https://github.com/xiuerhuahuazi/xiuer-harness/issues/25)、[#27](https://github.com/xiuerhuahuazi/xiuer-harness/issues/27) 和 [#29](https://github.com/xiuerhuahuazi/xiuer-harness/issues/29)。仅附本轮脱敏的 A24.json，省略用户名、绝对路径、设备标识、代理地址、会话内容和日志。

| 记录 | 实机结果 |
|---|---|
| 完整提交号、候选安装器 SHA-256 | 待填 |
| Windows 版本、架构、物理核心数、内存、SSD、无全局 Node 和 Pi | 待填 |
| A24 样本数、三项 P95 毫秒、超限轮次、脚本退出结果 | 待测 |
| A26 中文路径、开始菜单、重启、旧版版本号、历史和项目、卸载 | 待测 |
| A22 系统来源、应用覆盖、恢复、系统设置前后一致 | 待测 |
| 未测条件、失败步骤、证据链接 | 待填 |

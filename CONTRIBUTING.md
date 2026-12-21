# xiuer-harness 开发与发布规则

## 开始一项任务

1. 先建或认领一个 [Issue](https://github.com/xiuerhuahuazi/xiuer-harness/issues)，写清目标、范围、依赖、验收和风险。产品任务标注 [Txx 和 Axx](DELIVERY.md) 及 [Rxx](SPEC.md)。仓库维护直接写可复跑的检查。
2. 从最新 `main` 建立 `codex/*` 分支，建议使用 `codex/<Issue 编号>-<简述>`。每个分支和 PR 只解决一个可独立验收的问题。
3. 使用 Conventional Commits 格式组织提交和 PR 标题。可以用 `feat(harness): 支持取消运行` 或 `test(bridge): 增加断管样例`。把实现、对应测试和必要的文档一起交付。
4. 改动授权、数据外发、凭据、存储、运行时或协议时，先在 Issue 说明影响和迁移方式，确认后再实现。同步更新规格、受影响的契约、正反例与验收项。引擎适配器不得绕过 Rust 的权限决策。

## 提交前检查

在 Git 工作区使用 PowerShell 7.5 或以上版本。先检查将要公开的文件和提交者邮箱，显式暂存相关文件，再执行下列命令。

```powershell
git diff --cached --check
git diff --cached --stat
./scripts/check.ps1
./scripts/verify-desktop.ps1
```

检查脚本按 Git 索引列出文件、读取工作区内容。推送前确认没有遗漏的未暂存改动。检查覆盖敏感路径和部分凭据格式、JSON、Markdown 本地链接、PR 规则自测与协议样例。模式匹配无法识别所有秘密。提交前人工查看完整差异，禁止上传真实会话、密钥、用户目录、代理配置、未脱敏日志和客户文件。

## 从 PR 到 main

- 按 [PR 模板](https://github.com/xiuerhuahuazi/xiuer-harness/blob/main/.github/pull_request_template.md) 创建草稿。单独一行写 `Closes #123`，替换成实际 Issue 编号。保留「改动」「验收」「回退」三个二级标题，填写实际内容，删掉提示。
- 验收写明运行环境、命令、用例、结果、证据及尚未覆盖的部分。测试使用临时目录和确定性模拟数据。真实提供商验证只在取得授权的独立环境进行。
- 就绪后转为可审核状态。检查最终差异、关联 Issue 和测试记录，解决所有讨论。若 `main` 已推进，先把最新主分支合入任务分支并重跑 CI。
- 当前为单人维护，强制批准数为 0。只有最新 `Windows CI` 成功且讨论已解决时才可以 **Squash and merge**。保留 PR 编号与 Issue 引用。合并后检查主分支运行结果并把验收证据补回原任务。
- 除初始化所需的唯一空提交外，`main` 只接受 PR。禁止直推、强推、删除和绕过检查。出错时从当前主分支新建修复或回退 PR，引用原 PR 并说明数据恢复方案。撤销代码不会还原磁盘数据。

[主分支规则文件](https://github.com/xiuerhuahuazi/xiuer-harness/blob/main/.github/rulesets/main.json) 记录 GitHub 端的预期配置，合入文件本身不会改动线上设置。规则变更需单独记录原因和验证结果。替换必需检查时，先让新检查在 PR 成功运行，再切换仓库设置，最后移除旧检查。

## CI 与交付阶段

| 时点 | 必须完成的验证 |
| --- | --- |
| 当前（T01） | 每个面向 main 的 PR 及 main 推送并行运行 Windows CI 和 macOS CI，覆盖仓库与契约检查、锁定安装、Rust 格式与 Clippy、测试、前端及适配器类型检查和测试、原生 Release 构建。主分支保护仍要求 Windows CI |
| PR 记录 | 另验分支、标题、Issue 引用格式及三个必填章节。合并前人工核对 Issue 对应关系与验收证据 |
| T02–T09 | 随任务加入管道、取消、权限、会话、写入冲突与恢复回归。T08 验收前只对临时目录测试写入 |
| T10 与首版 | 在干净 Windows 环境验证安装、升级和卸载，完成 A01–A26，记录构建号、环境、结果与证据。正式发布须另行确认 |

工作流只申请读取仓库内容的权限。外部 Action 固定到已核对的完整提交号。PR 不接触模型密钥或发布凭据，禁止把 PR 标题或正文拼接成命令。

## 手动生成规格候选包

1. 在 [Actions → Specification candidate](https://github.com/xiuerhuahuazi/xiuer-harness/actions/workflows/candidate.yml) 选择 `Run workflow` 和 `main`，核对准备交付的提交。工作流拒绝其他分支和标签。
2. 工作流重跑检查，从该提交导出五份文档与 `contracts/`，解压后再次执行协议验证。下载该次运行的 artifact，解开外层压缩文件，保留同名的 ZIP 与 `.sha256` 文件。保留期设为 14 天。
3. 在只含这对文件的目录运行以下命令，核对摘要和文件名中的提交号。将运行链接、提交号与结果写回 Issue。

```powershell
$zip = Get-Item -Path ./xiuer-harness-spec-*.zip
$expected = (Get-Content -LiteralPath "$($zip.FullName).sha256" -Raw).Split(' ')[0]
if ((Get-FileHash -LiteralPath $zip.FullName -Algorithm SHA256).Hash -ne $expected) {
    throw '候选包摘要不匹配'
}
$zip.Name
```

此流程只生成规格资料，不创建标签、GitHub Release 或安装包。正式发布前还需确认版本、源提交、签名与回退方案。

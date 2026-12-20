# xiuer-harness

[![Windows CI](https://github.com/xiuerhuahuazi/xiuer-harness/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/xiuerhuahuazi/xiuer-harness/actions/workflows/ci.yml)

**一个由用户控制本机操作的 Agent Harness。** 你选择项目，查看智能体想读取或修改的内容，再决定是否批准这一次写入。遇到中断，Harness 先核对磁盘上的实际结果，再允许下一次修改。

当前为 **规格 v0.1 和离线契约验证阶段**。桌面应用、真实引擎接入和安装包尚未交付。

## 设计边界

| 组件 | 负责什么 |
| --- | --- |
| Rust Harness | 管理任务、工作区、权限、文件操作、审计和恢复。只有这一层可以执行已批准的本机写入 |
| Windows 桌面端 | 首个交互入口。通过 Tauri 2 和 React 展示对话、工具调用、差异和审批 |
| Pi 适配器 | 首个引擎接入。通过独立 Node.js 进程调用 Pi SDK，把事件和工具请求交给 Harness |

例如要修改一行 README，Harness 会核对读取时的文件版本并展示差异。用户批准后，如果外部编辑器已经改过文件，本次写入终止，新的差异需要重新批准。

## 现在可以验证什么

在仓库根目录或解压后的规格目录中，用 PowerShell 7.5 或更高版本运行以下命令。无需模型密钥、Pi 或网络。

```powershell
./contracts/verify.ps1
```

成功时最后一行应为 `PASS  85 valid frames, 12 invalid frames, 15 message kinds, 6 sequence checks.`。这些样例覆盖协议和部分时序。真实文件权限、进程停止和崩溃恢复由后续产品测试验证。

## 参与开发

- [产品规格](SPEC.md) 定义 R01–R12 和信任边界。
- [接口契约](BRIDGE.md) 与 [JSON Schema](contracts/bridge.v1.schema.json) 定义桌面端、Rust 和首个引擎适配器之间的通信。
- [开发与验收](DELIVERY.md) 列出 T01–T10 的依赖关系及 A01–A26 的通过条件。首个演示由 T01–T03 组成。
- [开发规则](CONTRIBUTING.md) 说明 Issue、分支、PR、必需检查和候选包流程。

按时间查看 [已合并的 PR](https://github.com/xiuerhuahuazi/xiuer-harness/pulls?q=is%3Apr+is%3Amerged) 和 [工作流记录](https://github.com/xiuerhuahuazi/xiuer-harness/actions)。

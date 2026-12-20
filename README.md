# xiuer-harness

[![Windows CI](https://github.com/xiuerhuahuazi/xiuer-harness/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/xiuerhuahuazi/xiuer-harness/actions/workflows/ci.yml)

**一个由用户控制本机操作的 Agent Harness。** 你选择项目，查看智能体想读取或修改的内容，再决定是否批准这一次写入。遇到中断，Harness 先核对磁盘上的实际结果，再允许下一次修改。

**当前进度为 T01。** 可在 Windows x64 构建并打开离线预览，展开查看桌面窗口、工作区权限和引擎适配器的状态。会话、项目选择、模型调用和安装包将在后续任务实现。

## 从源码运行

在 Windows 11 x64 准备 [Tauri 的 Windows 前置组件](https://v2.tauri.app/start/prerequisites/)（Visual Studio 2022 的 C++ 桌面开发工具、Windows SDK 和 WebView2）、[rustup](https://rust-lang.org/tools/install/) 的 MSVC 主机、[Node.js 24.23.0](https://nodejs.org/dist/v24.23.0/) 及其原配 npm 11.21.3、Git 和 PowerShell 7.5 以上版本。进入仓库后 rustup 会按 `rust-toolchain.toml` 选择 Rust 1.100.1、Clippy 和 rustfmt。

在完整的 Git 工作区根目录运行以下命令。首次安装需要联网获取依赖。脚本按锁文件重装本项目的 node_modules，执行类型检查、测试、构建和 Rust 检查。无需模型密钥。

```powershell
./scripts/check.ps1
./scripts/verify-windows.ps1
./target/release/xiuer-desktop.exe
```

代码修改后可以用 `npm.cmd run desktop` 重建界面与适配器并启动调试版。只运行前端构建时不会生成原生程序。详细命令和验收范围见 [交付说明](DELIVERY.md)。

## 设计边界

| 组件 | 负责什么 |
| --- | --- |
| Rust Harness | 管理任务、工作区、权限、文件操作、审计和恢复。只有这一层可以执行已批准的本机写入 |
| Windows 桌面端 | 首个交互入口。通过 Tauri 2 和 React 展示对话、工具调用、差异和审批 |
| Pi 适配器 | 首个引擎接入。通过独立 Node.js 进程调用 Pi SDK，把事件和工具请求交给 Harness |

例如要修改一行 README，Harness 会核对读取时的文件版本并展示差异。用户批准后，如果外部编辑器已经改过文件，本次写入终止，新的差异需要重新批准。

## 单独验证通信契约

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

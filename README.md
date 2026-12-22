# xiuer-harness

[![桌面 CI](https://github.com/xiuerhuahuazi/xiuer-harness/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/xiuerhuahuazi/xiuer-harness/actions/workflows/ci.yml)

**一个由用户控制本机操作的 Agent Harness。** 你选择项目，查看智能体想读取或修改的内容，再决定是否批准这一次写入。遇到中断，Harness 先核对磁盘上的实际结果，再允许下一次修改。

**当前为 T01 本机预览。** Windows 和 macOS 共用一个桌面工作台。选择「梳理项目结构」并按 Enter，可以查看或停止模拟回复。用 Ctrl+K（Mac 用 ⌘K）搜索示例会话和草稿。设置中可切换浅色、深色或跟随系统。

示例项目和回复来自应用内置数据。预览不打开本机项目、不调用模型、不跨设备同步。草稿、会话和外观选择仅保留在当前窗口内存，刷新或退出即清空。

## 从源码运行

两端都需要 Git、PowerShell 7.5 以上版本、[Node.js 24.23.0](https://nodejs.org/dist/v24.23.0/) 及其原配 npm 11.21.3、[rustup](https://rust-lang.org/tools/install/)。进入仓库后 rustup 会按 `rust-toolchain.toml` 选择 Rust 1.100.1、Clippy 和 rustfmt。

| 系统 | [原生构建环境](https://v2.tauri.app/start/prerequisites/) | 构建后打开 |
| --- | --- | --- |
| Windows 11 x64 | Visual Studio 2022 的 C++ 桌面开发工具、Windows SDK、WebView2、Rust MSVC 主机 | `target/release/xiuer-desktop.exe` |
| macOS | Xcode 命令行工具、与本机架构匹配的 Rust Apple Darwin 主机 | `target/release/bundle/macos/xiuer-harness.app` |

在完整的 Git 工作区根目录启动 `pwsh`，运行以下命令。首次安装需要联网获取依赖。脚本按锁文件重装本项目的 node_modules，执行类型检查、测试和原生构建。无需模型密钥。

```powershell
./scripts/check.ps1
./scripts/verify-desktop.ps1
```

Mac 应用仅做本机临时签名，未公证。两端产物均供开发验证。代码修改后可以用 `npm run desktop`（Windows 可用 `npm.cmd run desktop`）重建资源并启动调试版。详细命令和验收范围见 [交付说明](DELIVERY.md)。

## 设计边界

| 组件 | 负责什么 |
| --- | --- |
| Rust Harness | 管理任务、工作区、权限、文件操作、审计和恢复。只有这一层可以执行已批准的本机写入 |
| 桌面工作台 | 两端共用 React 视图与交互，Tauri 2 提供原生窗口。当前接入内存示例，后续由 Rust 提供运行快照和事件 |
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

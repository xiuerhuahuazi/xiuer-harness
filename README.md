# xiuer-harness

[![桌面 CI](https://github.com/xiuerhuahuazi/xiuer-harness/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/xiuerhuahuazi/xiuer-harness/actions/workflows/ci.yml)

**一个由用户控制本机操作的 Agent Harness。** 你选择项目，查看智能体想读取或修改的内容，再决定是否批准这一次写入。遇到中断，Harness 先核对磁盘上的实际结果，再允许下一次修改。

**当前为 T06 本机只读版。** Windows 和 macOS 共用桌面工作台，各自保存历史，默认离线。选择「打开文件夹」，核对系统窗口中的路径并点「允许只读」。如果只想聊天，选择「使用临时项目」，它不会授予系统临时目录的读取权限。

- 选择本机 Qwen 后，可点击「查看项目目录」并发送，或询问某个文件。卡片会显示相对路径、访问结果和耗时。「会话详情」可以复制路径、回看工具记录。
- 每次只列一层目录，最多显示前 200 项。只读不超过 128 KiB 的 UTF-8 文本。链接、常见凭据和临时文件会被过滤。普通文件内仍可能含有秘密，请仅选择适合交给当前模型的文件夹。
- 授权绑定到这个目录，重启后保留。旧版演示项目需重新「打开文件夹」并确认才能读取。删除会话不会取消项目的只读授权。当前版本不能修改项目文件。

按 Enter 发送，Shift+Enter 换行。试试 `/retry` 观察第一段文字后的重试，或发送 `/wait` 后点击停止。用 Ctrl+K（Mac 用 ⌘K）搜索会话和草稿。切换会话保留草稿，刷新从本机 Rust 进程恢复已发送的消息和任务状态。未发送草稿与外观设置在刷新时清空。重启后恢复已完成的对话，未完成的任务会标为中断，应用不会自动续发。

### 本机历史

- 从左栏打开会话。重启时展示 Pi 当前分支最近 100 条消息。项目被移走或原路径换成其他目录时，历史仍可查看，继续发送需要重新选择项目。新目录有独立的会话和授权。
- 在「设置 → 本机历史」查看保存位置。会话可能包含提示词、回复、目录清单和读取的文件正文。需要清除时，等任务结束，打开右上角「会话详情」，点击「清除本机会话」并在系统窗口确认。其他会话、项目文件和系统凭据保留。待核对的操作会阻止清除。
- T05 首次启动会新建本机索引。旧版退出后已清空的内存会话无法导入。创建 Qwen 会话后请使用支持该模型的版本，早期 T05 演示版无法加载含新提供商的索引。

### 使用本机 Qwen

在这台电脑上启动 Ollama，确认本机已安装支持工具的 `qwen3-8b:latest`。打开项目，点击输入框下方的模型名，选择「本机 Qwen3 8B」。关闭设置，点击「填入测试消息」，确认草稿后手动发送。首次加载模型可能较慢，生成时可以点停止。

- 只连接 `127.0.0.1:11434`，无需 API 密钥。提示词和当前分支的上下文会传给本机 Ollama。请确保该端口由你信任的本机服务使用。
- 开发版默认仍为离线模拟。切换提供商会新开会话。退出再打开可恢复本机 Qwen 的历史，单纯浏览不会连接模型服务。
- 模型名需与上方标签完全一致。若服务未启动、缺少模型或模型标记为远程，请检查本机配置。应用不会自动拉取模型、连接其他电脑或改用云端模型。

### 切换模型

- 点击输入框下方的模型名，或打开「设置 → 模型与授权」。选「Pi SDK 模拟」可离线验证真实 SDK 的流式订阅。模拟选项只出现在开发构建中。
- 在线试用需另行授权和独立测试账户。选择 OpenAI 模型会新开空白会话。点击「添加密钥」，只在系统窗口输入 API 密钥。macOS 使用钥匙串，Windows 使用本机凭据管理器。应用不读取 Codex 登录信息。
- 阅读发送说明后，按项目决定是否允许。提示词、历史上下文及工具结果可能发往 OpenAI，调用可能计费。点击「填入测试消息」只填充草稿，点击「发送」或按 Enter 才会请求模型。无需联网即可完成所有自动化测试。
- 授权可随时撤回，退出时自动失效。密钥保留到手动移除。重启后浏览历史无需重新授权。若要续聊，需再次确认发送，所选模型会收到当前分支的上下文。

## 从源码运行

两端都需要 Git、PowerShell 7.5 以上版本、[Node.js 24.23.0](https://nodejs.org/dist/v24.23.0/) 及其原配 npm 11.21.3、[rustup](https://rust-lang.org/tools/install/)。进入仓库后 rustup 会按 `rust-toolchain.toml` 选择 Rust 1.100.1、Clippy 和 rustfmt。

| 系统 | [原生构建环境](https://v2.tauri.app/start/prerequisites/) | 构建后打开 |
| --- | --- | --- |
| Windows 11 x64 | Visual Studio 2022 的 C++ 桌面开发工具、Windows SDK、WebView2、Rust MSVC 主机 | `target/debug/xiuer-desktop.exe` |
| macOS | Xcode 命令行工具、与本机架构匹配的 Rust Apple Darwin 主机 | `target/debug/bundle/macos/xiuer-harness.app` |

在完整的 Git 工作区根目录启动 `pwsh`，运行以下命令。首次安装需要联网获取依赖。脚本按锁文件重装本项目的 node_modules，执行类型检查、测试和原生构建。无需模型密钥。

```powershell
./scripts/check.ps1
./scripts/verify-desktop.ps1
```

本机演示版使用开发时定位的 Node 和源码树内的适配层，请保留这两处环境，仅在可信的开发副本使用测试密钥。代码修改后可以用 `npm run desktop`（Windows 可用 `npm.cmd run desktop`）重建资源并启动。脚本同时校验 Release 构建，缺少应用内运行时资源的 Release 产物会明确提示不可用。T10 再验收随包运行时。Mac 应用仅做本机临时签名，未公证。详细命令见 [交付说明](DELIVERY.md)。

## 设计边界

| 组件 | 负责什么 |
| --- | --- |
| Rust Harness | 管理任务、工作区、权限、文件操作、审计和恢复。只有这一层可以执行已批准的本机写入 |
| 桌面工作台 | 两端共用 React 视图与交互，Tauri 2 提供原生窗口。桌面通过 Rust 快照和事件显示运行状态，独立浏览器预览使用内置示例 |
| Pi 适配器 | 首个引擎接入。通过独立 Node.js 进程调用 Pi SDK，把事件和工具请求交给 Harness |

例如要修改一行 README，Harness 会核对读取时的文件版本并展示差异。用户批准后，如果外部编辑器已经改过文件，本次写入终止，新的差异需要重新批准。

## 单独验证通信契约

在仓库根目录或解压后的规格目录中，用 PowerShell 7.5 或更高版本运行以下命令。无需模型密钥、Pi 或网络。

```powershell
./contracts/verify.ps1
```

成功时最后一行应为 `PASS  124 valid frames, 18 invalid frames, 15 message kinds, 10 sequence checks.`。这些样例覆盖协议和部分时序。原生文件访问、停止和恢复另见 [T06 验收](DELIVERY.md#t06-只读工作区验收)。

## 参与开发

- [产品规格](SPEC.md) 定义 R01–R12 和信任边界。
- [接口契约](BRIDGE.md) 与 [JSON Schema](contracts/bridge.v1.schema.json) 定义桌面端、Rust 和首个引擎适配器之间的通信。
- [开发与验收](DELIVERY.md) 列出 T01–T10 的依赖关系及 A01–A26 的通过条件。首个演示由 T01–T03 组成。
- [开发规则](CONTRIBUTING.md) 说明 Issue、分支、PR、必需检查和候选包流程。

按时间查看 [已合并的 PR](https://github.com/xiuerhuahuazi/xiuer-harness/pulls?q=is%3Apr+is%3Amerged) 和 [工作流记录](https://github.com/xiuerhuahuazi/xiuer-harness/actions)。

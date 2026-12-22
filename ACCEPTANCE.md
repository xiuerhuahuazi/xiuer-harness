# A01–A26 回归记录

[任务 #27](https://github.com/xiuerhuahuazi/xiuer-harness/issues/27) 以 [T10 的 b488658](https://github.com/xiuerhuahuazi/xiuer-harness/commit/b488658244c87c28a07ba362735058cd6a42c34f) 为产品基线。判据见[验收矩阵](DELIVERY.md#验收矩阵)和[规格](SPEC.md)。下表记录本机自动化及人工复核范围。关联 PR 单列最终提交的两端 CI、平台专用分支和补测结果。首版发布验收仍然开放。

## 七项原生环境补验

[任务 #29](https://github.com/xiuerhuahuazi/xiuer-harness/issues/29) 接续 [PR #28](https://github.com/xiuerhuahuazi/xiuer-harness/pull/28) 的七项待复核条件。下方初测表保留当时结果。本轮以 macOS 27.2.1 Arm64 为本机环境，两端 CI 结果及 A24 原始工件随本次 PR 记录。

| 用例 | 本机补验结果 | 仍需区分的条件 |
|---|---|---|
| A03 中文输入 | 系统拼音收到原生按键，空格选择「测试」，组字中回车保留草稿。WebKit 产生可信的组字开始和结束事件，两次均未发送。原输入源已恢复 | 按键由测试程序构造，未做 Windows 真人输入法测试 |
| A06 凭据 | 新建独立文件钥匙串，用随机值检查空状态、取消、保存、替换、取消移除和移除。旧值不可读，临时存储已删除 | 未触碰登录钥匙串或现有密钥。真实云端账号与鉴权仍未测试 |
| A09 清除 | 系统弹窗显示目标标题，默认取消。取消后原会话树逐字节一致，确认后只有目标消失，重启未恢复，待复核会话禁止清除 | Windows 同样走原生弹窗，CI 使用离线模型 |
| A20 文件复核 | 先用无法安全保留的元数据触发真实复核。关闭运行时后由独立进程改写，再打开核对根目录、文件和操作编号。取消后仍受限，确认后保留外部内容，重启可追踪决定 | 另由 A19、A20 子进程测试覆盖强制中断和文件删除 |
| A22 代理 | 本机 Qwen 连接诊断和聊天通过，指定的测试代理未收到连接。离线另验直连、代理故障和恢复 | 仍需预设手动代理的 Windows 隔离用户，核对来源及系统设置 |
| A24 性能 | 安装版以确定性模拟采样，真实 Qwen 耗时另记 | 指定 Windows 11 x64、4 核、16 GB、SSD 仍待实机测量 |
| A26 安装升级 | 本机按隔离 PATH、中文含空格路径、合成 v1 数据、迁移故障与卸载流程验证 | 全新 Windows 11 用户与实际候选安装器仍待实机验收 |

**复跑方式** 先执行 `./scripts/check.ps1` 和 `./scripts/verify-desktop.ps1`。[原生弹窗验收](apps/desktop/src-tauri/tests/native/mod.rs)随离线工作台运行，只允许处理本测试主窗口、目标文本和操作匹配的弹窗。探针只链接工作台测试，Release 不含自动点击入口。

在已启用简体拼音的交互式 Mac 上，单独运行下列命令。第一条会临时激活工作台并使用拼音输入，请在结束前保持窗口在前台。第二、三条单独编译并运行[钥匙串验收程序](scripts/verify-keychain.m)，使用系统文件钥匙串 API 以便限制查询范围。两种补测均禁用 CI。

```sh
cargo test --locked -p xiuer-desktop --test workbench -- --system-pinyin
clang -fobjc-arc -fblocks -Wno-deprecated-declarations -Wall -Werror -framework Security -framework AppKit scripts/verify-keychain.m -o target/verify-keychain
./target/verify-keychain
```

**本机 Qwen** 仅在已单独授权本机实测后，分别运行下列入口。前两项本轮一次通过，耗时分别为 13.40 秒和 5.17 秒。第三项合计 51.23 秒，包含模型、原生弹窗和重启。它新建两条测试会话，分别使用固定连接测试句及固定的练习修改任务，仅允许读取合成练习目录。批准前核对 README 文件名及预期的单行替换，禁止使用用户项目或历史。

```sh
cargo test --locked -p xiuer-desktop --test workbench -- --local-qwen-diagnostics
cargo test --locked -p xiuer-desktop --test workbench -- --local-qwen
cargo test --locked -p xiuer-desktop --test workbench -- --local-qwen-dialogs
```

## 初测逐项证据

表中引用测试名或场景关键词，便于在测试输出中定位。标记「待复核」的行已有自动化结果，最后一列列出需要保留的人工或环境条件。所有故障和文件操作都使用隔离数据。

| 编号 | 本轮验证结果 | 证据入口和待复核条件 |
|---|---|---|
| A01 | 首实例握手后，同目录第二进程被拒。退出后可重开，独立目录的任务仍可停止。 | [运行时](apps/desktop/src-tauri/tests/local_runtime.rs) `same_data_directory` |
| A02 | 错误版本、工具集、帧序和超长输入均中断。旧 epoch 无法推进新会话或授权工具。 | [故障进程](apps/desktop/src-tauri/tests/fault-worker.mjs) 和[协议](crates/harness/src/protocol.rs) `retired_epoch` |
| A03 | 真实 WebView 合成组字键与换行键均未发送。空白、超出 32 KiB 保留草稿。相同编号去重，改文拒绝。 | [输入](apps/desktop/ui/test/app.test.tsx)、[工作台](apps/desktop/src-tauri/tests/workbench.rs) 和 `client_request_replays`。待复核系统中文候选面板 |
| A04 | 重试中刷新只留一份最终文本。漏事件后先补快照，旧通道的事件无效。 | [界面](apps/desktop/ui/test/local.test.tsx) `gap recovery` 和工作台 `/retry` |
| A05 | 重复停止安全，终态前跨会话请求遇忙，终态后可再发。两个草稿独立。 | 运行时 `stop_is_idempotent`、`a_stopping_job` 和工作台 `/wait` |
| A06 | 授权或凭据缺失时拦截。合成鉴权失败、失效模型、替换与移除密钥均未复用旧进程或换模。Qwen 拒绝远程标签。 | [适配器](packages/pi-worker/test/sdk.test.ts) `A06` 和运行时 `rotation_discards`。待复核真实在线账号和系统凭据操作，未调用云端 |
| A07 | 真实 Pi SDK 打开带标记的项目，普通文本、斜杠及感叹号均未触发扩展或命令。握手及请求工具集在只读时恰为列举、读取，逐次确认时只增加修改提议。 | 适配器 `A07`，内存响应，检查标记、目录和请求内容 |
| A08 | 重开多轮历史、切换项目和分支时归属正确。查看不请求模型，显式续聊不重复历史。 | 运行时及适配器 `A08`。本机真实聊天的首轮偏差见下节 |
| A09 | 取消不删除，确认只清目标私有记录。过期确认及复核中的清除被拒，项目保留。 | 运行时及[存储](crates/store/src/tests.rs) `a09_`。待复核系统弹窗按钮和默认焦点 |
| A10 | 201 个允许项按序取 200 项并标注截断，敏感项隐藏。128 KiB 可读，超限、二进制或非法 UTF-8 拒绝。 | [只读工具](crates/workspace/tests/readonly.rs) `list_filters`、`utf8_bom` |
| A11 | 父目录、大小写别名、相邻目录、硬链接与备用流路径受限。目录移走再链接回原文件后，旧预览无法写入或创建暂存。 | 只读工具 `adjacent_root`、`a11_a12`。macOS 符号链接，Windows 联接及 NTFS 备用流由 Windows CI 执行 |
| A12 | 同名替换项目后旧授权无效，历史仍能查看。换成相同字节的新文件也不能复用读取令牌。 | 只读工具 `root_and_file_replacement`、运行时 `a08_unavailable_workspace` |
| A13 | 挂起可强制回收，断管后手动重发使用新 epoch。提前结束事件未释放重试中的任务槽。 | 运行时 `frozen_worker`、`lost_pipe`、`real_node_retries` |
| A14 | 空原文、重复、缺失、无变化、混合换行及过期令牌分别报错。无可批准差异及暂存。 | [差异](crates/workspace/tests/patch.rs) `a14_` 和界面 `A14` |
| A15 | 拒绝、五分钟到期、离开会话及错窗口均未写入，迟到批准无效。 | [审批](crates/harness/src/approval.rs) `a15_` 和运行时 `t07_real_sdk` |
| A16 | 意图前停止使旧批准失效。意图后停止仍核对一次磁盘结果，无后续写入。 | 审批 `a16_` 两种时序 |
| A17 | 外部进程的编辑保留，并发提议及同轮再次写入被拒。重复调用无二次审批。 | 运行时 `t07_real_sdk`、审批 `a16_a17` 和协议 `a17_` |
| A18 | BOM、LF 或 CRLF、末尾换行的八种组合逐字节核对通过，预览、摘要和权限一致。 | 差异 `a18_` 和本机 Qwen 普通测试目录 |
| A19 | 在批准前、意图后、暂存刷新后、替换后、结果落库后分别杀掉子进程。两次重开均未重放。 | [崩溃恢复](crates/store/src/crash_tests.rs) `a19_` |
| A20 | 第三种内容、删除、同内容换身份及未知暂存触发只读复核。取消保持限制，确认只登记决定。 | 崩溃恢复及运行时 `a20_`、界面 `A20`。待复核系统弹窗中的路径、编号与两种操作 |
| A21 | 文件锁、只读、元数据不可保留、部分写后注入空间不足、数据库只读和重复回执均未虚报写入。 | [替换](crates/workspace/src/replacement.rs)、差异、崩溃恢复及[桥接](packages/pi-worker/test/bridge.test.ts) `A21` |
| A22 | 回环实测直连、CONNECT、拒绝、407、502、切换与恢复。失败未绕过代理。应用覆盖前、中、后对比原生路由读取结果。 | [网络](packages/pi-worker/test/network.test.ts) 和[系统读取](apps/desktop/src-tauri/src/network.rs) `A22`。只读模拟历史另跑下方普通 Release 回归。待复核已设手动代理的 Windows 隔离用户 |
| A23 | 合成密钥、正文和端点未进入诊断或审计。HTML、Markdown 和本地路径点击后未触发动作。 | 运行时及界面 `A23`、工作台 `/untrusted-message` |
| A24 | Release 逐次启动 30 个进程，三项 P95 在本机达标，数值见下节。 | [安装验收](scripts/verify-installed.ps1) 和[可见性探针](apps/desktop/src-tauri/examples/measure.js)。待复核指定 Windows 11 基准机 |
| A25 | 10,000 个增量与最终消息一致，连续 20 轮取消均在 5 秒内收敛，无待决审批或未回收子进程。 | [安装版压力测试](apps/desktop/src-tauri/examples/installed.rs) `stress` 和运行时挂起测试 |
| A26 | 隔离 PATH，中文含空格路径安装与升级。v1 旧会话及失败迁移副本可恢复，卸载保留项目与历史。 | 安装验收使用同一程序构造旧版，Windows CI 另验测试安装器。待复核无 Node 和 Pi 的 Windows 11 新用户及实际候选安装器 |

**空首页和只读历史回归（#33）**　运行 `./scripts/verify-desktop.ps1`。前端用不同的默认配置核对空首页及详情，选择会话后核对返回的模型标签。前端构建完成后可单独运行 `cargo test --locked --release -p xiuer-desktop --test workbench`。保持普通 Release 配置，使用临时项目和合成模拟会话索引，验证只读提示、诊断刷新、应用代理来源与恢复。回环监听不应收到连接。带 `acceptance` 的构建会开放模拟模型，无法覆盖同一只读场景。

## Mac 本机基线

macOS 27.2.1 Arm64，12 核、24 GiB。执行 `./scripts/check.ps1` 与 `./scripts/verify-desktop.ps1`。契约覆盖 160 个有效帧、24 个无效帧、15 种消息和 13 个时序检查。安装版确定性模拟的初测 P95 为冷启动 316 ms、首段可见 33.40 ms、停止反馈 34 ms，取消最长 4 ms。P95 取各列升序第 29 个数。原始 30 组值见构建目录 `target/release/bundle/acceptance/A24.json`，再次运行会覆盖该文件。CI 的同名工件保留 14 天。

[本机 Qwen](DELIVERY.md#本机-qwen-验收) 使用独立临时数据和固定标签 `qwen3-8b:latest`。工作台第一次聊天已完成推理，但回复未精确匹配，原断言报告 6 个字符。新会话使用原输入和相同断言复测通过，重启只显示一份回复。首轮失败单独保留，不推断多出的字符。下表是各自测试入口报告的成功耗时，含工具和界面步骤的场景不能作为纯推理延迟比较。

| 场景 | 首轮 | 通过耗时 |
|---|---|---:|
| 工作台聊天及重启 | 严格文本匹配失败，独立复测通过 | 4.42 s |
| 列表、读取、随机校验值及两张回执 | 通过 | 24.27 s |
| 审批练习、精确差异与写后核对 | 通过 | 29.71 s |
| 已授权的普通合成目录、BOM、CRLF、无末尾换行和重启只读 | 通过 | 25.31 s |
| 连接诊断、无代理命中、草稿及历史隔离 | 通过 | 3.74 s |
| 安装版固定测试句及重启 | 通过 | 3.986 s |

## 复跑与收尾

先按[开发规则](CONTRIBUTING.md)执行仓库及桌面检查。以下真实模型入口限于单独授权的本机环境，逐条运行并保留首次结果。每条命令独立启动，不需要在线账户。

```powershell
cargo test --locked -p xiuer-desktop --test workbench -- --local-qwen
cargo test --locked -p xiuer-desktop --test workbench -- --local-qwen-read
cargo test --locked -p xiuer-desktop --test workbench -- --local-qwen-approval
cargo test --locked -p xiuer-desktop --test workbench -- --local-qwen-recovery
cargo test --locked -p xiuer-desktop --test workbench -- --local-qwen-diagnostics
./target/release/bundle/acceptance/verify-installed.ps1 -LocalQwen
```

按 [T10 实机流程](DELIVERY.md#t10-安装升级与性能验收)在 4 核、16 GB、SSD 的 Windows 11 x64 上运行 `./verify-installed.ps1 -RequireTargets`。另核对全新用户的开始菜单、旧会话、实际安装升级及卸载。Windows 本机 Qwen 需要该机的本地服务。手动复查使用测试数据，记录结果和耗时，排除真实凭据、对话、目录与代理地址。

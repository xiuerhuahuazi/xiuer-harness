# xiuer-harness · 接口契约 v1

对应 [产品规格 R01–R12](SPEC.md)。消息分属两条链路。界面调用 Rust 的受限命令，Rust 通过私有管道与 Pi SDK 适配层通信。审批只能在第一条链路发起，子进程没有批准自身请求的消息类型。

## A　界面与 Rust

T01 仅允许主窗口 `main` 的本地页面调用下列 Tauri 窗口能力。两端均开放 `core:window:allow-start-dragging` 和 `core:window:allow-internal-toggle-maximize`，用于顶部拖动和双击缩放。窗口操作不进入下表的业务接口和适配层管道，也不改变工作区授权。

| 平台 | CSP 的 `connect-src` | 额外的 `core:window` 能力 |
|---|---|---|
| macOS | `ipc://localhost` | 无，使用系统三键 |
| Windows | `http://ipc.localhost`，仅 WebView2 本地 IPC | `allow-minimize`、`allow-is-maximized`、`allow-toggle-maximize`、`allow-close` |

表中名称为逻辑接口。前端绑定应通过生成或共享类型保持字段一致。成功统一返回 `{ok:true,data}`，失败返回 `{ok:false,error:{code,message,retryable}}`。所有编号均为不透明字符串，持久时间用 UTC RFC 3339，展示时转换为本地时区。Rust 从调用上下文读取窗口身份，不接受表单自报的窗口身份。

| 命令 | 业务入参 | 成功数据与约束 |
|---|---|---|
| `workspace.pick` | 无 | 本机选择器返回 `workspaceId, displayPath, mode`，取消返回 null |
| `workspace.practice` | 无 | 创建独立临时练习项目，返回工作区及 practice 标志 |
| `workspace.list` | 无 | 最近项目、可用状态和当前运行归属 |
| `provider.list` | 无 | 已配置状态、可选模型标识和默认模型，不含密钥 |
| `provider.configure` | `provider, action` | action 为 set 或 remove，调用本机凭据界面，只返回 configured。运行时拒绝变更 |
| `consent.decide` | `workspaceId, provider, disclosureVersion, allow` | 保存数据发送决定，不授予写权限。撤回后终止新网络请求 |
| `session.list` | `workspaceId, cursor?` | 会话标题、时间、状态和下一页游标 |
| `session.open` | `workspaceId, sessionId?`，新会话另带 `provider, model` | 创建或打开，返回 `sessionId, revision, mode, status` 和当前快照。已有运行时浏览其他历史不替换原工作进程 |
| `session.focus` | `sessionId` | 通知 Rust 前台会话，离开时使原会话的待决审批失效，返回 null |
| `session.configure` | `sessionId, mode, model` | 空闲时生效，重建适配层并验证工具集。模型须属原提供商 |
| `session.clear` | `sessionId` | Rust 展示原生二次确认，接受后只清理所选历史并返回 cleared。未核对的操作阻止清理 |
| `recovery.acknowledge` | `operationId` | Rust 在原生窗口展示路径和核对结果。用户确认保留现状后仅登记决定，全部待复核项处理完才解除该工作区的只读限制 |
| `run.start` | `sessionId, clientRequestId, text` | 返回 `runId, state`。重复请求按下文去重 |
| `run.cancel` | `sessionId, runId` | 返回当前状态和停止意向，重复取消无额外副作用 |
| `approval.decide` | `approvalId, decision` | decision 仅为 approve 或 reject，返回 accepted 或 `STALE_APPROVAL`。停止走 `run.cancel` |
| `run.snapshot` | `sessionId, runId?` | 返回 `revision, run, messages, tools, pendingApproval, fileOutcome` |
| `run.subscribe` | `sessionId, afterRevision` 和专用 Channel | 返回连续增量，过旧则返回 `RESYNC_REQUIRED` |
| `diagnostics.check` | `sessionId, provider, model, scope` | local 只读本机状态，network 由用户主动测试，使用固定输入。在线测试要确认可能产生的费用 |
| `diagnostics.cancel` | `sessionId` | 停止该会话的连接测试，不停止聊天任务。返回 null |
| `proxy.configure` | `policy` | 仅空闲时允许。选 `{"mode":"system"}` 或 `{"mode":"manual","address":"host:port"}`。成功返回 null |

### T09 诊断和代理

- 主窗口仅允许内置入口页调用命令。诊断拒绝 URL、任意提示、凭据、测试确认标记及其他额外字段。已选会话须匹配本机登记的提供商和模型，无会话时仅允许 local 且省略模型和会话标识。
- local 查询与 network 测试均返回 `{desktopVersion, adapterAvailable, network}`。其中 network 只含 `sdkVersion, model, onlineSource, problem, checking, last`。版本为本机构建要求，握手通过才标记 sdkReady。onlineSource 表示下次在线发送的来源，取 direct、bypass、system 或 application。problem 为 null 或 automatic、unsupported、auth、unavailable。存在 problem 时阻止在线发送。
- last 为本次启动后该会话最近一次请求或测试的 `{diagnostic, source, sdkReady, auth, stream}`，没有则为 null。实际来源另含 loopback 或 offline。鉴权分为 notRequired、unverified、accepted 和 rejected。stream 使用[受控状态枚举](apps/desktop/ui/src/workbench.ts)，不得携带错误正文。检查状态不读取密钥或请求模型。
- network 仅允许明确选定的本机或在线模型。在线测试检查项目授权并弹出原生费用确认，取消返回 null。测试过程独占运行槽，使用新会话编号、无存档及目录授权的适配器。固定测试句由 Rust 产生，不向界面发送模型输出，正常结束、中止或超时均回收该进程。
- 指定代理只接受无认证 HTTP 主机和端口。切换失败保留上一次配置。系统设置不写回。仅在线模型通过清空继承环境的启动通道接收已校验的代理，导入 SDK 前移除启动变量。地址不进管道帧或诊断结果。历史查看、模拟和 Qwen 不接收代理。未成功的 HTTP 响应只处理状态码。隧道建立失败使用 PROXY_ERROR，[407 样例](contracts/examples/15-proxy-auth.jsonl)使用 PROXY_AUTH_REQUIRED，禁止回退。v1 增补错误枚举，Rust 与适配器须一起升级。

### T09 本机工作台绑定

主窗口本地页面通过 `invoke("workbench", { request })` 发送带 `command` 的对象。Rust 依据调用来源核对窗口标签和本地来源，拒绝未知字段和命令。现有窗口权限不变。具体字段由 `apps/desktop/ui/src/local.ts` 和 `apps/desktop/src-tauri/src/desktop.rs` 绑定，原生窗口测试覆盖实际序列化。

- `workspace.pick` 无路径入参，取消返回 null。原生选择器和授权窗口依次确认目录和只读权限。演示专用 `workspace.temporary` 无入参，不授予读取权限。`workspace.practice` 由 Rust 生成临时目录和示例文件。三者返回 `workspaceId, name, displayPath, mode, readable, practice`，readable 表示目录身份有读取授权，practice 只指已登记的练习目录。`workspace.list` 返回本机 `projects, sessionIds, activeSessionId, available, defaultModel, grants, historyPath, reviews`。缺少本机运行环境时禁止发送。
- `provider.list` 返回 `models, defaultModel, configured, disclosureVersion, grants`。模型以 `{provider, model}` 表示。本机 `ollama` 选项无需密钥。configured 只表示在线提供商 `openai` 的凭据状态，凭据库不可用时为 null。grants 列出本次应用进程中已允许该提供商的工作区编号。查询不请求网络。
- `provider.configure` 仅接收 `openai` 和 `set` 或 `remove`。先回收持有旧凭据的适配器，原生对话框关闭前禁止新任务。成功保存、替换或移除后清空所有项目的 OpenAI 授权。取消保留原状态，结果仅含 configured。WebView 提交密钥字段会被拒绝。
- `consent.decide` 要求已有在线会话的工作区、`openai`、`openai-v2` 和布尔值 allow。撤回时同步回收该工作区的在线进程，包括启动中的请求。返回更新后的 grants。无同意时 `run.start` 返回 `CONSENT_REQUIRED`，不查询密钥。密钥缺失返回 `AUTH_REQUIRED`，不启动进程或记录用户消息。
- `session.list` 按项目返回最近更新的会话，每页最多 50 条。下一页使用上一页的 nextCursor，结束时为 null。标题从本机对话投影生成。
- reviews 列出待人工复核的操作，字段为 `workspaceId, sessionId, operationId, root, path, reason, checkedAt`。路径和时间在证据不足时可为空。reason 为 EDITED、IDENTITY、UNAVAILABLE、STAGE、INCOMPLETE 或 CHECK_FAILED。运行时尚未核对的意图不能靠页面直接确认。
- `recovery.acknowledge` 只接收 operationId。原生弹窗展示目录、路径、编号和复核原因。取消返回 `{acknowledged:false}`。确认后复查记录、空闲状态及版本，登记决定，刷新受影响会话的工具与只读模式，返回 `{acknowledged:true}`。过期编号不改变记录，附加路径、confirmed、decision 等字段均拒绝。
- `session.clear` 仅接收 sessionId。取消返回 `{cleared:false}`。确认后重新检查版本、空闲状态和核对记录，释放该会话的工作进程。成功返回 `{cleared:true}`。伪造确认或路径字段被拒绝，未核对返回 REVIEW_REQUIRED。
- `session.open` 新建只接受目录中的提供商和模型组合。打开已有会话必须匹配工作区，不能覆盖模型。`session.configure` 在空闲时接受原提供商的模型及 read 或 confirm 模式。启用 confirm 和开始任务时均检查目录身份、读取授权及工作区复核限制。普通项目禁用模拟写入，练习目录另允许 sdk-fixture。模式或模型变化后废弃旧进程和订阅，增加 revision，返回新快照。界面用新版本重新订阅，下次提交时重建并核对工具。
- `run.snapshot` 返回该会话的最新消息和运行，带可选运行编号时核对当前运行。快照包含 `sessionId, workspaceId, provider, model, revision, title, mode, status, run, messages, tools, pendingApproval, fileOutcome, updatedAt, workspaceAvailable, historyTruncated, historyError`。工具列表从 Rust 投影恢复。待决审批仅在活动会话内存中存在，刷新能重新取得，重启时清空。文件结果按最新运行独立显示。
- `run.start` 以会话和 `clientRequestId` 去重。编号非空且不超过 128 字节。先查原请求，再检查应用是否忙。正文相同返回原运行与状态，不新增消息。正文不同返回 `BAD_REQUEST`。发送回执丢失时，用户手动重试同一份草稿复用编号。`run.cancel` 同时绑定会话和运行编号，停止期间仍占用全局运行槽。
- `run.subscribe` 传入 `sessionId, afterRevision, channel`。每个会话独立保留最近 128 个事件，交接订阅与补发缺口串行执行，超出范围返回 `RESYNC_REQUIRED`。重新同步时丢弃旧订阅回调。运行期间定期核对版本，覆盖最后一个事件丢失且没有后续事件的情形。
- 首个 `run.changed` 带标题和已接受的用户消息。后续状态包含 `runId, state, reason, stopRequested, attempt`。消息按运行、角色和消息编号定位。模拟重试在两段增量之间发生，`message.final` 直接替换相同编号的内容。中断只允许用户主动重新发送。

### 界面事件与审批

事件为 `{revision, sessionId, runId?, type, data}`。每个会话独立递增。订阅快照之后的增量，先丢弃重复版本，出现缺口后暂缓应用并重新取快照。Rust 合并文本增量时先合并再分配版本，避免人为造出缺口。界面刷新不可重发 `run.start`。

| 事件 | data 必要内容 |
|---|---|
| `run.changed` | state、reason、stopRequested、可选重试进度 |
| `text.delta` / `message.final` | messageId、delta 或完整 text。最终值覆盖同一消息的草稿 |
| `tool.changed` | runId、toolCallId、name、path、status、resultCode、elapsedMs、entryCount、truncated、decision、operationId、fileOutcome。无审批决定或操作编号时对应字段为 null |
| `approval.requested` | approvalId、toolCallId、workspaceId、path、diff、expiresAt |
| `approval.closed` | approvalId、reason，取 approved、rejected、expired、cancelled、conflict、superseded 之一 |
| `file.reconciled` | operationId、path、fileOutcome、checkedAt |

例如用户收到一份差异，界面只能提交以下决定。任何附带路径、替换正文、额外权限或其他字段的决定都返回 `BAD_REQUEST`。

```json
{"approvalId":"ap1","decision":"approve"}
```

审批面板的 diff 包含 firstLine（从 1 开始）、contextBefore、removed、added、contextAfter 四个纯文本行数组和 oldFinalNewline、newFinalNewline 两个布尔值。上下文每侧最多三行。expiresAt 为 Unix 毫秒数，后端用单调时钟裁决五分钟期限。approval.requested 进入 awaiting_approval，approved 进入 committing，file.reconciled 报告核验结果。拒绝、过期或冲突结束本次调用。停止时保留 cancelling，已核验的结果不随取消清空。

**竞争规则**　Rust 在同一运行的串行队列中处理决定、超时和停止。批准后进入复核，批准本身不等于落盘。在持久化提交意图前仍然允许停止。点击停止必须先标记不再接受工具并使待决审批失效，再释放等待。只读操作在前台运行时允许并发，最多四个，写请求单列，超额读请求排队时也可取消。工作区根目录及目标句柄在每次操作时独立核验。

**文件结果枚举**　`unchanged` 表示未写入，`verified` 表示提交后核验通过，`target_present` 表示恢复时目标内容已存在，`original_present` 表示恢复时仍为原版本，`needs_review` 表示当前状态无法归因，`acknowledged` 表示用户选择保留现状。任务尚无文件提议时 fileOutcome 为 null。若此前已核验成功，后续工具被拒不得把已写结果覆盖成 unchanged。

## B　Rust 与首个引擎适配器（Pi）

下文的 `pi`、`piSessionId` 和 SDK 版本只用于这一版适配器。Rust 持有应用会话、运行与审批的身份和状态。更换引擎时通过新契约或明确的版本迁移处理差异，禁止把引擎特有标识当作工作区授权。

[机器可读契约](contracts/bridge.v1.schema.json)使用 [JSON Schema Draft 2020-12](https://json-schema.org/draft/2020-12)。这是本产品的私有协议。适配层直接嵌入 [Pi SDK](https://docs.pi.dev/latest/sdk)，不启动 Pi CLI 的 RPC 模式。

### B1　生命周期和边界

- 单个工作进程绑定一个会话和一个 epoch。Rust 使用可信绝对路径启动随包 Node 和适配层。工作进程实际启动目录为受信应用目录。通过仅本次启动的受控配置传入工作区、私有 agentDir 和会话存储位置，SDK 的逻辑 cwd 使用已选项目。清除不必要的预加载、代理和全局环境。仅为所选提供商注入必要凭据，严禁打印进程环境。
- 一个活动会话可连续处理多个运行，上一轮终结后才接收下一轮。切换或变更配置后在空闲时释放订阅、调用 `dispose()` 并退出。新进程分配新 epoch。历史只读查看需使用只读快照或已完成会话的只读投影，不允许第二个写者。
- stdin 接收 Rust 帧，stdout 只发送 Pi 帧。每行一个 UTF-8 JSON 对象，无 BOM，LF 结尾，接收时兼容 CRLF。不得按其他 Unicode 分隔符切割。内容中的换行由 JSON 编码。单帧上限 2 MiB，按编码后字节限制，超限不得无限缓存。
- 每个方向从 seq=1 独立递增。发送序列化，接收循环不可等待整次 `prompt()` 或工具批准。控制消息优先于尚未编号的文本批次。宿主丢弃子进程 stderr，禁止将原始异常或环境变量直接转发给界面。
- 未知版本、重复 JSON 键、结构错误、发送方向错误、身份不匹配或序号缺口均终止本次管道，撤销未决审批并标记中断。旧 epoch 的迟到帧隔离丢弃。相同序号且字节一致的已处理帧可丢弃，不重做动作。协议 v1 不支持在旧管道上续传。
- 握手 10 秒未完成则显示启动超时。正常关闭最多等待 3 秒。取消按 R12 执行。无文本输出不等于进程已死，等待审批、模型排队和网络重试分别显示状态。

### T02 离线运行约定

- 开发构建使用构建时确定的 Node 绝对路径及应用源码树内固定的 `packages/pi-worker/dist/mock.js`。T10 Release 仅运行资源目录内的 `runtime/node`（Windows 用 `node.exe`），以 `--no-global-search-paths` 和固定 `runtime.mjs` 引导 `sdk` 或历史使用的 `mock` 入口。模块解析仅允许内置模块和随包清单中的相对路径。清单用于安装核验，不能替代分发签名。找不到资源时关闭运行入口。两者都不从项目目录搜索可执行文件、继承预加载脚本或转发子进程原始错误。
- 仅开放 `new`、`read`、`mock` 和 `fixture-v1` 组合。此处的 `sdkVersion` 是模拟握手基线，模拟入口不加载 SDK。读工具名用于校验集合，实际请求一律由 Rust 返回 `DENIED`，停止后新请求返回 `CANCELLED`。没有目录授权、模型连接和持久化。
- 普通文本产生多段增量和一条最终消息。固定输入 `/wait` 等待取消，`/retry` 模拟尚未稳定的早期结束、重试和最终完成。两者仅用于离线演示，不是 v1 新消息。畸形帧和故障注入只在测试进程中产生。
- 双向帧队列都有界。相邻的相同帧可去重，已退役进程的 epoch 不进入当前序列。进度积压时暂停取帧，预留停止和终态的位置。恢复消费后继续处理，停止请求仍可受理。持续满队列达到 1 秒时回收进程并标记中断。不会自动重发文本。退役进程的回执不会使下次运行完成。

### T07 SDK 绑定

| 提供商 | 模型 | 固定入口 | 范围 |
| --- | --- | --- | --- |
| mock | fixture-v1 | dist/mock.js | 仅开发构建，T02 的重试与停止样例 |
| mock | sdk-fixture | dist/sdk.js | 仅开发构建，Pi SDK 消费内存 SSE 响应 |
| ollama | qwen3-8b:latest | dist/sdk.js | 手动选择的本机模型，限回环接口，无外部凭据 |
| openai | gpt-5-mini、gpt-4.1-mini | dist/sdk.js | 用户手动配置并授权，限直连 `https://api.openai.com/v1/responses` |

入口相对于受信的 `packages/pi-worker`。清空环境后只传必要系统变量、私有 home、私有 agentDir、逻辑 cwd 和关闭模型发现的标志。在线启动额外传入专用凭据变量，适配器在导入 SDK 前删除变量，只向内存模型运行时设置所选提供商的凭据。命令行、v1 帧、会话快照和错误中都不含该凭据。

SDK 使用空的资源加载器、内存设置和由适配器装载的 Pi 会话树。拒绝模型回退，校验 SDK 实际提供商、模型和 `getActiveToolNames()`。不展开斜杠命令、技能和模板。剔除系统提示中的路径和环境段落。流式增量和最终消息由同一订阅产生，收到 `agent_settled` 且有有效回复才完成。工具仅向 Rust 请求，普通模拟和无目录授权时拒绝。仅练习项目的 confirm 模式允许 sdk-fixture 发出合成请求。错误用固定原因码分类，界面只展示受控提示。参见[合成在线协议样例](contracts/examples/09-provider.jsonl)和[非法帧](contracts/examples/invalid-frames.jsonl)。

### T08 文件审批与回执

- confirm 额外注册 `workspace_patch`。模型仅能提议 path、oldText、newText。适配器以同轮同路径最近的成功读取令牌组帧，没读过时使用无效占位值，冲突或写入后清除对应令牌，运行结束清空。审批编号、决定与窗口身份不经过 Pi。
- Rust 按 R06 校验。空原文、找不到原文、多处匹配（含重叠）、无变化、混合换行、过期令牌分别返回 `EMPTY_TEXT`、`NO_MATCH`、`AMBIGUOUS_MATCH`、`NO_CHANGE`、`MIXED_EOL`、`STALE_READ`。Schema 允许空字符串到达业务校验。只要有一份待决提议，其他修改请求返回 `WRITE_BUSY`。已写入后返回 `WRITE_LIMIT`。
- 期限届满返回 [APPROVAL_EXPIRED](contracts/examples/13-practice-expired.jsonl)。拒绝、离开或再次请求同一份已拒绝的差异返回 DENIED，停止返回 CANCELLED，批准复查发现变化返回 CONFLICT。页面提交旧审批、重复决定或非主窗口决定返回 STALE_APPROVAL。工具回执和审批决定独立。
- Rust 在同一事务登记批准与写入意图。临时文件独占创建并刷新，重新检查后替换，按内容摘要与文件身份核对结果。提交后到达的停止优先于给模型的回执，已完成的本地核验记录保留。

- 适配器对[同轮重复写入回执](contracts/examples/14-repeated-receipt.jsonl)先验传输序列，再核对运行、调用、操作编号及摘要。相同的成功回执只交付一次，不同值中断管道。Rust 不重复执行同一调用。重复登记同一终态保留首次核对时间，冲突结果不能覆盖原记录。

### T06 只读工具

- [只读样例](contracts/examples/12-workspace-read.jsonl)沿用 v1。启动时固定工作区、目录身份和权限。Rust 在每次访问时重新核验，按名称稳定排序，过滤后保留前 200 项。最多同时执行四个请求，每个运行允许 32 个未决调用，最多 1024 个不同调用编号。超出协议资源上限时中断，绝不放宽检查。停止后废弃排队和在途内容，逐项返回 CANCELLED。
- 回执按运行、调用编号和名称匹配。读取令牌只到适配器，当前只读工具不向 Pi 传递令牌。列表和正文可能留在 Pi 树中。页面没有文件访问命令，也不接收原始工具回执。
- 工具状态包括 `running / completed / failed / cancelled / interrupted`。完成时 resultCode 为 OK，错误使用受控码。路径不合法或权限拒绝时 path 为空。elapsedMs 含排队时间，entryCount 和 truncated 只用于成功的列表。历史记录按运行与调用编号合并，从 Rust 索引取回。Pi 历史消息与运行编号没有直接关联，重启后工具列在独立的历史区。

### 本机 Ollama 绑定

v1 的 `session.open` 与 `session.ready` 允许 `provider=ollama`，模型固定为 `qwen3-8b:latest`。入口地址、API 密钥和任意模型标签不能由页面或会话帧指定。参见[合成本机样例](contracts/examples/11-local-qwen.jsonl)。切换提供商新建应用会话和独立 Pi 树。恢复只读投影时不查询服务。

适配器使用 Pi 的 `openai-completions` 接口。每次提交推理前仅向 `http://127.0.0.1:11434/api/show` 发送模型标签，核验本机来源、Qwen3 系列、对话及工具能力。核验通过后向同地址的 `/v1/chat/completions` 提交当前分支上下文，消费 SSE 文本增量。请求不附带鉴权头、Cookie、项目路径或开发者配置，禁止跟随重定向。停止信号同时约束模型查询和流式请求。服务不可达返回 NETWORK，模型缺失或能力不匹配返回 MODEL_UNAVAILABLE，远程标记或无法确认的配置返回 CONFIG_ERROR。

本次沿用 SQLite v1 和 Pi 树格式。遇到当前构建不认识的提供商或模型时保留私有记录，从可用会话和分页中排除该项，不自动替换为其他模型。

### B2　消息字段

通用字段为 `v=1, epoch, seq, from, sessionId, kind, body`。运行级消息另带 `runId`，会话级消息禁止携带此字段。Rust 分配 epoch、sessionId 和 runId，Pi 的存储标识 piSessionId 单独映射。输入必须拒绝未知字段。示例中的短编号只供测试，实际编号使用不可猜测的随机标识。

| kind | 发送方 | body 和含义 |
|---|---|---|
| `session.open` | Rust | intent 为 new 或 resume，mode 为 read 或 confirm，另传 provider、model。仅 resume 必须传 piSessionId |
| `history.item` | Pi | 按当前分支顺序发送 messageId、role、text，最多最近 100 条可显示消息。历史工具记录取自 Rust |
| `session.ready` | Pi | sdkVersion、piSessionId、provider、model、activeTools、historyTruncated。所有字段核对通过才接受发送 |
| `run.start` | Rust | text，按 R03 核对 UTF-8 字节长度 |
| `run.started` | Pi | 空对象。表示已受理本轮，不代表模型已返回结果 |
| `text.delta` | Pi | messageId、delta。相同编号追加，最终帧后不再追加 |
| `message.final` | Pi | messageId、text。界面以此为准，按编号去重 |
| `tool.request` | Pi | toolCallId、name、args。参数由 Rust 逐项验证。拒绝未知工具，不能把 name 当作进程名 |
| `tool.result` | Rust | 原调用编号和名称。成功携带 ok=true 及 result，失败携带 ok=false 及 error |
| `run.retrying` | Pi | attempt、delayMs、reason，仅作进度。不得重放已确认操作 |
| `run.cancel` | Rust | 空对象。适配层停止接收新工具，异步调用 abort。待决调用由 Rust 返回 CANCELLED |
| `run.settled` | Pi | outcome 为 completed、cancelled、failed 或 handled。failed 必带 error。handled 表示输入被本地处理且未开始模型生成 |
| `worker.error` | Pi | code、message。不可恢复错误，收到后关闭本进程并关联当前会话及活动运行 |
| `session.close` | Rust | 空对象，仅空闲时发送 |
| `session.closed` | Pi | 空对象，确认释放完成，随后退出 |

### B3　仅靠 Schema 无法验证的规则

1. 握手核对 provider、model、SDK 精确版本和工具集合。read 恰为 list 与 read 两个工具，confirm 再加 patch。集合必须与 R06 中的完整名称一致。未核对前不发起运行。恢复既有会话时要求 piSessionId 一致。
2. 每次 `run.start` 产生一次受理和一次终结，启动失败允许直接返回 failed。预处理已消费输入时仍先发 `run.started`，再返回 handled，映射为 completed 并保留原因。管道中断由 Rust 生成本地终态，不能伪造 Pi 成功回执。
3. `messageId` 在会话内唯一。文本增量可拆分，单个最终消息超出 Schema 限制时提供专门错误并保留 Pi 本地历史，不将截断文本冒充完整消息。依次按帧长、Schema、业务字节上限、状态及授权执行校验。
4. 每个 `toolCallId` 只在其运行中生效。相同编号和参数的重复请求只复用待决对象或已有结果，参数不同则终止管道。不存在对应请求的回执无效。不同调用可以乱序完成。正常终结前所有工具都有结果。
5. 取消时 Rust 可先送出 `run.cancel` 再传失败回执。Pi 适配层必须能在等待工具时处理取消。若在停止与确认之间新到达工具请求，Rust 立即返回 CANCELLED。停止完成后不再生成或审批。写入临界区按 R08 处理。
6. 模型推断结果、JS 异常和命令文本不能直接作为数据库状态。写入以 Rust 实际核验为准。应用只在确认任务和工具都终结时释放运行槽。

### 本机历史的只读握手

Rust 通过启动环境传入私有树路径、Pi 编号和工作区编号，WebView 不能指定。已有树用 `intent=resume`，新树使用 Rust 分配的 Pi 编号。适配器核验头部版本、编号、工作目录、首条绑定记录中的应用会话、工作区及提供商，并检查分支父子关系。只投影当前分支，按顺序发送最多 100 条不重复的 `history.item`，超限时在 ready 标记截断。历史消息不关联活动运行。

[只读恢复样例](contracts/examples/10-inspect.jsonl)在 ready 后直接关闭，进程未获凭据，拒绝运行与保存。显式续聊先完成同一握手，再发送新提示。界面不会把握手时重读的消息追加到已有快照。缺失或不匹配的历史返回 SESSION_UNAVAILABLE，写入失败返回 IO_ERROR。

## C　数据约束

T10 存储版本与通信版本分开。Rust 在首次启动时检查旧库并按[迁移代码](crates/store/src/migration.rs)生成 v2 索引。升级加入列表索引，继续持有原会话编号与 Pi 树绑定。未完成任务和审批仍按原规则中断和失效。安装、测量和升级均未增加窗口命令或子进程帧，沿用 v1 正反例。

T05 在数据目录锁内打开 `history/index.sqlite3`。空库通过 [v1 迁移](crates/store/src/v1.sql) 建立工作区、会话、运行及文件操作核对字段。在线发送授权仅在内存中。T06 在启动事务中应用[只读扩展](crates/store/src/readonly.sql)。workspace_access 按工作区和目录身份标识显式授权，旧记录无此权限。tool_calls 保存工具元数据。重启将运行中的工具标为 interrupted，清除会话级联删除工具记录。T08 扩充文件操作证据。Rust 在发送用户消息前持久化请求编号和 SHA-256 摘要。重启时将遗留非终态运行标为 interrupted。Pi 在成功结束一轮后将整棵树写入 `history/pi/<sessionId>.pending` 并刷新，再替换对应 JSONL。SQLite 与会话树分开提交，缺少最终回执时不推断任务成功。

T07 在同一事务内重建仅含两种工具的旧 tool_calls 表约束并复制记录，应用[审批扩展](crates/store/src/approvals.sql)。practice_projects 按工作区记录创建时目录身份。approvals 用 run_id 与 call_id 关联路径、会话和工作区，保留窗口、文件身份、前后摘要、期限、决定及关联操作，不保存差异正文。未决审批重启后标为 superseded。没有足够证据的旧意图保持待复核，不重放。

T08 在 v1 事务中应用[恢复扩展](crates/store/src/recovery.sql)。file_ops 保存操作、运行、阶段与核对时间。file_evidence 按操作编号和唯一审批编号绑定根目录、父目录、相对路径、临时名和暂存身份，原件身份与前后摘要通过 approvals 关联。file_reviews 保存复核原因和确认时间，unresolved_files 按工作区阻止未核对期间的新修改。应用持有实例锁时先标记运行中断，再核对意图，最后恢复工作台。核对证据不足、元数据不可保留或无法验证的遗留暂存文件均需人工复核。

清除先提交 deleting 标记，再移除编号对应的私有文件，最后在事务内删除索引及已核对的关联记录。重启检查标记并继续清除。项目目录、系统密钥、其他会话和待核对记录均不在清除范围。


本表是逻辑数据模型，后续迁移可以改变物理表名。模型上下文由 [Pi 会话树](https://docs.pi.dev/latest/session-format)管理。

| 实体 | 主键与关键字段 | 不变量 |
|---|---|---|
| workspaces | workspaceId、rootPath、rootIdentity、lastOpenedAt | 根身份变更须重新选择 |
| consents | workspaceId、provider、disclosureVersion、decision、updatedAt | 三个前置字段联合唯一，通知版本变化需再确认 |
| sessions | sessionId、workspaceId、piSessionId、provider、model、mode、revision、updatedAt | piSessionId 在私有目录内唯一。创建期间可暂空 |
| runs | runId、sessionId、clientRequestId、inputDigest、epoch、state、stopRequested、errorCode、时间戳 | sessionId 与 clientRequestId 联合唯一。相同编号不同摘要返回 BAD_REQUEST |
| tool_calls | runId、toolCallId、name、argsDigest、relativePath、status、resultCode、elapsedMs、entryCount、truncated | 前两个字段联合唯一，无明文文件内容 |
| approvals | approvalId、runId、toolCallId、windowId、targetIdentity、beforeHash、afterHash、expiresAt、decision、decidedAt | 只能从 pending 转到一个最终决定，正文只存内存 |
| file_ops | operationId、approvalId、relativePath、beforeIdentity、stagedIdentity、beforeHash、afterHash、phase、tempName、checkedAt | 同一审批最多一条操作，记录意图后必须能从磁盘独立核对 |
| audit_events | eventId、sessionId、runId、revision、type、reasonCode、at | 只存必要的元数据，禁存凭据、原始异常或文件正文 |

**文件操作顺序**　持久化 intent → 创建同目录随机临时文件并刷新，记录 stagedIdentity → 再核验原件和父目录 → 替换 → 重读校验 → 持久化 verified 或 needs_review → 回复工具。替换后文件身份可能变为临时文件身份，恢复规则应能识别该变化。恢复时仅清理可证明属于本次操作的遗留临时文件。无法确认身份则保留并提示。SQLite 不得跨用户等待、文件 I/O 或模型调用持有写事务。

**错误呈现**　凭据、模型、代理、网络类错误跳转设置或诊断。业务错误只返回受控原因及必要的相对路径。协议或工具集合不一致时阻止继续运行，提示修复版本或重新初始化。工作区冲突保留现状并提示再次读取。完整错误枚举见 Schema 的 `$defs.error`，STALE_APPROVAL 和 RESYNC_REQUIRED 只存在于界面链路。

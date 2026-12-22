import { NetworkSettings } from "./NetworkSettings";
import { ToolCards } from "./ToolCards";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { Icon } from "./Icon";
import { modelLabel, runLabel, type Session, type Workbench } from "./workbench";

export type Appearance = "system" | "light" | "dark";

export function Modal({ title, side, children, close, controls }: {
  title: string;
  side?: "left" | "right";
  children: ReactNode;
  controls?: ReactNode;
  close: () => void;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dialog = ref.current!;
    dialog.showModal();
    dialog.querySelector("input")?.focus();
    return () => dialog.close();
  }, []);
  return (
    <dialog ref={ref} aria-label={title} className={side} onCancel={close}
      onClick={event => { if (event.target === ref.current) close(); }}>
      {side ? children : (
        <div className="modal-content">
          <div className="panel-heading">
            <h2>{title}</h2>
            <button className="icon-button" aria-label="关闭" onClick={close}><Icon name="close" /></button>
          </div>
          {children}
        </div>
      )}
      {/* showModal makes everything outside the dialog inert, including the title bar. */}
      {controls && <div className="dialog-caption" data-tauri-drag-region="deep">{controls}</div>}
    </dialog>
  );
}

export function Details({ readable, project, session, close, stop, dragRegion, path, local, clear, clearDisabled }: {
  project: string;
  path?: string;
  readable?: boolean;
  local?: boolean;
  session: Session;
  close: () => void;
  stop?: () => void;
  clear?: () => Promise<void>;
  clearDisabled?: boolean;
  dragRegion?: "deep";
}) {
  const online = session.selection?.provider === "openai";
  return (
    <aside className="details" aria-label="会话详情">
      <div className="panel-heading" data-tauri-drag-region={dragRegion}>
        <h2>会话详情</h2>
        <button className="icon-button" aria-label="关闭详情" onClick={close}><Icon name="close" /></button>
      </div>
      {stop && <button className="nav-action new" onClick={stop} disabled={session.stopPending || session.run?.stopRequested}>
        <Icon name="stop" />停止任务
      </button>}
      <dl>
        <div><dt>{local ? "本机项目" : "示例项目"}</dt><dd>{project}</dd></div>
        {path && <div className="directory"><dt>项目路径</dt><dd>{path}</dd></div>}
        <div><dt>会话</dt><dd>{session.title}</dd></div>
        <div><dt>消息</dt><dd>{session.messages.length} 条</dd></div>
      </dl>
      <h3>本机状态</h3>
      <dl>
        <div><dt>工作区权限</dt><dd>{session.mode === "confirm" ? "逐次确认" : "默认只读"}</dd></div>
        <div><dt>{local ? "模型" : "引擎适配器"}</dt><dd>{local ? modelLabel(session.selection) : "未启动"}</dd></div>
        {local && <div><dt>任务状态</dt><dd>{session.selection ? runLabel(session) : "未开始"}</dd></div>}
        <div><dt>文件工具</dt><dd>{session.workspaceAvailable === false ? "目录不可用" : session.mode === "confirm" ? "读取、提议修改" : readable ? "列目录、读文本" : "未授权"}</dd></div>
      </dl>
      <p>{local && !session.selection ? "打开项目后可在设置中选择模型。"
        : session.archivedDemo ? "这段模拟历史仅供查看。选择其他模型会新建会话。"
        : online ? "已选择 OpenAI API。确认发送后，对话和读取结果可能发送至 OpenAI 并产生费用。"
        : session.selection?.provider === "ollama" ? "已选择本机 Ollama。请在当前设备上准备模型，可在「网络诊断」中测试连接。"
        : session.practice ? "练习文件保存在本机临时目录。清除本机会话不会删除练习文件，系统可能清理临时目录。"
        : local ? "模拟进程不读取项目文件，也不会连接在线模型。"
        : "当前为离线预览。项目和回复均为示例，未打开本机目录，也不会向模型发送内容。"}</p>
      {!!session.tools?.length && <>
        <h3>工具记录 · {session.tools.length}</h3>
        <ToolCards tools={session.tools.slice().reverse()} />
      </>}
      {clear && <div className="clear-section">
        <button className="clear-history" onClick={clear} disabled={clearDisabled}>清除本机会话</button>
        <p>{clearDisabled ? "请等待任务或设置操作结束。" : "仅清除当前会话。系统将再次确认。"}</p>
      </div>}
    </aside>
  );
}

export function Settings({ appearance, change, modifier, workbench, project }: {
  workbench: Workbench;
  project?: string;
  appearance: Appearance;
  change: (next: Appearance) => void;
  modifier: string;
}) {
  const [tab, setTab] = useState<"models" | "general" | "history" | "network">("models");
  const { local, session, playing } = workbench;
  const catalog = local?.providers;
  const ollama = session.selection?.provider === "ollama";
  const online = session.selection?.provider === "openai";
  const locked = !!(playing || local?.loading || local?.sending || local?.updating);
  return (
    <>
      {local && <div className="settings-tabs">
        <button onClick={() => setTab("models")} aria-pressed={tab === "models"}>模型与授权</button>
        <button onClick={() => setTab("history")} aria-pressed={tab === "history"}>本机历史</button>
        <button data-tab="network" onClick={() => setTab("network")} aria-pressed={tab === "network"}>网络诊断</button>
        <button onClick={() => setTab("general")} aria-pressed={tab === "general"}>外观与快捷键</button>
      </div>}
      {local && tab === "network" ?
        <NetworkSettings key={session.id} local={local} session={session} locked={locked} />
      : local && tab === "history" ? <section className="history-settings">
        <h3>存储位置</h3>
        <code>{local.historyPath ?? "本机历史目录不可用"}</code>
        <p>SQLite 索引和 Pi 会话树只保存在本机。历史可能包含提示词、回复、目录清单和已读文件的正文，保留到你主动清除。</p>
        <h3>恢复与清除</h3>
        <p>重启后显示当前分支最近 100 条消息。仅查看不会请求模型。草稿和发送授权在退出时清空，系统密钥仍会保留。</p>
        <p>空闲时打开右上角的会话详情，点击「清除本机会话」并在系统窗口确认。有待核对操作时无法清除。</p>
      </section> : local && tab === "models" ? <section className="provider-settings" aria-busy={local.updating}>
        {local.error && <p role="alert">{local.error}</p>}
        {!catalog ? <p>{local.updating ? "正在检查本机配置…" : "未能加载模型配置。"}</p> : <>
          {session.id ? <>
            <h3 className="truncate" title={project}>{project} · 当前模型</h3>
            <div className="model-list">
              {catalog.models.map(item => (
                <button key={item.model} data-provider={item.provider} data-model={item.model} disabled={locked}
                  aria-pressed={session.selection?.model === item.model} onClick={() => local.choose(item)}>
                  <Icon name={item.provider === "ollama" ? "laptop" : item.provider === "openai" ? "layers" : "flask"} size={16} />
                  <span>{modelLabel(item)}<small>{item.provider === "openai" ? "OpenAI API"
                    : item.provider === "ollama" ? "Ollama" : item.model}</small></span>
                  {item.provider === "ollama" && <small className="local-badge">无需密钥</small>}
                </button>
              ))}
            </div>
            {ollama && <p className="ollama-note">请在本机启动 Ollama 并准备好上方模型。发送时仅连接 127.0.0.1:11434，首次加载可能较慢。</p>}
            <p>切换提供商会新开会话，原消息和草稿留在原会话。同一提供商换模型会保留当前分支的对话。</p>
          </> : <p>打开项目后即可选择模型和管理发送授权。</p>}
          {!ollama && <div className="credential-row">
            <div><strong>OpenAI API 密钥</strong>
              <small>{catalog.configured === null ? "凭据库不可用" : catalog.configured ? "已保存到本机" : "尚未配置"}</small>
            </div>
            {catalog.configured && <button className="remove-key" disabled={locked}
              onClick={() => local.credential("remove")}>移除</button>}
            <button disabled={locked} onClick={() => local.credential("set")}>
              {catalog.configured ? "替换密钥" : "添加密钥"}</button>
          </div>}
          {(online || local.allowed) && <div className="disclosure">
            <strong><Icon name="shield" size={16} />{local.allowed ? "已允许发送" : "发送前确认"} · OpenAI
              {online && " / " + session.selection?.model}</strong>
            <p>此项目的提示词、历史上下文和工具读取的内容可能发送至 OpenAI，并产生费用。文件名过滤无法识别正文中的所有秘密。授权到退出应用为止，撤回会停止本项目正在进行的在线请求。</p>
            {local.allowed
              ? <button disabled={local.updating} onClick={() => local.consent(false)}>撤回本项目授权</button>
              : <button disabled={locked || !catalog.configured || catalog.disclosureVersion !== "openai-v2"}
                  onClick={() => local.consent(true)}>允许本项目发送至 OpenAI</button>}
          </div>}
          {playing && <p>任务运行期间无法更换模型或密钥。</p>}
          {!ollama && <p>密钥只在系统窗口输入。保存和授权均不会自动发送消息。</p>}
        </>}
      </section> : <>
      <h3>外观</h3>
      <div className="themes">
        {([
          ["system", "laptop", "跟随系统"],
          ["light", "sun", "浅色"],
          ["dark", "moon", "深色"],
        ] as const).map(([value, icon, label]) => (
          <button key={value} aria-pressed={value === appearance} onClick={() => change(value)}>
            <Icon name={icon} size={16} />{label}
          </button>
        ))}
      </div>
      <h3>快捷键</h3>
      <dl>
        <div><dt>搜索会话</dt><dd>{modifier} K</dd></div>
        <div><dt>发送消息</dt><dd>Enter</dd></div>
        <div><dt>插入换行</dt><dd>Shift + Enter</dd></div>
      </dl>
      <h3>{local ? "本机数据" : "本机预览"}</h3>
      <p>{local ? "历史保存在本机。退出时清空草稿和发送授权，保留系统密钥。"
        : "仅使用示例项目和模拟回复。会话、草稿和外观设置在刷新或退出后清空。"}</p>
      </>}
    </>
  );
}

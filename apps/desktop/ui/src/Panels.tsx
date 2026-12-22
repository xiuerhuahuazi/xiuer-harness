import { useEffect, useRef, type ReactNode } from "react";
import { Icon } from "./Icon";
import type { Session } from "./workbench";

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

export function Details({ project, session, close, stop, dragRegion }: {
  project: string;
  session: Session;
  close: () => void;
  stop?: () => void;
  dragRegion?: "deep";
}) {
  return (
    <aside className="details" aria-label="会话详情">
      <div className="panel-heading" data-tauri-drag-region={dragRegion}>
        <h2>会话详情</h2>
        <button className="icon-button" aria-label="关闭详情" onClick={close}><Icon name="close" /></button>
      </div>
      {stop && <button className="nav-action new" onClick={stop}><Icon name="stop" />停止模拟</button>}
      <dl>
        <div><dt>示例项目</dt><dd>{project}</dd></div>
        <div><dt>会话</dt><dd>{session.title}</dd></div>
        <div><dt>消息</dt><dd>{session.messages.length} 条</dd></div>
      </dl>
      <h3>本机状态</h3>
      <dl>
        <div><dt>工作区权限</dt><dd>默认只读</dd></div>
        <div><dt>引擎适配器</dt><dd>未启动</dd></div>
        <div><dt>工具调用</dt><dd>无</dd></div>
      </dl>
      <p>当前为离线预览。项目和回复均为示例，未打开本机目录，也不会向模型发送内容。</p>
    </aside>
  );
}

export function Settings({ appearance, change, modifier }: {
  appearance: Appearance;
  change: (next: Appearance) => void;
  modifier: string;
}) {
  return (
    <>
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
      <h3>本机预览</h3>
      <p>仅使用示例项目和模拟回复。会话、草稿和外观设置在刷新或退出后清空。</p>
    </>
  );
}

import { useEffect, useState } from "react";
import { Icon } from "./Icon";
import type { Approval, Workbench } from "./workbench";

function Changes({ diff }: { diff: Approval["diff"] }) {
  let before = diff.firstLine - diff.contextBefore.length;
  let after = before;
  function rows(lines: string[], kind: "context" | "add" | "remove") {
    return lines.map((text, index) => (
      <div key={kind + index} className={"diff-row " + kind}>
        <span>{kind !== "add" && before++}</span>
        <span>{kind !== "remove" && after++}</span>
        <span>{kind === "add" ? "+" : kind === "remove" ? "−" : " "}</span>
        <code>{text || " "}</code>
      </div>
    ));
  }
  return <div className="patch-preview" aria-label="文件差异" tabIndex={0}>
    {rows(diff.contextBefore, "context")}
    {rows(diff.removed, "remove")}
    {rows(diff.added, "add")}
    {rows(diff.contextAfter, "context")}
    {diff.oldFinalNewline !== diff.newFinalNewline &&
      <div className="newline-note">{diff.newFinalNewline ? "添加文件末尾换行" : "移除文件末尾换行"}</div>}
  </div>;
}

export function ApprovalPanel({ item, project, directory, decide, close, stop, dragRegion }: {
  item: Approval; project: string; directory?: string; close: () => void; stop: () => void; dragRegion?: "deep";
  decide: NonNullable<Workbench["local"]>["approval"];
}) {
  const [now, tick] = useState(Date.now);
  const [pending, setPending] = useState(false);
  useEffect(() => {
    const timer = window.setInterval(() => tick(Date.now()), 500);
    return () => window.clearInterval(timer);
  }, []);
  const remaining = Math.max(0, Math.ceil((item.expiresAt - now) / 1000));
  const time = Math.floor(remaining / 60) + ":" + String(remaining % 60).padStart(2, "0");
  const submit = async (decision: "approve" | "reject") => {
    if (pending || remaining === 0) return;
    setPending(true);
    if (!await decide(item.approvalId, decision)) setPending(false);
  };
  return <aside className="details approval" aria-label="确认文件修改">
    <div className="panel-heading" data-tauri-drag-region={dragRegion}>
      <h2>确认文件修改</h2>
      <button className="icon-button" aria-label="收起差异" onClick={close}><Icon name="close" /></button>
    </div>
    <div className="approval-meta">
      <span className="truncate"><Icon name="folder" size={15} />{project}</span>
      <time aria-label="剩余审批时间">{remaining ? time : "已过期"}</time>
    </div>
    {directory && <bdi className="approval-directory" title={directory}>{directory}</bdi>}
    <div className="patch-file">
      <Icon name="file" size={16} /><bdi>{item.path}</bdi>
      <span className="add">+{item.diff.added.length}</span>
      <span className="remove">−{item.diff.removed.length}</span>
    </div>
    <Changes diff={item.diff} />
    <div className="approval-actions">
      <p>仅批准上方这一次修改。切换会话或倒计时结束后，本次审批失效。</p>
      <div>
        <button type="button" className="stop-task" onClick={stop}>停止任务</button>
        <button type="button" disabled={pending || !remaining} data-decision="reject" onClick={() => void submit("reject")}>拒绝本次</button>
        <button type="button" disabled={pending || !remaining} data-decision="approve" onClick={() => void submit("approve")}>批准一次</button>
      </div>
    </div>
  </aside>;
}

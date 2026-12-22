import { Icon } from "./Icon";
import type { Workbench } from "./workbench";

const reasons: Record<string, string> = {
  EDITED: "文件内容与修改前后版本均不符。",
  IDENTITY: "目录或文件身份发生变化。",
  UNAVAILABLE: "无法读取原文件，可能已移动、删除或被锁定。",
  STAGE: "暂存文件的归属无法确认，已保留该文件。",
  INCOMPLETE: "旧记录缺少完整的文件证据。",
};

export function RecoveryNotice({ session, playing, local }: Pick<Workbench, "session" | "playing"> & {
  local: NonNullable<Workbench["local"]>;
}) {
  const pending = local.reviews.filter(r => r.workspaceId === session.projectId);
  const item = pending[0];
  if (!item) return null;
  const disabled = !!(playing || local.loading || local.sending || local.updating);
  return <section className="recovery" aria-label="文件复核" role="status">
    <Icon name="shield" size={18} />
    <div>
      <strong>项目暂时只读 · {pending.length} 项待复核</strong>
      <p><bdi>{item.path ?? "路径未知"}</bdi>　{reasons[item.reason] ?? "无法确认写入结果或文件权限。"}</p>
      <details>
        <summary>核对操作记录</summary>
        <p><bdi>{item.root}</bdi></p>
        <p>操作编号 <code>{item.operationId}</code></p>
        <p>请先检查当前文件。确认只会登记决定，文件保持原样。</p>
      </details>
    </div>
    <button disabled={disabled} onClick={() => void local.acknowledge(item.operationId)}>保留现状并结束复核</button>
  </section>;
}

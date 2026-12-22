import { Icon } from "./Icon";
import type { ToolCall } from "./workbench";

const reasons: Record<string, string> = {
  EMPTY_TEXT: "原文不能为空", NO_MATCH: "未找到原文", AMBIGUOUS_MATCH: "匹配多处", NO_CHANGE: "内容无变化",
  MIXED_EOL: "换行格式混用", STALE_READ: "需要重新读取", WRITE_BUSY: "正在处理另一项修改",
  WRITE_LIMIT: "本轮已写入一次", APPROVAL_EXPIRED: "审批已过期", REVIEW_REQUIRED: "文件待核对",
  DENIED: "访问被拒绝", INVALID_PATH: "路径无效", NOT_FOUND: "找不到文件",
  NOT_TEXT: "不是 UTF-8 文本", TOO_LARGE: "超过 128 KiB", CONFLICT: "项目或文件已改变",
  CANCELLED: "已取消", RESTART: "上次任务已中断", WORKER_LOST: "任务已中断", IO_ERROR: "读取失败",
};

function result(tool: ToolCall) {
  switch (tool.fileOutcome) {
    case "target_present": return "核对后目标内容已存在";
    case "original_present": return "仍为原版本";
    case "needs_review": return "待人工复核";
    case "acknowledged": return "已保留现状";
  }
  if (tool.decision === "rejected") return "本次修改被拒绝";
  if (tool.decision === "superseded") return "审批已失效";
  if (tool.name === "workspace_patch" && tool.status === "completed") return "已批准 · 写入已核验";
  if (tool.decision === "approved") {
    const status = tool.status === "running" ? "正在核验" : tool.resultCode === "IO_ERROR"
      ? "写入失败" : reasons[tool.resultCode ?? ""] ?? "未核验";
    return "已批准 · " + status;
  }
  if (tool.status === "running") return "进行中";
  if (tool.status !== "completed") return reasons[tool.resultCode ?? ""] ?? "未完成";
  if (tool.entryCount == null) return "已读取";
  return tool.entryCount + (tool.truncated ? " 项 · 已截断" : " 项");
}

export function ToolCards({ tools }: { tools: ToolCall[] }) {
  if (!tools.length) return null;
  return (
    <ul className="tool-cards" aria-label="工作区操作">
      {tools.map(tool => {
        const list = tool.name === "workspace_list";
        const patch = tool.name === "workspace_patch";
        return <li key={tool.runId + "/" + tool.toolCallId} data-tool={tool.name} data-status={tool.status}>
          <Icon name={list ? "folder" : patch ? "edit" : "file"} size={16} />
          <span>{list ? "列出目录" : patch ? "修改文件" : "读取文件"}</span>
          <bdi title={tool.path ?? undefined}>{tool.path === "." ? "项目根目录" : tool.path ?? "路径已隐藏"}</bdi>
          <span className="tool-result" title={tool.operationId ? "操作编号 " + tool.operationId : tool.resultCode ?? undefined}>{result(tool)}</span>
          {tool.elapsedMs != null && <time>{tool.elapsedMs} ms</time>}
        </li>;
      })}
    </ul>
  );
}

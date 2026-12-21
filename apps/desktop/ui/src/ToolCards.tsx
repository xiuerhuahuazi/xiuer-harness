import { Icon } from "./Icon";
import type { ToolCall } from "./workbench";

const reasons: Record<string, string> = {
  DENIED: "访问被拒绝", INVALID_PATH: "路径无效", NOT_FOUND: "找不到文件",
  NOT_TEXT: "不是 UTF-8 文本", TOO_LARGE: "超过 128 KiB", CONFLICT: "项目或文件已改变",
  CANCELLED: "已取消", RESTART: "上次任务已中断", WORKER_LOST: "任务已中断", IO_ERROR: "读取失败",
};

function result(tool: ToolCall) {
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
        return <li key={tool.runId + "/" + tool.toolCallId} data-tool={tool.name} data-status={tool.status}>
          <Icon name={list ? "folder" : "file"} size={16} />
          <span>{list ? "列出目录" : "读取文件"}</span>
          <bdi title={tool.path ?? undefined}>{tool.path === "." ? "项目根目录" : tool.path ?? "路径已隐藏"}</bdi>
          <span className="tool-result" title={tool.resultCode ?? undefined}>{result(tool)}</span>
          {tool.elapsedMs != null && <time>{tool.elapsedMs} ms</time>}
        </li>;
      })}
    </ul>
  );
}

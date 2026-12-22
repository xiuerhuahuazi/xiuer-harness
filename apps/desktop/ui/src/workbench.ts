export type Project = { id: string; name: string; path?: string; readable?: boolean; practice?: boolean };
export type Mode = "read" | "confirm";
export type FileOutcome = "unchanged" | "verified" | "needs_review" | "original_present" | "target_present" | "acknowledged";
export type ReviewNotice = {
  workspaceId: string; sessionId: string; operationId: string; root: string; path: string | null;
  reason: string; checkedAt: string | null;
};
export type Approval = {
  approvalId: string; workspaceId: string; toolCallId: string; path: string; expiresAt: number;
  diff: { firstLine: number; contextBefore: string[]; removed: string[]; added: string[];
    contextAfter: string[]; oldFinalNewline: boolean; newFinalNewline: boolean };
};
export type ToolCall = {
  runId: string;
  toolCallId: string;
  name: "workspace_list" | "workspace_read" | "workspace_patch";
  decision?: string | null; operationId?: string | null; fileOutcome?: FileOutcome | null;
  path: string | null;
  status: "running" | "completed" | "cancelled" | "failed" | "interrupted";
  resultCode: string | null;
  elapsedMs: number | null;
  entryCount: number | null;
  truncated: boolean | null;
};
export type Selection = { provider: "mock" | "openai" | "ollama"; model: string };
export type OnlineRoute = "application" | "system" | "direct" | "bypass";
export type NetworkReport = {
  desktopVersion: string;
  adapterAvailable: boolean;
  network: {
    sdkVersion: string;
    checking: boolean;
    model: Selection | null;
    onlineSource: OnlineRoute;
    problem: "unsupported" | "auth" | "automatic" | "unavailable" | null;
    last: {
      source: OnlineRoute | "loopback" | "offline";
      sdkReady: boolean;
      diagnostic: boolean;
      auth: "notRequired" | "unverified" | "accepted" | "rejected";
      stream: "starting" | "waiting" | "receiving" | "completed" | "simulated" | "handled" | "cancelled"
        | "timeout" | "interrupted" | "proxyAuth" | "proxy" | "network" | "auth" | "model"
        | "provider" | "history" | "configuration";
    } | null;
  };
};
export type Providers = {
  models: Selection[]; defaultModel: Selection; configured: boolean | null;
  grants: string[]; disclosureVersion: string;
};

export function modelLabel(selection?: Selection) {
  if (!selection) return "未选择模型";
  if (selection.provider === "ollama") return `本机 ${selection.model}`;
  if (selection.provider === "openai") return selection.model;
  return selection.model === "sdk-fixture" ? "Pi SDK 模拟" : "离线模拟";
}

export type RunState = {
  runId: string;
  state: "starting" | "running" | "awaiting_approval" | "committing" | "cancelling" | "cancelled" | "interrupted" | "failed" | "completed";
  stopRequested: boolean;
  reason: string | null;
  attempt: number | null;
};

export type Message = {
  messageId?: string;
  runId?: string;
  role: "user" | "assistant";
  text: string;
  stopped?: boolean;
};

export type Session = {
  selection?: Selection;
  mode?: Mode;
  practice?: boolean;
  readable?: boolean;
  pendingApproval?: Approval | null;
  fileOutcome?: FileOutcome | null;
  archivedDemo?: boolean;
  stopPending?: boolean;
  historyTruncated?: boolean;
  historyError?: boolean;
  workspaceAvailable?: boolean;
  updatedAt?: string;
  run?: RunState | null;
  id: string;
  projectId: string;
  title: string;
  messages: Message[];
  tools?: ToolCall[];
  draft: string;
};

export type Suggestion = { icon: "tree" | "code" | "flask"; label: string; prompt: string };

// Only view data and UI intents cross this boundary. Native capabilities stay in Rust.
export interface Workbench {
  projects: Project[];
  sessions: Session[];
  session: Session;
  suggestions: readonly Suggestion[];
  playing?: string;
  local?: {
    providers?: Providers;
    diagnostics(sessionId: string, selection?: Selection): Promise<NetworkReport>;
    checkConnection(selection: Selection): Promise<NetworkReport | string | null>;
    stopCheck(): Promise<void>;
    configureProxy(address: string | null): Promise<string | null>;
    historyPath?: string;
    clear(): Promise<boolean>;
    allowed: boolean;
    updating: boolean;
    refreshProviders(): void;
    credential(action: "set" | "remove"): void;
    consent(allow: boolean): void;
    choose(selection: Selection): void;
    pick(temporary?: boolean): void;
    practice(): void;
    reviews: ReviewNotice[];
    acknowledge(operationId: string): Promise<void>;
    mode(value: Mode): void;
    approval(id: string, decision: "approve" | "reject"): Promise<boolean>;
    reconnect(): void;
    loading: boolean;
    sending: boolean;
    available: boolean;
    error?: string;
  };
  select(id: string): void;
  create(projectId: string): void;
  edit(text: string): void;
  submit(): void;
  stop(): void;
}

export function runLabel({ run, selection, stopPending }: Session) {
  if (!run) return "等待发送";
  if (stopPending) return run.state === "committing" ? "正在停止，等待文件核验…" : "正在停止…";
  const provider = selection?.provider ?? "mock";
  if (run.attempt && run.state === "running") return `正在重试 · 第 ${run.attempt} 次`;
  return {
    starting: provider === "mock" ? "正在启动模拟进程…" : "正在启动 Pi SDK…",
    running: provider === "ollama" ? "正在等待本机 Ollama 回复…" : provider === "openai" ? "正在等待 OpenAI 回复…" : "正在模拟回复…",
    awaiting_approval: "等待你确认文件改动", committing: "正在写入并核对文件…",
    cancelling: "正在停止…",
    completed: "已完成", cancelled: "已停止", failed: "请求失败", interrupted: "已中断",
  }[run.state];
}

export function sessionLabel(session: Session) {
  return session.messages.length ? session.title : session.draft.trim() || session.title;
}

export function filterSessions(sessions: Session[], query: string) {
  const term = query.trim().toLowerCase();
  return sessions.filter(({ title, draft, messages }) =>
    [title, draft, ...messages.map(({ text }) => text)].some(text => text.toLowerCase().includes(term))
  );
}

export function draftError(text: string) {
  if (new TextEncoder().encode(text).length > 32 * 1024) return "消息超过 32 KiB，请缩短后发送。";
  if (!text.trim()) return "请输入任务内容。";
}

export function isSubmitKey(event: Pick<KeyboardEvent,
  "key" | "keyCode" | "isComposing" | "shiftKey" | "ctrlKey" | "altKey" | "metaKey" | "repeat">) {
  // WebKit can report the candidate-confirming Enter after compositionend.
  return event.key === "Enter" && !event.isComposing && event.keyCode !== 229
    && !event.shiftKey && !event.ctrlKey && !event.altKey && !event.metaKey && !event.repeat;
}

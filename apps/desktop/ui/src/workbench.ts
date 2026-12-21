export type Project = { id: string; name: string; path?: string };

export type RunState = {
  runId: string;
  state: "starting" | "running" | "cancelling" | "cancelled" | "interrupted" | "failed" | "completed";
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
  run?: RunState | null;
  id: string;
  projectId: string;
  title: string;
  messages: Message[];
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
    pick(temporary?: boolean): void;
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

export function runLabel(run?: RunState | null) {
  if (!run) return "等待发送";
  if (run.attempt && run.state === "running") return `正在重试 · 第 ${run.attempt} 次`;
  return {
    starting: "正在启动模拟进程…", running: "正在模拟回复…", cancelling: "正在停止…",
    completed: "已完成", cancelled: "已停止", failed: "模拟失败", interrupted: "已中断",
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

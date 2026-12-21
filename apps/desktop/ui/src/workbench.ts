export type Project = { id: string; name: string };

export type Message = {
  role: "user" | "assistant";
  text: string;
  stopped?: boolean;
};

export type Session = {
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
  select(id: string): void;
  create(projectId: string): void;
  edit(text: string): void;
  submit(): void;
  stop(): void;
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

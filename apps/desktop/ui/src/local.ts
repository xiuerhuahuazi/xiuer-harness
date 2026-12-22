import { Channel, invoke } from "@tauri-apps/api/core";
import { useEffect, useState, useSyncExternalStore } from "react";
import { draftError, type Approval, type ReviewNotice, type FileOutcome, type Mode, type NetworkReport, type Message, type Project, type Providers, type RunState, type Selection, type Session, type ToolCall, type Workbench } from "./workbench";

type Workspace = { workspaceId: string; name: string; displayPath: string; readable?: boolean; practice?: boolean; mode: "read" };
type Index = { reviews?: ReviewNotice[]; historyPath?: string; projects: Workspace[]; sessionIds: string[]; activeSessionId: string | null; available: boolean;
  defaultModel: Selection; grants: string[] };
export type Snapshot = Selection & {
  sessionId: string; workspaceId: string; revision: number; title: string;
  messages: Message[]; tools?: ToolCall[]; run: RunState | null;
  mode?: Mode; pendingApproval?: Approval | null; fileOutcome?: FileOutcome | null;
  historyTruncated?: boolean; historyError?: boolean; workspaceAvailable?: boolean; updatedAt?: string;
};

export type Change = { sessionId: string; runId: string; revision: number } & (
  | { type: "run.changed"; data: RunState & { title: string; user?: Message } }
  | { type: "tool.changed"; data: ToolCall }
  | { type: "approval.requested"; data: Approval }
  | { type: "approval.closed"; data: { approvalId: string; reason: string } }
  | { type: "file.reconciled"; data: { operationId: string; path: string; fileOutcome: FileOutcome; checkedAt: string } }
  | { type: "text.delta"; data: { messageId: string; delta: string } }
  | { type: "message.final"; data: { messageId: string; text: string } }
);

type Reply<T> = { ok: true; data: T } | { ok: false; error: { code: string; message: string; retryable: boolean } };
class CommandError extends Error {
  constructor(readonly code: string, message: string) { super(message); }
}

async function request<T>(command: string, fields: object = {}): Promise<T> {
  const reply = await invoke<Reply<T>>("workbench", { request: { command, ...fields } });
  if (!reply.ok) throw new CommandError(reply.error.code, reply.error.message);
  return reply.data;
}

export const nativeBridge = {
  acknowledge: (operationId: string) => request<{ acknowledged: boolean }>("recovery.acknowledge", { operationId }),
  clear: (sessionId: string) => request<{ cleared: boolean }>("session.clear", { sessionId }),
  list: () => request<Index>("workspace.list"),
  pick: (temporary: boolean) => request<Workspace | null>(temporary ? "workspace.temporary" : "workspace.pick"),
  open: (workspaceId: string, selection: Selection) => request<Snapshot>("session.open", { workspaceId, ...selection }),
  diagnostics: (sessionId: string, selection?: Selection) => request<NetworkReport>("diagnostics.check",
    { sessionId: sessionId || null, ...selection, scope: "local" }),
  check: (sessionId: string, selection: Selection) => request<NetworkReport | null>("diagnostics.check",
    { sessionId, ...selection, scope: "network" }),
  stopCheck: (sessionId: string) => request<null>("diagnostics.cancel", { sessionId }),
  proxy: (address: string | null) => request<null>("proxy.configure", {
    policy: address === null ? { mode: "system" } : { mode: "manual", address },
  }),
  providers: () => request<Providers>("provider.list"),
  credential: (action: "set" | "remove") => request<{ configured: boolean }>("provider.configure", { provider: "openai", action }),
  decide: (workspaceId: string, disclosureVersion: string, allow: boolean) =>
    request<{ grants: string[] }>("consent.decide", { workspaceId, provider: "openai", disclosureVersion, allow }),
  practice: () => request<Workspace>("workspace.practice"),
  focus: (sessionId: string) => request<null>("session.focus", { sessionId }),
  approval: (approvalId: string, decision: "approve" | "reject") => request<{ accepted: boolean }>("approval.decide", { approvalId, decision }),
  configure: (sessionId: string, model: string, mode: Mode = "read") => request<Snapshot>("session.configure", { sessionId, mode, model }),
  snapshot: (sessionId: string) => request<Snapshot>("run.snapshot", { sessionId }),
  subscribe: (sessionId: string, afterRevision: number, receive: (change: Change) => void) =>
    request<null>("run.subscribe", { sessionId, afterRevision, channel: new Channel(receive) }),
  start: (sessionId: string, clientRequestId: string, text: string) =>
    request<RunState>("run.start", { sessionId, clientRequestId, text }),
  cancel: (sessionId: string, runId: string) => request<RunState>("run.cancel", { sessionId, runId }),
};

function project(item: Workspace): Project {
  return { id: item.workspaceId, name: item.name, path: item.displayPath, readable: item.readable, practice: item.practice };
}

function active(view: Snapshot) {
  return view.run && ["starting", "running", "awaiting_approval", "committing", "cancelling"].includes(view.run.state);
}

// Null signals a gap. Never guess what a missing event contained or resubmit on refresh.
export function advance(view: Snapshot, change: Change): Snapshot | null {
  if (view.sessionId !== change.sessionId || change.revision <= view.revision) return view;
  if (change.revision !== view.revision + 1) return null;
  const { revision, runId } = change;
  if (change.type === "run.changed") {
    const { user, title, ...run } = change.data;
    if (run.runId !== runId || (!user && view.run?.runId !== runId)) return null;
    if (!["starting", "running", "awaiting_approval", "committing", "cancelling"].includes(run.state)
      && view.tools?.some(t => t.runId === runId && t.status === "running")) return null;
    return { ...view, revision, run, title, ...(user && { pendingApproval: null, fileOutcome: null }),
      ...(run.stopRequested && { pendingApproval: null }), messages: user ? [...view.messages, user] : view.messages };
  }
  if (!view.run || view.run.runId !== runId || !active(view)) return null;
  if (change.type === "approval.requested") {
    const item = change.data;
    if (view.mode !== "confirm" || view.run.stopRequested || item.workspaceId !== view.workspaceId
      || !view.tools?.some(t => t.runId === runId && t.toolCallId === item.toolCallId && t.name === "workspace_patch"
        && t.status === "running" && t.path === item.path)) return null;
    return { ...view, revision, pendingApproval: item, run: { ...view.run, state: "awaiting_approval" } };
  }
  if (change.type === "approval.closed") {
    if (view.pendingApproval?.approvalId !== change.data.approvalId && !view.run.stopRequested) return null;
    return { ...view, revision, pendingApproval: null, run: { ...view.run,
      state: view.run.stopRequested ? "cancelling" : change.data.reason === "approved" ? "committing" : "running" } };
  }
  if (change.type === "file.reconciled") {
    return { ...view, revision, fileOutcome: change.data.fileOutcome,
      ...(change.data.fileOutcome === "needs_review" && { mode: "read" as const }),
      run: { ...view.run, state: view.run.stopRequested ? "cancelling" : "running" } };
  }
  if (change.type === "tool.changed") {
    if (change.data.runId !== runId) return null;
    const tools = view.tools?.slice() ?? [];
    const index = tools.findIndex(t => t.runId === runId && t.toolCallId === change.data.toolCallId);
    if (index !== -1 && (tools[index]?.name !== change.data.name || tools[index]?.status !== "running")) return null;
    tools[index === -1 ? tools.length : index] = change.data;
    return { ...view, tools, revision,
      fileOutcome: change.data.name === "workspace_patch" ? view.fileOutcome ?? "unchanged" : view.fileOutcome };
  }
  const { messageId } = change.data;
  const messages = view.messages.slice();
  const index = messages.findIndex(m => m.role === "assistant" && m.runId === runId && m.messageId === messageId);
  const text = change.type === "text.delta" ? (messages[index]?.text ?? "") + change.data.delta : change.data.text;
  messages[index === -1 ? messages.length : index] = { role: "assistant", messageId, runId, text };
  return { ...view, revision, messages, run: { ...view.run, attempt: null } };
}

const suggestions = [
  { icon: "tree", label: "试试流式回复", prompt: "你好，请演示本机流式回复。" },
  { icon: "flask", label: "模拟重试", prompt: "/retry" },
  { icon: "code", label: "等待我停止", prompt: "/wait" },
] as const;
const practicePrompt = "请先使用 workspace_read 读取 README.md，再调用 workspace_patch，把唯一一处 npm start 改成 npm run dev。oldText 只填 npm start，newText 只填 npm run dev。只提议这一次，等待工具返回后简短说明结果。";
const practiceEdit = { icon: "code", label: "修改启动命令", prompt: "把 README.md 中的 npm start 改成 npm run dev。" } as const;
const inspectProject = { icon: "tree", label: "查看项目目录", prompt: "请调用 workspace_list 列出项目根目录，再简要说明目录结构。" } as const;
const smoke = [{ icon: "flask", label: "填入测试消息", prompt: "请只回复「连接成功」。" }] as const;

// The WebView owns drafts and selection. Each Rust session owns one replaceable subscription.
export class LocalClient {
  private providers?: Providers;
  private historyPath?: string;
  private grants: string[] = [];
  private reviews: ReviewNotice[] = [];
  private defaultModel?: Selection;
  private updating = false;
  private views = new Map<string, Snapshot>();
  private projects: Project[] = [];
  private drafts = new Map<string, string>();
  private tokens = new Map<string, symbol>();
  private selected = "";
  private pending = new Map<string, { text: string; request: string }>();
  // A click can precede the Rust cancellation event. Keep the intent out of the revisioned snapshot.
  private stopping?: { sessionId: string; runId: string };
  private switching = false;
  private sending = false;
  private loading = true;
  private restoration = 0;
  private available = false;
  private error?: string;
  private listeners = new Set<() => void>();
  private diagnostics = (id: string, selection?: Selection) => this.api.diagnostics(id, selection);
  private state = this.materialize();

  constructor(private readonly api = nativeBridge) {}

  listen = (callback: () => void) => {
    this.listeners.add(callback);
    return () => { this.listeners.delete(callback); };
  };

  snapshot = () => this.state;

  private emit() {
    if (this.stopping) {
      const view = this.views.get(this.stopping.sessionId);
      if (!view || view.run?.runId !== this.stopping.runId || view.run.stopRequested || !active(view)) {
        this.stopping = undefined;
      }
    }
    this.state = this.materialize();
    this.listeners.forEach(callback => callback());
  }

  private report(error: unknown) {
    this.error = error instanceof CommandError ? error.message : "无法连接本机工作台，请重新同步。";
    this.emit();
  }

  private materialize(): Workbench {
    const sessions: Session[] = Array.from(this.views.values(), view => ({
      id: view.sessionId, projectId: view.workspaceId, title: view.title,
      selection: { provider: view.provider, model: view.model },
      readable: this.projects.some(p => p.id === view.workspaceId && p.readable),
      mode: view.mode, practice: this.projects.some(p => p.id === view.workspaceId && p.practice),
      stopPending: this.stopping?.sessionId === view.sessionId,
      pendingApproval: this.stopping?.sessionId === view.sessionId ? null : view.pendingApproval,
      fileOutcome: view.fileOutcome,
      archivedDemo: view.provider === "mock" && this.defaultModel?.provider !== "mock",
      historyTruncated: view.historyTruncated, historyError: view.historyError,
      workspaceAvailable: view.workspaceAvailable, updatedAt: view.updatedAt,
      messages: view.messages, tools: view.tools, run: view.run, draft: this.drafts.get(view.sessionId) ?? "",
    }));
    const session: Session = sessions.find(s => s.id === this.selected) ?? sessions[0]
      ?? { id: "", projectId: "", title: "开始", messages: [], draft: "" };
    const playing = Array.from(this.views.values()).find(active)?.sessionId;
    return {
      projects: this.projects, sessions, session, playing,
      suggestions: session.practice && session.mode === "confirm"
        ? [session.selection?.provider === "ollama" ? { ...practiceEdit, prompt: practicePrompt } : practiceEdit]
        : session.selection?.model === "fixture-v1" ? suggestions
        : session.selection?.provider === "ollama" && this.projects.some(p => p.id === session.projectId && p.readable)
          ? [inspectProject, ...smoke] : smoke,
      select: id => this.select(id),
      create: id => { void this.open(id); },
      edit: text => { this.drafts.set(session.id, text); this.emit(); },
      submit: () => { void this.submit(session); },
      stop: () => { void this.stop(session); },
      local: {
        reviews: this.reviews, acknowledge: id => this.acknowledge(id),
        clear: () => this.clear(session.id), historyPath: this.historyPath,
        diagnostics: this.diagnostics,
        checkConnection: async selection => {
          try { return await this.api.check(session.id, selection); }
          catch (error) { return error instanceof CommandError ? error.message : "连接测试未完成，请刷新状态。"; }
        },
        stopCheck: async () => { await this.api.stopCheck(session.id); },
        configureProxy: async address => {
          try { return await this.api.proxy(address); }
          catch (error) { return error instanceof CommandError ? error.message : "无法更改代理，请重试。"; }
        },
        providers: this.providers, allowed: this.grants.includes(session.projectId), updating: this.updating,
        refreshProviders: () => { void this.updateProviders(); },
        credential: action => { void this.updateProviders(() => this.api.credential(action)); },
        consent: allow => { void this.decide(session, allow); },
        choose: selection => { void this.choose(session, selection); },
        practice: () => { void this.open(undefined, false, undefined, true); },
        mode: mode => { if (session.selection) void this.choose(session, session.selection, mode); },
        approval: async (id, decision) => {
          if (this.switching || this.stopping || session.id !== this.selected
            || this.views.get(session.id)?.pendingApproval?.approvalId !== id) return false;
          this.error = undefined;
          try { return (await this.api.approval(id, decision)).accepted; }
          catch (error) {
            this.report(error);
            await this.connect(session.id).catch(e => this.report(e));
            return false;
          }
        },
        pick: (temporary = false) => { void this.open(undefined, temporary); },
        reconnect: () => { void this.restore(); },
        sending: this.sending, loading: this.loading, available: this.available, error: this.error,
      },
    };
  }

  private async refreshReviews() {
    this.reviews = (await this.api.list()).reviews ?? [];
    this.emit();
    for (const [id, view] of this.views) {
      if (view.mode === "confirm" && !this.state.playing && this.reviews.some(r => r.workspaceId === view.workspaceId)) {
        await this.connect(id, await this.api.configure(id, view.model, "read"));
      }
    }
  }

  private async acknowledge(operation: string) {
    const ticket = this.reviews.find(r => r.operationId === operation);
    if (!ticket || this.updating || this.loading || this.sending || this.state.playing) return;
    this.updating = true;
    this.error = undefined;
    this.emit();
    try {
      if ((await this.api.acknowledge(operation)).acknowledged) {
        await this.refreshReviews();
        for (const [id, view] of this.views) {
          if (view.workspaceId === ticket.workspaceId) await this.connect(id);
        }
      }
    } catch (error) { this.report(error); }
    finally { this.updating = false; this.emit(); }
  }

  private forget(id: string) {
    this.tokens.delete(id);
    this.views.delete(id);
    this.pending.delete(id);
    this.drafts.delete(id);
  }

  async clear(id: string) {
    if (!id || this.state.playing || this.loading || this.updating || this.sending) return false;
    this.loading = true;
    this.error = undefined;
    this.emit();
    try {
      const { cleared } = await this.api.clear(id);
      if (!cleared) return false;
      const workspace = this.views.get(id)?.workspaceId;
      this.forget(id);
      if (this.selected === id) {
        const next = [...this.views.values()].find(view => view.workspaceId === workspace) ?? this.views.values().next().value;
        this.selected = next?.sessionId ?? "";
        if (typeof history !== "undefined") history.replaceState({ session: this.selected }, "");
      }
      return true;
    } catch (error) { this.report(error); return false; }
    finally { this.loading = false; this.emit(); }
  }

  private async updateProviders(change?: () => Promise<unknown>) {
    if (this.updating) return;
    this.updating = true;
    this.error = undefined;
    this.emit();
    try {
      if (change) await change();
      this.providers = await this.api.providers();
      this.grants = this.providers.grants;
    } catch (error) {
      this.grants = [];
      this.report(error);
    } finally { this.updating = false; this.emit(); }
  }

  async decide(session: Session, allow: boolean) {
    if (!this.providers || !session.projectId || (allow && session.selection?.provider !== "openai")) return;
    const version = this.providers.disclosureVersion;
    if (allow && version !== "openai-v2") return;
    await this.updateProviders(() => this.api.decide(session.projectId, version, allow));
  }

  async choose(session: Session, selection: Selection, mode: Mode = "read") {
    if (!session.id || this.loading || this.sending || this.updating || this.state.playing) return;
    if (session.selection?.provider !== selection.provider) {
      return this.open(session.projectId, false, selection);
    }
    if (session.selection.model === selection.model && (session.mode ?? "read") === mode) return;
    this.loading = true;
    this.error = undefined;
    this.emit();
    try {
      await this.connect(session.id, await this.api.configure(session.id, selection.model, mode));
    } catch (error) { this.report(error); }
    finally { this.loading = false; this.emit(); }
  }

  private async select(id: string) {
    if (this.switching || !this.views.has(id)) return;
    const activeId = this.state.playing ?? (this.sending ? this.selected : undefined);
    if (this.selected !== id && activeId && this.views.get(activeId)?.mode === "confirm") {
      this.switching = true;
      try { await this.api.focus(id); }
      catch (error) { this.report(error); return; }
      finally { this.switching = false; }
      if (!this.views.has(id)) return;
    }
    this.selected = id;
    // Store only an opaque selection in the current navigation entry, never a prompt or path.
    if (typeof history !== "undefined") history.replaceState({ session: id }, "");
    this.emit();
  }

  async restore() {
    const restoration = ++this.restoration;
    let foregroundReady = false;
    this.loading = true;
    this.error = undefined;
    this.emit();
    try {
      const index = await this.api.list();
      if (restoration !== this.restoration) return;
      this.historyPath = index.historyPath;
      this.reviews = index.reviews ?? [];
      for (const id of this.views.keys()) if (!index.sessionIds.includes(id)) this.forget(id);
      this.grants = index.grants;
      this.defaultModel = index.defaultModel;
      this.available = index.available;
      if (!this.available) this.error = "应用运行时不完整。请退出并重新安装完整应用，保留本机历史目录。";
      this.projects = index.projects.map(project);
      const chosen = typeof history === "undefined" ? undefined : history.state?.session;
      this.selected = index.sessionIds.includes(chosen) ? chosen : index.activeSessionId ?? index.sessionIds[0] ?? "";
      if (index.activeSessionId && this.selected) await this.api.focus(this.selected);
      const foreground = new Set([this.selected, index.activeSessionId]);
      for (const id of foreground) if (id) await this.connect(id);
      if (restoration !== this.restoration) return;
      // Only the selected and active sessions need to block input on cold startup.
      foregroundReady = true;
      this.loading = false;
      this.emit();
      for (const id of index.sessionIds) {
        if (restoration !== this.restoration) return;
        if (!foreground.has(id) && !this.views.has(id)) await this.connect(id);
      }
    } catch (error) {
      if (restoration === this.restoration) this.report(error);
    } finally {
      if (!foregroundReady && restoration === this.restoration) {
        this.loading = false;
        this.emit();
      }
    }
  }

  private async connect(id: string, initial?: Snapshot) {
    const token = Symbol();
    this.tokens.set(id, token);
    for (let attempt = 0; attempt < 3; attempt++) {
      const view = (attempt === 0 && initial) || await this.api.snapshot(id);
      if (this.tokens.get(id) !== token) return;
      this.views.set(id, view);
      this.emit();
      try {
        await this.api.subscribe(id, view.revision, change => {
          if (this.tokens.get(id) !== token) return;
          const current = this.views.get(id)!;
          const next = advance(current, change);
          if (!next) {
            void this.connect(id).catch(error => this.report(error));
          } else if (current !== next) {
            this.views.set(id, next);
            this.emit();
            if (next.fileOutcome === "needs_review" && !active(next)) {
              void this.refreshReviews().catch(e => this.report(e));
            }
          }
        });
        return;
      } catch (error) {
        if (!(error instanceof CommandError) || error.code !== "RESYNC_REQUIRED") throw error;
      }
    }
    throw new Error("snapshot expired");
  }

  // Also cover a lost terminal event with no subsequent revision to expose the gap.
  async checkProgress() {
    const id = this.state.playing;
    if (!id || this.loading) return;
    try {
      const current = await this.api.snapshot(id);
      if (current.revision > this.views.get(id)!.revision) {
        await this.connect(id, current);
        if (current.fileOutcome === "needs_review") await this.refreshReviews();
      }
    } catch (error) { this.report(error); }
  }

  async open(workspaceId?: string, temporary = false, selection?: Selection, practice = false) {
    if (this.loading || !this.available || !this.defaultModel) return;
    this.loading = true;
    this.error = undefined;
    this.emit();
    try {
      if (practice) {
        if (this.defaultModel.provider === "openai") {
          this.error = "请使用本机模型或模拟模型进行审批练习。";
          return;
        }
        selection = this.defaultModel.provider === "mock"
          ? { provider: "mock", model: "sdk-fixture" } : this.defaultModel;
      }
      if (!workspaceId) {
        const picked = practice ? await this.api.practice() : await this.api.pick(temporary);
        if (!picked) return;
        workspaceId = picked.workspaceId;
        this.projects = [project(picked), ...this.projects.filter(p => p.id !== workspaceId)];
        const existing = this.state.sessions.find(s => s.projectId === workspaceId);
        if (existing) {
          // The original directory may have returned since the history was opened.
          await this.connect(existing.id);
          return this.select(existing.id);
        }
      }
      const current = this.state.session;
      const sameProject = current.projectId === workspaceId && !current.archivedDemo ? current.selection : undefined;
      const view = await this.api.open(workspaceId, selection ?? sameProject ?? this.defaultModel);
      await this.connect(view.sessionId, view);
      await this.select(view.sessionId);
    } catch (error) { this.report(error); }
    finally { this.loading = false; this.emit(); }
  }

  async submit(session: Session) {
    const { id, draft } = session;
    if (!id || !this.available || this.loading || this.updating || this.sending || this.state.playing || draftError(draft)) return;
    if (session.archivedDemo || session.historyError || session.workspaceAvailable === false) return;
    if (session.selection?.provider === "openai" && !this.grants.includes(session.projectId)) return;
    this.sending = true;
    this.error = undefined;
    this.emit();
    try {
      // A lost invoke reply is ambiguous. A manual retry of unchanged text must use the same key.
      const previous = this.pending.get(id);
      const request = previous?.text === draft ? previous.request : crypto.randomUUID();
      this.pending.set(id, { text: draft, request });
      const run = await this.api.start(id, request, draft);
      this.pending.delete(id);
      if (this.drafts.get(id) === draft) this.drafts.delete(id);
      if (this.selected && this.selected !== id) await this.api.focus(this.selected);
      if (this.views.get(id)?.run?.runId !== run.runId) await this.connect(id);
    } catch (error) {
      if (error instanceof CommandError) this.pending.delete(id);
      this.report(error);
    } finally {
      this.sending = false;
      this.emit();
    }
  }

  async stop(session: Session) {
    const run = this.views.get(session.id)?.run;
    if (this.stopping || !run || run.runId !== session.run?.runId || run.stopRequested || this.state.playing !== session.id) return;
    const request = { sessionId: session.id, runId: run.runId };
    this.stopping = request;
    this.error = undefined;
    this.emit();
    try {
      const reply = await this.api.cancel(session.id, run.runId);
      // A terminal event or a newer run can arrive before this reply.
      if (this.stopping === request && !reply.stopRequested) {
        this.stopping = undefined;
        this.emit();
        await this.checkProgress();
      }
    } catch (error) {
      if (this.stopping !== request) return;
      this.stopping = undefined;
      this.report(error);
    }
  }
}

export function useLocal(): Workbench {
  const [client] = useState(() => new LocalClient());
  const state = useSyncExternalStore(client.listen, client.snapshot);
  useEffect(() => {
    void client.restore();
    const timer = window.setInterval(() => void client.checkProgress(), 3000);
    return () => window.clearInterval(timer);
  }, [client]);
  return state;
}

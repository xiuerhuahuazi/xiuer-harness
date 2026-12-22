import assert from "node:assert/strict";
import { test } from "node:test";
import { renderToStaticMarkup } from "react-dom/server";
import { ApprovalPanel } from "../src/ApprovalPanel";
import { ToolCards } from "../src/ToolCards";
import { App } from "../src/App";
import { Details } from "../src/Panels";
import { ConnectionStatus } from "../src/NetworkSettings";
import { advance, LocalClient, type Change, type Snapshot, type nativeBridge } from "../src/local";
import type { RunState } from "../src/workbench";

const defaultModel = { provider: "mock", model: "fixture-v1" } as const;
const online = { provider: "openai", model: "gpt-5-mini" } as const;
const project = { workspaceId: "example", name: "示例", displayPath: "临时目录/示例", mode: "read" as const };
const running: RunState = { runId: "r", state: "running", reason: null, attempt: null, stopRequested: false };
const before: Snapshot = {
  ...defaultModel,
  sessionId: "a", workspaceId: "example", title: "测试", revision: 2, run: running,
  messages: [{ role: "user", text: "/retry", runId: "r", messageId: "r" }],
};
const final: Change = {
  sessionId: "a", revision: 5, runId: "r", type: "message.final", data: { messageId: "m", text: "完整回答" },
};
const after: Snapshot = {
  ...before, revision: 6, run: { ...running, state: "completed" },
  messages: [...before.messages, { role: "assistant", messageId: "m", runId: "r", text: "完整回答" }],
};
const blank: Snapshot = { ...before, revision: 0, messages: [], run: null };

function bridge(overrides: Partial<typeof nativeBridge>): typeof nativeBridge {
  return {
    async list() { return { projects: [project], sessionIds: ["a"], activeSessionId: null, available: true, defaultModel, grants: [] }; },
    async providers() { return { models: [defaultModel, online], defaultModel, grants: [], disclosureVersion: "openai-v2", configured: false }; },
    async check() { throw new Error("unexpected network check"); },
    async stopCheck() { throw new Error("unexpected cancellation"); },
    async diagnostics() { throw new Error("unexpected query"); },
    async proxy() { throw new Error("unexpected proxy change"); },
    async credential() { throw new Error("unexpected credential change"); },
    async configure() { throw new Error("unexpected model change"); },
    async decide() { throw new Error("unexpected consent"); },
    async clear() { throw new Error("unexpected clear"); },
    async pick() { return null; },
    async acknowledge() { throw new Error("unexpected review"); },
    async practice() { throw new Error("unexpected practice project"); },
    async focus() { return null; },
    async approval() { throw new Error("unexpected decision"); },
    async open() { return blank; },
    async snapshot() { return blank; },
    async subscribe() { return null; },
    async start() { throw new Error("unexpected submission"); },
    async cancel() { throw new Error("unexpected cancellation"); },
    ...overrides,
  };
}

test("native entry is empty until Rust returns a workspace and cancellation preserves current state", async () => {
  const empty = new LocalClient(bridge({ async list() { return { projects: [], sessionIds: [], activeSessionId: null, available: true, defaultModel, grants: [] }; } }));
  await empty.restore();
  const html = renderToStaticMarkup(<App platform="MacIntel" workbench={empty.snapshot()} />);
  assert.match(html, /打开文件夹.*最近项目.*设置.*只读访问.*使用临时项目/);
  assert.doesNotMatch(html, /示例项目|<textarea|notes-app/);
  const client = new LocalClient(bridge({}));
  await client.restore();
  client.snapshot().edit("保留草稿");
  await client.open();
  assert.equal(client.snapshot().session.draft, "保留草稿");
  assert.equal(client.snapshot().sessions.length, 1);
});

test("the empty desktop never presents a build default as a selected or connected model", async () => {
  for (const model of [defaultModel, { provider: "ollama", model: "device-local:test" } as const, online]) {
    const client = new LocalClient(bridge({
      async list() { return { projects: [], sessionIds: [], activeSessionId: null, available: true, defaultModel: model, grants: [] }; },
    }));
    await client.restore();
    const state = client.snapshot();
    assert.equal(state.session.selection, undefined);
    for (const platform of ["Win32", "MacIntel"]) {
      const home = renderToStaticMarkup(<App platform={platform} workbench={state} />);
      assert.match(home, /未选择模型.*打开项目后/);
      assert.doesNotMatch(home, /模拟|Qwen|Ollama|OpenAI|已连接|<i>/);
    }
    const details = renderToStaticMarkup(<Details local session={state.session} project="尚未选择" close={() => {}} />);
    assert.match(details, /未选择模型.*未开始/);
    assert.doesNotMatch(details, /模拟|已连接|等待发送/);
  }
});

test("a session displays its returned model without assuming it is installed on this device", async () => {
  const selection = { provider: "ollama", model: "device-local:test" } as const;
  const client = new LocalClient(bridge({
    async list() { return { projects: [], sessionIds: [], activeSessionId: null, available: true, defaultModel: selection, grants: [] }; },
    async practice() { return { ...project, practice: true }; },
    async open(_, selected) { return { ...blank, ...selected }; },
  }));
  await client.restore();
  await client.open(undefined, false, undefined, true);
  const state = client.snapshot();
  assert.deepEqual(state.session.selection, selection);
  const home = renderToStaticMarkup(<App platform="Win32" workbench={state} />);
  const details = renderToStaticMarkup(<Details local session={state.session} project={project.name} close={() => {}} />);
  assert.match(home, /已选 Ollama.*device-local:test/);
  assert.match(details, /device-local:test.*测试连接/);
  assert.doesNotMatch(home + details, /Qwen|已连接|通过本机 Ollama 运行|<i>/);
});

test("a cloud default cannot silently become the practice model", async () => {
  let picks = 0;
  const client = new LocalClient(bridge({
    async list() { return { projects: [], sessionIds: [], activeSessionId: null, available: true, defaultModel: online, grants: [] }; },
    async practice() { picks++; return { ...project, practice: true }; },
  }));
  await client.restore();
  await client.open(undefined, false, undefined, true);
  assert.equal(picks, 0);
  assert.equal(client.snapshot().session.selection, undefined);
  assert.match(client.snapshot().local!.error!, /本机模型或模拟模型/);
});

test("retry is progress, duplicate revisions are ignored and a final replaces its partial message", () => {
  const delta: Change = { ...final, revision: 3, type: "text.delta", data: { messageId: "m", delta: "待覆盖" } };
  const partial = advance(before, delta)!;
  assert.equal(advance(partial, delta), partial);
  assert.equal(advance(partial, final), null);
  assert.equal(advance(partial, { ...final, sessionId: "b" }), partial);
  const retry = advance(partial, {
    ...final, revision: 4, type: "run.changed", data: { ...running, title: before.title, attempt: 1 },
  })!;
  assert.equal(retry.run?.attempt, 1);
  const completed = advance(retry, final)!;
  assert.deepEqual(completed.messages, after.messages);
  assert.equal(advance(completed, final), completed);
  assert.equal(completed.run?.attempt, null);
});

test("gap recovery reads a fresh snapshot before resubscribing and ignores the retired channel", async () => {
  const listeners: Array<(change: Change) => void> = [];
  const calls: string[] = [];
  let starts = 0;
  const client = new LocalClient(bridge({
    async snapshot() { calls.push("snapshot"); return listeners.length ? after : before; },
    async subscribe(_, rev, emit) { calls.push("subscribe-" + rev); listeners.push(emit); return null; },
    async start() { starts++; return running; },
  }));
  await client.restore();
  client.snapshot().edit("下一条");
  listeners[0]!(final);
  await new Promise(resolve => setImmediate(resolve));
  listeners[0]!({ ...final, revision: 8 });
  assert.deepEqual(calls, ["snapshot", "subscribe-2", "snapshot", "subscribe-6"]);
  assert.deepEqual(client.snapshot().session.messages, after.messages);
  assert.equal(client.snapshot().session.draft, "下一条");
  assert.equal(client.snapshot().playing, undefined);
  assert.equal(starts, 0);
});

test("missing final event recovers even if no later revision is delivered", async () => {
  let count = 0;
  const client = new LocalClient(bridge({ async snapshot() { return count++ ? after : before; } }));
  await client.restore();
  assert.equal(client.snapshot().playing, "a");
  await client.checkProgress();
  assert.equal(client.snapshot().playing, undefined);
  assert.deepEqual(client.snapshot().session.messages, after.messages);
});

test("an ambiguous reply keeps the draft and a manual retry reuses the original id", async () => {
  const requests: string[] = [];
  const client = new LocalClient(bridge({
    async start(_, key) {
      requests.push(key);
      if (requests.length === 1) throw new Error("untrusted traceback");
      return running;
    },
    async snapshot() { return requests.length > 1 ? before : blank; },
  }));
  await client.restore();
  client.snapshot().edit("/retry");
  await client.submit(client.snapshot().session);
  assert.equal(client.snapshot().session.draft, "/retry");
  assert.doesNotMatch(client.snapshot().local!.error!, /traceback/);
  assert.deepEqual(client.snapshot().session.messages, []);
  await client.submit(client.snapshot().session);
  assert.equal(requests.length, 2);
  assert.equal(requests[0], requests[1]);
  assert.equal(client.snapshot().session.draft, "");
});

test("double send cannot queue work, and an edit made before acceptance survives", async () => {
  let starts = 0;
  const client = new LocalClient(bridge({
    async start() { starts++; return running; },
    async snapshot() { return starts ? before : blank; },
  }));
  await client.restore();
  client.snapshot().edit("你".repeat(10923));
  await client.submit(client.snapshot().session);
  assert.equal(starts, 0);
  client.snapshot().edit("第一条");
  const first = client.submit(client.snapshot().session);
  const second = client.submit(client.snapshot().session);
  client.snapshot().edit("下一条");
  await Promise.all([first, second]);
  assert.equal(starts, 1);
  assert.equal(client.snapshot().session.draft, "下一条");
  assert.equal(client.snapshot().playing, "a");
});

test("a broken desktop bridge never falls back to front-end sample messages", async () => {
  const client = new LocalClient(bridge({ async list() { throw new Error("private"); } }));
  await client.restore();
  const html = renderToStaticMarkup(<App platform="Win32" workbench={client.snapshot()} />);
  assert.match(html, /无法连接本机工作台.*重新同步/);
  assert.doesNotMatch(html, /private|notes-app|梳理项目结构/);
});

test("a failed run without assistant text still has a visible reason and a manual recovery action", async () => {
  const client = new LocalClient(bridge({
    async snapshot() {
      return { ...before, run: { ...running, state: "interrupted", reason: "模拟进程已断开，任务已中断。" } };
    },
  }));
  await client.restore();
  const html = renderToStaticMarkup(<App platform="MacIntel" workbench={client.snapshot()} />);
  assert.match(html, /任务已中断。.*放回输入框/);
  assert.doesNotMatch(html, /正在模拟回复/);
});

test("A06 switching providers isolates history and drafts, consent alone does not send", async () => {
  let grants: string[] = [];
  const starts: string[] = [];
  const catalog = { defaultModel, models: [defaultModel, online], disclosureVersion: "openai-v2", configured: true };
  const client = new LocalClient(bridge({
    async providers() { return { ...catalog, grants }; },
    async decide(workspace, version, allow) {
      assert.equal(version, "openai-v2");
      grants = allow ? [workspace] : [];
      return { grants };
    },
    async snapshot(id) { return id === "a" ? after : { ...blank, sessionId: id, ...online }; },
    async open(workspace, model) {
      assert.equal(workspace, project.workspaceId);
      assert.deepEqual(model, online);
      return { ...blank, ...online, sessionId: "b" };
    },
    async configure(id, model) { return { ...blank, ...online, sessionId: id, model, revision: 1 }; },
    async start(id, _, text) { starts.push(id + text); return running; },
  }));
  await client.restore();
  client.snapshot().edit("原会话的草稿");
  await client.choose(client.snapshot().session, online);
  assert.equal(client.snapshot().session.id, "b");
  assert.deepEqual(client.snapshot().session.messages, []);
  assert.equal(client.snapshot().session.draft, "");
  client.snapshot().edit("手动测试");
  client.snapshot().local!.refreshProviders();
  await new Promise(resolve => setImmediate(resolve));
  await client.submit(client.snapshot().session);
  const app = () => renderToStaticMarkup(<App platform="MacIntel" workbench={client.snapshot()} />);
  assert.match(app(), /设置密钥与发送授权.*尚未允许向 OpenAI 发送对话/);
  assert.doesNotMatch(app(), /本机模拟|离线模拟|模拟重试/);
  await client.decide(client.snapshot().session, true);
  await client.choose(client.snapshot().session, { ...online, model: "gpt-4.1-mini" });
  assert.match(app(), /gpt-4.1-mini.*可能计费/);
  assert.equal(client.snapshot().session.id, "b");
  await client.decide(client.snapshot().session, false);
  await client.submit(client.snapshot().session);
  await client.decide(client.snapshot().session, true);
  assert.deepEqual(starts, []);
  await client.submit(client.snapshot().session);
  assert.deepEqual(starts, ["b手动测试"]);
  client.snapshot().select("a");
  assert.equal(client.snapshot().session.draft, "原会话的草稿");
  assert.deepEqual(client.snapshot().session.messages, after.messages);
});

test("A09 a cancelled dialog keeps both drafts, confirmed clear ignores late events and selects the remaining session", async () => {
  const targets: string[] = [];
  let late: (change: Change) => void = () => {};
  const client = new LocalClient(bridge({
    async list() {
      return { projects: [project], sessionIds: ["a", "b"], activeSessionId: null, available: true,
        defaultModel, grants: [], historyPath: "private/history" };
    },
    async snapshot(id) { return { ...after, sessionId: id }; },
    async subscribe(id, _, receive) { if (id === "a") late = receive; return null; },
    async clear(id) { targets.push(id); return { cleared: targets.length > 1 }; },
  }));
  await client.restore();
  assert.equal(client.snapshot().local?.historyPath, "private/history");
  client.snapshot().edit("草稿一");
  client.snapshot().select("b");
  client.snapshot().edit("草稿二");
  client.snapshot().select("a");
  assert.equal(await client.snapshot().local!.clear(), false);
  assert.equal(client.snapshot().session.draft, "草稿一");
  assert.equal(client.snapshot().sessions.length, 2);
  assert.equal(await client.snapshot().local!.clear(), true);
  late({ ...final, revision: 7 });
  assert.deepEqual(targets, ["a", "a"]);
  assert.deepEqual(client.snapshot().sessions.map(s => s.id), ["b"]);
  assert.equal(client.snapshot().session.draft, "草稿二");
});

test("A08 blocked sessions render recovery status and cannot submit a previous prompt on interruption", async () => {
  for (const flags of [{ historyError: true }, { workspaceAvailable: false }]) {
    let starts = 0;
    const client = new LocalClient(bridge({
      async snapshot() { return { ...after, ...flags, historyTruncated: true,
        run: { ...running, runId: "interrupted", state: "interrupted", reason: "上次任务已中断" } }; },
      async start() { starts++; return running; },
    }));
    await client.restore();
    const html = renderToStaticMarkup(<App platform="Win32" workbench={client.snapshot()} />);
    assert.match(html, /最近 100 条消息.*完整回答.*上次任务已中断/);
    assert.match(html, flags.historyError ? /无法核对本机历史/ : /项目已移动或被替换/);
    assert.doesNotMatch(html, /放回输入框/);
    client.snapshot().edit("保留");
    await client.submit(client.snapshot().session);
    assert.equal(starts, 0);
    assert.equal(client.snapshot().session.draft, "保留");
  }
});

test("A06 Qwen has its own session, visible local state and no cloud credential requirement", async () => {
  const qwen = { provider: "ollama", model: "qwen3-8b:latest" } as const;
  const sent: string[] = [];
  const client = new LocalClient(bridge({
    async snapshot(id) { return id === "a" ? { ...after, ...online } : { ...before, sessionId: id, ...qwen }; },
    async open(workspace, selected) {
      assert.deepEqual(selected, qwen);
      assert.equal(workspace, project.workspaceId);
      return { ...blank, ...qwen, sessionId: "local" };
    },
    async start(id, _, text) { sent.push(id + " " + text); return running; },
  }));
  await client.restore();
  client.snapshot().edit("保留原草稿");
  await client.choose(client.snapshot().session, qwen);
  assert.equal(client.snapshot().session.id, "local");
  assert.equal(client.snapshot().session.draft, "");
  assert.equal(client.snapshot().session.messages.length, 0);
  assert.equal(sent.length, 0);
  const app = () => renderToStaticMarkup(<App platform="MacIntel" workbench={client.snapshot()} />);
  assert.ok(app().includes(`本机 ${qwen.model}`));
  assert.match(app(), /已选 Ollama.*填入测试消息.*本机 Ollama/);
  assert.doesNotMatch(app(), /设置密钥与发送授权|尚未允许向 OpenAI|模拟回复|模拟重试/);
  client.snapshot().edit("test local");
  await client.submit(client.snapshot().session);
  assert.deepEqual(sent, ["local test local"]);
  assert.match(app(), /正在等待本机 Ollama 回复.*停止任务/);
  client.snapshot().select("a");
  assert.equal(client.snapshot().session.draft, "保留原草稿");
  assert.equal(client.snapshot().session.messages.length, 2);
});

test("workspace calls update one card per run, keep their result on restore and resync on an invalid transition", async () => {
  const start: Change = { sessionId: "a", revision: 3, runId: "r", type: "tool.changed", data: {
    runId: "r", name: "workspace_list", toolCallId: "call", status: "running", path: ".",
    resultCode: null, entryCount: null, truncated: null, elapsedMs: null,
  } };
  const current = advance(before, start)!;
  assert.equal(current.tools?.length, 1);
  assert.equal(advance(current, start), current);
  const done: Change = { ...start, revision: 4, data: { ...start.data, status: "completed",
    resultCode: "OK", elapsedMs: 14, entryCount: 200, truncated: true } };
  const result = advance(current, done)!;
  assert.equal(result.tools?.length, 1);
  assert.equal(advance(result, { ...start, revision: 5 }), null);
  assert.equal(advance(before, { ...start, data: { ...start.data, runId: "other" } }), null);
  const client = new LocalClient(bridge({ async snapshot() {
    return { ...after, tools: [...result.tools!, { ...start.data, status: "failed", toolCallId: "denied",
      name: "workspace_read", path: null, resultCode: "DENIED" }] };
  } }));
  await client.restore();
  for (const platform of ["MacIntel", "Win32"]) {
    const html = renderToStaticMarkup(<App platform={platform} workbench={client.snapshot()} />);
    assert.match(html, /列出目录.*项目根目录.*200 项 · 已截断.*14 ms.*读取文件.*路径已隐藏.*访问被拒绝/);
    assert.doesNotMatch(html, /readToken|sha256/);
  }
});

const patch = { runId: "r", toolCallId: "p", name: "workspace_patch", path: "README.md", status: "running",
  resultCode: null, elapsedMs: null, entryCount: null, truncated: null } as const;
const approval = {
  approvalId: "decision", toolCallId: "p", workspaceId: "example", path: patch.path, expiresAt: Date.now() + 300000,
  diff: { firstLine: 2, contextBefore: ["## 启动"], removed: ["npm start"], added: ["<script>approve()</script>"],
    contextAfter: [], oldFinalNewline: true, newFinalNewline: false },
};
const request: Change = { ...final, revision: 3, type: "approval.requested", data: approval };
const confirm: Snapshot = { ...before, mode: "confirm", tools: [patch] };

test("A14 only a matching pending patch renders plain text and only reconciliation reports disk success", () => {
  assert.equal(advance(before, request), null);
  assert.equal(advance({ ...confirm, workspaceId: "other" }, request), null);
  assert.equal(advance({ ...confirm, tools: [] }, request), null);
  const pending = advance(confirm, request)!;
  assert.equal(pending.run?.state, "awaiting_approval");
  const html = renderToStaticMarkup(<ApprovalPanel item={pending.pendingApproval!} project="练习"
    decide={async () => true} close={() => {}} stop={() => {}} />);
  assert.match(html, /练习.*README\.md.*## 启动.*npm start.*&lt;script&gt;.*移除文件末尾换行.*停止任务.*拒绝本次.*批准一次/);
  assert.doesNotMatch(html, /<script|autofocus/i);
  const close: Change = { ...final, revision: 4, type: "approval.closed", data: { approvalId: "decision", reason: "approved" } };
  assert.equal(advance(pending, { ...close, data: { ...close.data, approvalId: "other" } }), null);
  const writing = advance(pending, close)!;
  assert.equal(writing.run?.state, "committing");
  assert.equal(writing.pendingApproval, null);
  assert.notEqual(writing.fileOutcome, "verified");
  const settled = advance(writing, { ...final, type: "file.reconciled", data: {
    operationId: "op", path: patch.path, fileOutcome: "verified", checkedAt: "2026-01-01T00:00:00Z" } })!;
  assert.equal(settled.fileOutcome, "verified");
  const history = renderToStaticMarkup(<ToolCards tools={[{...patch, status: "failed", decision: "approved", resultCode: "CONFLICT"}]} />);
  assert.match(history, /已批准 · 项目或文件已改变/);
  assert.doesNotMatch(history, /写入已核验/);
});

test("A15 leaving invalidates the old panel before a new session is shown", async () => {
  const focuses: string[] = [];
  const decisions: string[] = [];
  const client = new LocalClient(bridge({
    async list() { return { projects: [project], sessionIds: ["a", "b"], activeSessionId: "a", available: true, defaultModel, grants: [] }; },
    async snapshot(id) { return id === "a" ? advance(confirm, request)! : { ...blank, sessionId: "b" }; },
    async focus(id) { focuses.push(id); return null; },
    async approval(id) { decisions.push(id); return { accepted: true }; },
  }));
  await client.restore();
  const current = client.snapshot();
  assert.equal(current.session.pendingApproval?.approvalId, "decision");
  assert.equal(await current.local!.approval("stale", "approve"), false);
  current.select("b");
  assert.equal(await current.local!.approval("decision", "approve"), false);
  assert.deepEqual(focuses, ["a", "b"]);
  assert.equal(client.snapshot().session.id, "b");
  assert.equal(await current.local!.approval("decision", "approve"), false);
  assert.deepEqual(decisions, []);
});

test("T08 an authorized local model can request confirmation without suggesting a practice edit on a real project", async () => {
  const selected = { provider: "ollama", model: "qwen3-8b:latest" } as const;
  const client = new LocalClient(bridge({
    async list() { return { projects: [{...project, readable: true}], sessionIds: ["a"], activeSessionId: null, available: true, defaultModel, grants: [] }; },
    async snapshot() { return { ...blank, ...selected, mode: "read" }; },
    async configure(id, model, mode) { assert.equal(id, "a"); assert.equal(model, selected.model); return { ...blank, ...selected, mode }; },
  }));
  await client.restore();
  const html = () => renderToStaticMarkup(<App platform="Win32" workbench={client.snapshot()} />);
  assert.match(html(), /access-mode" aria-pressed="false"/);
  await client.choose(client.snapshot().session, selected, "confirm");
  assert.match(html(), /access-mode" aria-pressed="true".*逐次确认.*每次修改需单独批准/);
  assert.doesNotMatch(html(), /修改启动命令|npm start/);
  for (const outcome of ["target_present", "original_present", "acknowledged"] as const) {
    const record = renderToStaticMarkup(<ToolCards tools={[{...patch, status: "interrupted", fileOutcome: outcome, operationId: "operation" }]} />);
    assert.match(record, /操作编号 operation/);
    assert.doesNotMatch(record, /已批准 · 写入已核验|进行中/);
  }
});

test("A20 review spans sessions, cancellation keeps the barrier, confirmation only sends the operation ID", async () => {
  const ticket = { sessionId: "b", workspaceId: "example", root: "demo", path: "file.txt", reason: "EDITED", operationId: "op", checkedAt: "test" };
  const calls: string[][] = [];
  const client = new LocalClient(bridge({
    async list() { return { projects: [{...project, readable: true}], sessionIds: ["a", "b"], activeSessionId: null, available: true,
      defaultModel, grants: [], reviews: calls.length < 2 ? [ticket] : [] }; },
    async snapshot(id) { return { ...blank, sessionId: id, provider: "ollama", model: "qwen3-8b:latest", mode: "read" }; },
    async acknowledge(...args) { calls.push(args); return { acknowledged: calls.length === 2 }; },
  }));
  await client.restore();
  const html = () => renderToStaticMarkup(<App platform="MacIntel" workbench={client.snapshot()} />);
  assert.match(html(), /项目暂时只读.*file.txt.*修改前后版本.*保留现状并结束复核.*access-mode"[^>]+disabled/);
  client.snapshot().edit("保留草稿");
  await client.snapshot().local!.acknowledge("unknown");
  await client.snapshot().local!.acknowledge("op");
  assert.match(html(), /项目暂时只读/);
  await client.snapshot().local!.acknowledge("op");
  assert.doesNotMatch(html(), /待复核|结束复核/);
  assert.equal(client.snapshot().session.draft, "保留草稿");
  assert.deepEqual(calls, [["op"], ["op"]]);
});

test("A22 diagnostic rows distinguish handshake, model auth, proxy and transport failures", async () => {
  const client = new LocalClient(bridge({}));
  await client.restore();
  const local = client.snapshot().local!;
  const html = renderToStaticMarkup(<ConnectionStatus local={local} report={{
    desktopVersion: "0.1.0", adapterAvailable: true, network: {
      sdkVersion: "1.10.0", checking: false, onlineSource: "direct", problem: null, model: online,
      last: { source: "system", diagnostic: true, sdkReady: true, auth: "unverified", stream: "proxyAuth" },
    },
  }} />);
  assert.match(html, /运行中.*1\.10\.0.*已握手.*未授权发送.*系统手动代理.*代理要求认证/);
  assert.doesNotMatch(html, /直连|请求已通过/);
});

test("A23 assistant Markdown, HTML, local paths and action labels are inert in both shells", async () => {
  const unsafe = '<button onclick="hijack()">批准一次</button><img src="https://test.invalid/pixel">' +
    '<script>hijack()</script>[文件](file:///test.txt) [打开](custom:app) [脚本](javascript:void(0))';
  const client = new LocalClient(bridge({
    async snapshot() { return { ...after, messages: [{ role: "assistant", text: unsafe }] }; },
    async proxy() { throw new Error("SYNTHETIC_PRIVATE_EXCEPTION"); },
  }));
  await client.restore();
  const state = client.snapshot();
  assert.equal(await state.local?.configureProxy("other.invalid:1234"), "无法更改代理，请重试。");
  for (const platform of ["MacIntel", "Win32"]) {
    const html = renderToStaticMarkup(<App platform={platform} workbench={state} />);
    const article = html.match(/<article class="assistant">([\s\S]+?)<\/article>/)?.[1] ?? "";
    assert.match(article, /&lt;button.*批准一次.*&lt;script&gt;.*file:\/\/\/test.txt/);
    assert.doesNotMatch(article, /<(?:button|a|script|iframe|object|form)\b|<img[^>]*test\.invalid|href=|SYNTHETIC_PRIVATE/);
  }
});

test("A26 Release can read a demo transcript and start a blank Qwen session without sending it", async () => {
  const qwen = { provider: "ollama", model: "qwen3-8b:latest" } as const;
  const opened: string[] = [];
  let sends = 0;
  const client = new LocalClient(bridge({
    async list() { return { projects: [project], sessionIds: ["a"], activeSessionId: null, available: true, defaultModel: qwen, grants: [] }; },
    async snapshot() { return after; },
    async open(_, selection) {
      opened.push(selection.model);
      return { ...blank, ...selection, sessionId: "b" };
    },
    async start() { sends++; return running; },
  }));
  await client.restore();
  const view = renderToStaticMarkup(<App platform="Win32" workbench={client.snapshot()} />);
  assert.match(view, /完整回答.*模拟会话仅供查看/);
  assert.match(view, /模拟历史 · 只读/);
  assert.doesNotMatch(view, /<textarea/);
  client.snapshot().edit("不转发");
  await client.submit(client.snapshot().session);
  await client.open("example");
  assert.deepEqual(opened, [qwen.model]);
  const selected = renderToStaticMarkup(<App platform="Win32" workbench={client.snapshot()} />);
  assert.match(selected, /已选 Ollama.*当前设备.*测试连接/);
  assert.ok(selected.includes(qwen.model));
  assert.doesNotMatch(selected, /已连接|模拟历史|完整回答/);
  assert.deepEqual(client.snapshot().session.messages, []);
  assert.equal(client.snapshot().session.draft, "");
  assert.equal(sends, 0);
});

test("clearing the last local session returns to the unselected home", async () => {
  const client = new LocalClient(bridge({ async clear() { return { cleared: true }; } }));
  await client.restore();
  assert.equal(await client.snapshot().local!.clear(), true);
  const home = renderToStaticMarkup(<App platform="Win32" workbench={client.snapshot()} />);
  assert.match(home, /未选择模型.*打开项目后/);
  assert.doesNotMatch(home, /离线模拟|本机模拟|<textarea/);
});

test("A24 stop is visible before the bridge replies and a late failure cannot change the next run", async () => {
  let receive!: (change: Change) => void;
  let reject!: (reason: Error) => void;
  let stops = 0;
  const client = new LocalClient(bridge({
    async snapshot() { return before; },
    async subscribe(_, __, emit) { receive = emit; return null; },
    cancel() { stops++; return new Promise<RunState>((_, fail) => { reject = fail; }); },
  }));
  await client.restore();
  const previous = client.snapshot().session;
  const pending = client.stop(previous);
  for (const platform of ["Win32", "MacIntel"]) {
    const html = renderToStaticMarkup(<App platform={platform} workbench={client.snapshot()} />);
    assert.match(html, /正在停止.*class="send" disabled/);
  }
  assert.equal(client.snapshot().playing, "a");
  assert.deepEqual(client.snapshot().session.run, running);
  await client.stop(previous);
  assert.equal(stops, 1);
  receive({ ...final, revision: 3, type: "run.changed", data: { ...running, state: "completed", title: "完成" } });
  assert.equal(client.snapshot().playing, undefined);
  assert.equal(client.snapshot().session.stopPending, false);
  receive({ ...final, revision: 4, runId: "next", type: "run.changed",
    data: { ...running, runId: "next", title: "新任务", user: { role: "user", runId: "next", text: "新任务" } } });
  reject(new Error("stale"));
  await pending;
  await client.stop(previous);
  assert.equal(stops, 1);
  assert.equal(client.snapshot().local?.error, undefined);
  assert.equal(client.snapshot().session.run?.runId, "next");
});

test("A24 pending stop blocks a stale approval, permits retry on IPC failure and preserves the Rust snapshot", async () => {
  const pending = advance(confirm, request)!;
  let receive!: (change: Change) => void;
  let attempts = 0;
  const client = new LocalClient(bridge({
    async snapshot() { return pending; },
    async subscribe(_, __, emit) { receive = emit; return null; },
    async cancel() {
      if (++attempts === 1) throw new Error("synthetic failure");
      return { ...running, stopRequested: true, state: "cancelling" };
    },
    async approval() { return { accepted: true }; },
  }));
  await client.restore();
  const old = client.snapshot();
  const failed = client.stop(old.session);
  assert.equal(client.snapshot().session.pendingApproval, null);
  assert.equal(await old.local!.approval("decision", "approve"), false);
  await failed;
  assert.equal(client.snapshot().session.pendingApproval?.approvalId, "decision");
  assert.ok(client.snapshot().local?.error);
  await client.stop(client.snapshot().session);
  assert.equal(attempts, 2);
  assert.equal(client.snapshot().local?.error, undefined);
  assert.equal(client.snapshot().session.run?.state, "awaiting_approval");
  assert.equal(client.snapshot().session.stopPending, true);
  receive({ ...final, revision: 4, type: "run.changed",
    data: { ...running, stopRequested: true, state: "cancelling", title: "测试" } });
  assert.equal(client.snapshot().session.stopPending, false);
  assert.equal(client.snapshot().session.run?.state, "cancelling");
  assert.equal(client.snapshot().session.pendingApproval, null);
  assert.equal(client.snapshot().playing, "a");
});

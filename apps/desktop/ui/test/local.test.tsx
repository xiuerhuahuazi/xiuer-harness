import assert from "node:assert/strict";
import { test } from "node:test";
import { renderToStaticMarkup } from "react-dom/server";
import { App } from "../src/App";
import { advance, LocalClient, type Change, type Snapshot, type nativeBridge } from "../src/local";
import type { RunState } from "../src/workbench";

const project = { workspaceId: "example", name: "示例", displayPath: "临时目录/示例", mode: "read" as const };
const running: RunState = { runId: "r", state: "running", reason: null, attempt: null, stopRequested: false };
const before: Snapshot = {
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
    async list() { return { projects: [project], sessionIds: ["a"], activeSessionId: null, available: true }; },
    async pick() { return null; },
    async open() { return blank; },
    async snapshot() { return blank; },
    async subscribe() { return null; },
    async start() { throw new Error("unexpected submission"); },
    async cancel() { throw new Error("unexpected cancellation"); },
    ...overrides,
  };
}

test("native entry is empty until Rust returns a workspace and cancellation preserves current state", async () => {
  const empty = new LocalClient(bridge({ async list() { return { projects: [], sessionIds: [], activeSessionId: null, available: true }; } }));
  await empty.restore();
  const html = renderToStaticMarkup(<App platform="MacIntel" workbench={empty.snapshot()} />);
  assert.match(html, /打开文件夹.*最近项目.*设置.*本机模拟.*使用临时项目/);
  assert.doesNotMatch(html, /示例项目|<textarea|notes-app/);
  const client = new LocalClient(bridge({}));
  await client.restore();
  client.snapshot().edit("保留草稿");
  await client.open();
  assert.equal(client.snapshot().session.draft, "保留草稿");
  assert.equal(client.snapshot().sessions.length, 1);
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

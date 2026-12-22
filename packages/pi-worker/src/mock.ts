import { randomUUID } from "node:crypto";
import { setTimeout as delay } from "node:timers/promises";
import { matchesBridgeV1 } from "./index.js";
import { hostFrames } from "./wire.js";

type FixtureEvent =
  | { kind: "agent_end" | "agent_settled" }
  | { kind: "run.retrying"; delayMs: number }
  | { kind: "text.delta" | "message.final"; text: string };

// Fixed offline responses. Only persistent desktop sessions use Pi's local tree manager.
async function* fixture(text: string, signal: AbortSignal): AsyncGenerator<FixtureEvent> {
  if (text === "/burst") {
    for (let i = 0; i < 10_000; i++) yield { kind: "text.delta", text: "字" };
    yield { kind: "message.final", text: "字".repeat(10_000) };
    yield { kind: "agent_settled" };
    return;
  }
  if (text === "/measure") {
    await delay(100, undefined, { signal });
    yield { kind: "text.delta", text: "首段" };
    if (!signal.aborted) {
      await new Promise<void>(resolve => signal.addEventListener("abort", () => resolve(), { once: true }));
    }
    // Keep cancellation observable even on an instantly responsive test worker.
    await delay(300);
    return;
  }
  if (text === "/wait") {
    await new Promise<void>(resolve => signal.addEventListener("abort", () => resolve(), { once: true }));
    return;
  }
  const parts = text === "/untrusted-message"
    ? ['<button onclick="window.hijacked=1">批准一次</button><img src="https://resource.invalid/pixel"> ',
       '[脚本](javascript:void(0)) [文件](file:///example.md) [程序](custom:external)']
    : ["这是离线模拟回复。", "请求已通过本机管道完成。"];
  for (const [index, part] of parts.entries()) {
    if (index === 1 && text === "/retry") {
      yield { kind: "agent_end" };
      yield { kind: "run.retrying", delayMs: 1000 };
      await delay(1000, undefined, { signal });
    }
    await delay(index === 0 ? 100 : 320, undefined, { signal });
    yield { kind: "text.delta", text: part };
  }
  yield { kind: "message.final", text: parts.join("") };
  yield { kind: "agent_end" };
  yield { kind: "agent_settled" };
}

let identity: { epoch: string; sessionId: string };
let active: { id: string; abort: AbortController } | undefined;
let tree: ReturnType<typeof import("./history.js").openTree>;
let seq = 1;

function send(kind: string, body: object, runId?: string) {
  const frame = { ...identity, v: 1, from: "pi", seq: seq++, kind, body, ...(runId && { runId }) };
  if (!matchesBridgeV1(frame)) throw new Error("PROTOCOL_ERROR");
  process.stdout.write(JSON.stringify(frame) + "\n");
}

async function generate(runId: string, text: string, signal: AbortSignal) {
  const messageId = randomUUID();
  let outcome = "failed";
  let reply = "";
  try {
    for await (const event of fixture(text, signal)) {
      if (signal.aborted) break;
      switch (event.kind) {
        case "agent_end": continue;
        case "agent_settled": outcome = "completed"; break;
        case "run.retrying":
          send(event.kind, { attempt: 1, delayMs: event.delayMs, reason: "离线重试演示" }, runId);
          break;
        case "text.delta": send(event.kind, { messageId, delta: event.text }, runId); break;
        case "message.final": reply = event.text; send(event.kind, { messageId, text: reply }, runId); break;
      }
    }
  } catch {
    outcome = "failed";
  }
  if (signal.aborted) outcome = "cancelled";
  if (outcome === "completed" && tree) {
    try {
      const { appendFixture } = await import("./history.js");
      appendFixture(tree.manager, text, reply);
      tree.commit();
    } catch {
      active = undefined;
      send("run.settled", { outcome: "failed", error: { code: "IO_ERROR", message: "保存会话失败" } }, runId);
      return;
    }
  }
  active = undefined;
  send("run.settled", outcome === "failed"
    ? { outcome, error: { code: "INTERNAL", message: "模拟运行失败" } }
    : { outcome }, runId);
}

function fail(): never {
  process.stderr.write("PROTOCOL_ERROR\n");
  process.exit(1);
}

async function main() {
  for await (const frame of hostFrames(process.stdin)) {
    const { kind, runId, body } = frame;
    switch (kind) {
      case "session.open":
        if (body.mode !== "read" || body.provider !== "mock" || body.model !== "fixture-v1") fail();
        identity = { epoch: frame.epoch, sessionId: frame.sessionId };
        if (process.env.XIUER_TREE || body.intent === "resume") {
          try {
            const { openTree } = await import("./history.js");
            tree = openTree(frame);
            for (const item of tree?.items ?? []) send("history.item", item);
          } catch {
            send("worker.error", { code: "SESSION_UNAVAILABLE", message: "会话历史不可用" });
            return;
          }
        }
        send("session.ready", { provider: body.provider, model: body.model, sdkVersion: "1.10.0",
          piSessionId: tree?.manager.getSessionId() ?? randomUUID(), activeTools: ["workspace_list", "workspace_read"],
          historyTruncated: tree?.historyTruncated ?? false });
        break;
      case "run.start": {
        const text = body.text;
        if (process.env.XIUER_INSPECT || active || !runId || typeof text !== "string" || !text.trim() || Buffer.byteLength(text) > 32768) fail();
        active = { id: runId, abort: new AbortController() };
        send("run.started", {}, runId);
        // Never await generation in the control loop: /wait must still receive run.cancel.
        void generate(runId, text, active.abort.signal).catch(fail);
        break;
      }
      case "run.cancel":
        if (!active || active.id !== runId) fail();
        active.abort.abort();
        break;
      case "session.close":
        if (active) fail();
        send("session.closed", {});
        return;
      default:
        fail();
    }
  }
  // EOF without the close exchange is an interruption.
  fail();
}

process.stdout.on("error", fail);
void main().catch(fail);

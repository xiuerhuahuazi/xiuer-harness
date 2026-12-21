import { randomUUID } from "node:crypto";
import { setTimeout as delay } from "node:timers/promises";
import { matchesBridgeV1 } from "./index.js";
import { hostFrames } from "./wire.js";

type FixtureEvent =
  | { kind: "agent_end" | "agent_settled" }
  | { kind: "run.retrying"; delayMs: number }
  | { kind: "text.delta" | "message.final"; text: string };

// Fixed, offline fixtures only. No SDK initialization, credentials or workspace access.
async function* fixture(text: string, signal: AbortSignal): AsyncGenerator<FixtureEvent> {
  if (text === "/wait") {
    await new Promise<void>(resolve => signal.addEventListener("abort", () => resolve(), { once: true }));
    return;
  }
  const parts = ["这是离线模拟回复。", "请求已通过本机管道完成。"];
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
let seq = 1;

function send(kind: string, body: object, runId?: string) {
  const frame = { ...identity, v: 1, from: "pi", seq: seq++, kind, body, ...(runId && { runId }) };
  if (!matchesBridgeV1(frame)) throw new Error("PROTOCOL_ERROR");
  process.stdout.write(JSON.stringify(frame) + "\n");
}

async function generate(runId: string, text: string, signal: AbortSignal) {
  const messageId = randomUUID();
  let outcome = "failed";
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
        case "message.final": send(event.kind, { messageId, text: event.text }, runId); break;
      }
    }
  } catch {
    outcome = "failed";
  }
  if (signal.aborted) outcome = "cancelled";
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
        if (body.intent !== "new" || body.mode !== "read" || body.provider !== "mock" || body.model !== "fixture-v1") fail();
        identity = { epoch: frame.epoch, sessionId: frame.sessionId };
        send("session.ready", { provider: body.provider, model: body.model, sdkVersion: "1.10.0",
          piSessionId: randomUUID(), activeTools: ["workspace_list", "workspace_read"], historyTruncated: false });
        break;
      case "run.start": {
        const text = body.text;
        if (active || !runId || typeof text !== "string" || !text.trim() || Buffer.byteLength(text) > 32768) fail();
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

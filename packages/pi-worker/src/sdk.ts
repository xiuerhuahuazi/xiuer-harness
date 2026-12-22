import { randomUUID } from "node:crypto";
import { isAbsolute } from "node:path";
import { matchesBridgeV1 } from "./index.js";
import type { Edit, ToolReply } from "./provider.js";
import { hostFrames } from "./wire.js";

// Remove the one-use launch variable before the SDK or any provider module loads.
const key = process.env.XIUER_PROVIDER_KEY;
delete process.env.XIUER_PROVIDER_KEY;
const proxy = process.env.XIUER_HTTPS_PROXY;
delete process.env.XIUER_HTTPS_PROXY;
const cwd = process.env.XIUER_WORKSPACE;
const agentDir = process.env.PI_CODING_AGENT_DIR;
const inspect = process.env.XIUER_INSPECT === "1";
const diagnostic = process.env.XIUER_DIAGNOSTIC === "1";
delete process.env.XIUER_DIAGNOSTIC;
let tree: ReturnType<typeof import("./history.js").openTree>;
let identity: { epoch: string; sessionId: string };
let session: Awaited<ReturnType<typeof import("./provider.js").openProvider>>;
let active: { id: string; abort: AbortController } | undefined;
const reads = new Map<string, string>();
const pending = new Map<string, { name: string; path: string; resolve: (value: ToolReply) => void; reject: (error: Error) => void }>();
let drained: (() => void) | undefined;
let seq = 1;

function fail(): never {
  process.exit(1);
}

function send(kind: string, body: object, runId?: string) {
  const frame = { ...identity, v: 1, from: "pi", seq: seq++, kind, body, ...(runId && { runId }) };
  if (!matchesBridgeV1(frame)) fail();
  process.stdout.write(JSON.stringify(frame) + "\n");
}

function requestTool(name: string, path: string, edit?: Edit): Promise<ToolReply> {
  if (!active || active.abort.signal.aborted) throw new Error("CANCELLED");
  const toolCallId = randomUUID();
  const runId = active.id;
  return new Promise((resolve, reject) => {
    pending.set(toolCallId, { name, path, resolve, reject });
    const args = edit ? { path, ...edit, readToken: reads.get(path) ?? "unread" } : { path };
    send("tool.request", { toolCallId, name, args }, runId);
  });
}

async function main() {
  if (!cwd || !isAbsolute(cwd) || !agentDir || !isAbsolute(agentDir)) fail();
  for await (const frame of hostFrames(process.stdin)) {
    const { kind, runId, body } = frame;
    switch (kind) {
      case "session.open": {
        if ((body.mode !== "read" && body.mode !== "confirm")
          || typeof body.provider !== "string" || typeof body.model !== "string") fail();
        identity = { epoch: frame.epoch, sessionId: frame.sessionId };
        const { openProvider, ProviderFailure } = await import("./provider.js");
        try {
          const { openTree } = await import("./history.js");
          tree = openTree(frame);
          if (diagnostic && (tree || inspect || body.mode !== "read")) fail();
          session = await openProvider({ cwd, agentDir, provider: body.provider, model: body.model, key, proxy, requestTool, confirm: body.mode === "confirm",
            manager: tree?.manager, inspect, diagnostic });
          for (const item of tree?.items ?? []) send("history.item", item);
          send("session.ready", { ...session.ready, historyTruncated: tree?.historyTruncated ?? false });
        } catch (error) {
          const code = error instanceof ProviderFailure ? error.code : "SESSION_UNAVAILABLE";
          send("worker.error", { code, message: "无法启动模型适配器" });
          return;
        }
        break;
      }
      case "run.start": {
        if (inspect || active || !runId || typeof body.text !== "string" || !body.text.trim()
          || Buffer.byteLength(body.text) > 32768) fail();
        reads.clear();
        active = { id: runId, abort: new AbortController() };
        send("run.started", {}, runId);
        void session.run(body.text, active.abort.signal, (kind, body) => send(kind, body, runId))
          .then(async result => {
            // An aborted SDK can settle before the host's cancellation receipts arrive.
            if (pending.size && active?.abort.signal.aborted) {
              await new Promise<void>(resolve => { drained = resolve; });
              drained = undefined;
            }
            if (pending.size) fail();
            active = undefined;
            reads.clear();
            if (result.outcome === "completed" && tree) {
              try { tree.commit(); }
              catch { return send("run.settled", { outcome: "failed", error: { code: "IO_ERROR", message: "保存会话失败" } }, runId); }
            }
            send("run.settled", result, runId);
          }).catch(fail);
        break;
      }
      case "tool.result": {
        const id = body.toolCallId;
        if (!active || runId !== active.id || typeof id !== "string") fail();
        const call = pending.get(id);
        if (!call || call.name !== body.name) fail();
        pending.delete(id);
        if (!pending.size) drained?.();
        if (active.abort.signal.aborted || !body.ok) {
          const code = (body.error as { code: string } | undefined)?.code;
          if (call.name === "workspace_read" || code === "CONFLICT" || code === "STALE_READ") reads.delete(call.path);
          call.reject(new Error(active.abort.signal.aborted ? "CANCELLED" : code));
        } else {
          // The bridge validated this result. Never put the run-bound token into Pi history.
          const { readToken, ...data } = body.result as Record<string, unknown>;
          if (call.name === "workspace_read" && typeof readToken === "string") reads.set(call.path, readToken);
          if (call.name === "workspace_patch") reads.delete(call.path);
          call.resolve({ content: [{ type: "text", text: JSON.stringify(data) }], details: null });
        }
        break;
      }
      case "run.cancel":
        if (!active || active.id !== runId) fail();
        active.abort.abort();
        break;
      case "session.close":
        if (active) fail();
        session.dispose();
        send("session.closed", {});
        return;
    }
  }
  fail();
}

process.stdout.on("error", fail);
void main().catch(fail);

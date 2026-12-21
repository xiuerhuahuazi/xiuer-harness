// Deliberately faulty peer. Only integration tests launch this script.
import { createInterface } from "node:readline";
import { writeFileSync } from "node:fs";

const scenario = process.argv[2];
if (process.argv[3]) writeFileSync(process.argv[3], String(process.pid));
let seq = 0;
const input = createInterface({ input: process.stdin, crlfDelay: Infinity });
for await (const host of input) {
  const { epoch, sessionId, runId, kind, body } = JSON.parse(host);
  const frame = (kind, body = {}) => ({ v: 1, from: "pi", epoch, sessionId, runId, seq: ++seq, kind, body });
  const send = data => process.stdout.write(JSON.stringify(data) + "\n");
  if (kind === "session.open") {
    const ready = frame("session.ready", {
      provider: "mock", model: "fixture-v1", sdkVersion: "1.10.0", piSessionId: "pi",
      activeTools: ["workspace_list", "workspace_read"], historyTruncated: false,
    });
    switch (scenario) {
      case "silent": continue;
      case "version": ready.v = 2; break;
      case "duplicate": process.stdout.write(JSON.stringify(ready).replace('"v":1', '"v":1,"\\u0076":1') + "\n"); continue;
      case "tools": ready.body.activeTools.push("workspace_patch"); break;
      case "sdk": ready.body.sdkVersion = "0.0.1"; break;
      case "session": ready.sessionId = "another"; break;
      case "sequence": ready.seq = 2; break;
      case "direction": ready.from = "rust"; break;
      case "unknown": ready.body.unexpected = 1; break;
      case "oversized": process.stdout.write("大".repeat(700000)); continue;
      case "bad-epoch": ready.epoch = "unknown"; break;
    }
    send(ready);
    if (scenario === "replay") send(ready);
  } else if (kind === "run.start") {
    send(frame("run.started"));
    if (scenario === "crash") {
      send(frame("text.delta", { messageId: "a", delta: "unfinished" }));
      process.stdout.write("", () => process.exit(7));
    }
    if (scenario === "wrong-run") send({ ...frame("run.settled", { outcome: "completed" }), runId: "wrong" });
    if (scenario === "frozen") {
      process.stdin.pause();
      await new Promise(resolve => setTimeout(resolve, 60000));
    }
    if (scenario === "tool") {
      send(frame("tool.request", { toolCallId: "call", name: "workspace_read", args: { path: "README.md" } }));
    }
    if (scenario === "burst-wait") {
      for (let i = 0; i < 500; i++) send(frame("text.delta", { messageId: "burst", delta: "字" }));
    }
    if (scenario === "stream") {
      for (let i = 0; i < 10000; i++) send(frame("text.delta", { messageId: "stream", delta: "字" }));
      send(frame("message.final", { messageId: "stream", text: "字".repeat(10000) }));
      send(frame("run.settled", { outcome: "completed" }));
    }
    if (scenario === "replay") {
      const delta = frame("text.delta", { messageId: "a", delta: "ok" });
      send(delta);
      send(delta);
      send(frame("message.final", { messageId: "a", text: "ok" }));
      send(frame("run.settled", { outcome: "completed" }));
    }
  } else if (kind === "run.cancel") {
    if (scenario === "burst-wait") {
      send(frame("run.settled", { outcome: "cancelled" }));
    } else if (scenario === "late-tool") {
      send(frame("tool.request", { toolCallId: "late", name: "workspace_list", args: { path: "." } }));
    } else {
      send(frame("run.settled", { outcome: "completed" }));
    }
  } else if (kind === "tool.result") {
    const stopping = scenario === "late-tool";
    if (body.ok !== false || body.error.code !== (stopping ? "CANCELLED" : "DENIED")) process.exit(2);
    send(frame("run.settled", { outcome: stopping ? "cancelled" : "completed" }));
  } else if (kind === "session.close") {
    send(frame("session.closed"));
    break;
  }
}

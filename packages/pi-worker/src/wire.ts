import { isHostFrame } from "./index.js";

const limit = 2 * 1024 * 1024;
const utf8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

export type HostFrame = {
  epoch: string;
  seq: number;
  sessionId: string;
  runId?: string;
  kind: "session.open" | "session.close" | "run.start" | "run.cancel" | "tool.result";
  body: Record<string, unknown>;
};

function invalid(): never {
  throw new Error("PROTOCOL_ERROR");
}

// JSON.parse checks the grammar but discards duplicate members. Inspect only key tokens
// in the original input, decoding escapes so that "seq" and "\u0073eq" match.
function checkKeys(text: string) {
  const objects: Set<string>[] = [];
  for (let i = 0; i < text.length; i++) {
    if (text[i] === "{") objects.push(new Set());
    if (text[i] === "}") objects.pop();
    if (text[i] !== '"') continue;
    const start = i++;
    while (text[i] !== '"') {
      if (text[i] === "\\") i++;
      i++;
    }
    let cursor = i + 1;
    while (cursor < text.length && /\s/.test(text[cursor]!)) cursor++;
    if (text[cursor] === ":") {
      const keys = objects.at(-1)!;
      const key: string = JSON.parse(text.slice(start, i + 1));
      if (keys.has(key)) invalid();
      keys.add(key);
    }
  }
}

export async function* hostFrames(input: AsyncIterable<Buffer>): AsyncGenerator<HostFrame> {
  const line = Buffer.alloc(limit + 1);
  let used = 0;
  let next = 1;
  let first: HostFrame | undefined;
  let previous: Buffer | undefined;
  let verified: { run: string; call: unknown; operation: unknown; digest: unknown } | undefined;
  for await (const chunk of input) {
    let from = 0;
    while (from < chunk.length) {
      const end = chunk.indexOf(10, from);
      const until = end < 0 ? chunk.length : end;
      if (used + until - from > line.length) invalid();
      used += chunk.copy(line, used, from, until);
      if (end < 0) break;
      from = end + 1;
      const bytes = line.subarray(0, line[used - 1] === 13 ? used - 1 : used);
      used = 0;
      if (bytes.length > limit) invalid();
      if (previous?.equals(bytes)) continue;
      const text = utf8.decode(bytes);
      const frame: HostFrame = JSON.parse(text);
      checkKeys(text);
      if (!isHostFrame(frame) || frame.seq !== next++) invalid();
      if (!first) {
        if (frame.kind !== "session.open") invalid();
        first = frame;
      } else if (frame.kind === "session.open" || first.epoch !== frame.epoch || first.sessionId !== frame.sessionId) {
        invalid();
      }
      previous = Buffer.from(bytes);
      // A retransmission with a new transport sequence must not settle a tool
      // twice. Keep only the one successful patch receipt for this run.
      if (frame.kind === "run.start") verified = undefined;
      if (frame.kind === "tool.result" && frame.body.name === "workspace_patch" && frame.body.ok) {
        const result = frame.body.result as { operationId: string; sha256: string };
        if (!frame.runId) invalid();
        if (verified) {
          if (frame.runId !== verified.run || frame.body.toolCallId !== verified.call ||
            result.operationId !== verified.operation || result.sha256 !== verified.digest) invalid();
          continue;
        }
        verified = { run: frame.runId, call: frame.body.toolCallId, operation: result.operationId, digest: result.sha256 };
      }
      yield frame;
    }
  }
  if (used !== 0) invalid();
}

import assert from "node:assert/strict";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { test } from "node:test";
import { isHostFrame, matchesBridgeV1 } from "../src/index.js";
import { hostFrames } from "../src/wire.js";

const examples = new URL("../../../contracts/examples/", import.meta.url);
const manifest = JSON.parse(readFileSync(new URL("../package.json", import.meta.url), "utf8"));
const sdk = "@earendil-works/pi-coding-agent";

test("the pinned SDK resolves without creating a session", () => {
  assert.equal(manifest.dependencies[sdk], "1.10.0");
  assert.ok(existsSync(new URL(import.meta.resolve(sdk))));
});

test("the shared examples agree with v1, sender direction and SDK version", () => {
  let valid = 0;
  let invalid = 0;
  for (const file of readdirSync(examples).filter((file) => file.endsWith(".jsonl"))) {
    const accepted = file !== "invalid-frames.jsonl";
    const lines = readFileSync(new URL(file, examples), "utf8").trimEnd().split("\n");
    for (const [line, text] of lines.entries()) {
      const frame = JSON.parse(text);
      const location = `${file} line ${line + 1}`;
      assert.equal(matchesBridgeV1(frame), accepted, location);
      assert.equal(isHostFrame(frame), accepted && frame.from === "rust", location);
      if (!accepted) {
        invalid++;
        continue;
      }
      valid++;
      if (frame.kind === "session.ready") {
        assert.equal(frame.body.sdkVersion, manifest.dependencies[sdk], location);
      }
    }
  }
  assert.deepEqual({ valid, invalid }, { valid: 153, invalid: 22 });
});

const opening = JSON.stringify({
  v: 1, seq: 1, epoch: "e1", sessionId: "s1", from: "rust", kind: "session.open",
  body: { intent: "new", mode: "read", provider: "mock", model: "fixture-v1" },
});
const start = JSON.stringify({
  v: 1, seq: 2, epoch: "e1", sessionId: "s1", runId: "r1", from: "rust",
  kind: "run.start", body: { text: "一\u2028二\n\"带括号{}\"" },
});

async function decode(...chunks: Buffer[]) {
  async function* input() { yield* chunks; }
  const frames = [];
  for await (const frame of hostFrames(input())) frames.push(frame);
  return frames;
}

test("host JSONL accepts fragment boundaries, CRLF and identical retransmission", async () => {
  const buffer = Buffer.from([opening, opening, start, ""].join("\r\n"));
  const offset = buffer.indexOf("一");
  const frames = await decode(buffer.subarray(0, 5), buffer.subarray(5, offset + 1), buffer.subarray(offset + 1));
  assert.deepEqual(frames, [JSON.parse(opening), JSON.parse(start)]);
});

test("bad, incomplete and oversized input terminates the mock control stream", async () => {
  for (const bad of [
    "\ufeff" + opening, opening.replace('"v":1', '"v":1,"\\u0076":1'),
    opening.replace('"intent":', '"intent":"resume","intent":'), start,
    opening + "\n" + start.replace('"seq":2', '"seq":4'),
    opening + "\n" + start.replace('"e1"', '"e2"'),
    opening + "\n" + start.replace('"s1"', '"s2"'),
    opening + "\n" + opening.replace("fixture-v1", "changed"),
  ]) await assert.rejects(decode(Buffer.from(bad + "\n")));
  await assert.rejects(decode(Buffer.from(opening)));
  await assert.rejects(decode(Buffer.from([255, 10])));
  await assert.rejects(decode(Buffer.alloc(2 * 1024 * 1024, 32), Buffer.from("  ")));
});

test("A21 an exact write receipt with another sequence settles once, conflicting receipts fail", async () => {
  const write = { ...JSON.parse(start), seq: 3, kind: "tool.result",
    body: { name: "workspace_patch", toolCallId: "call", ok: true,
      result: { operationId: "operation", sha256: "a".repeat(64), verified: true } } };
  const replay = { ...write, seq: 4 };
  const send = (last: typeof replay) => decode(Buffer.from(
    [opening, start, JSON.stringify(write), JSON.stringify(last), ""].join("\n")));
  assert.equal((await send(replay)).length, 3);
  for (const change of [{ operationId: "other" }, { sha256: "b".repeat(64) }]) {
    await assert.rejects(send({ ...replay, body: { ...write.body, result: { ...write.body.result, ...change } } }));
  }
  await assert.rejects(send({ ...replay, body: { ...write.body, toolCallId: "another" } }));
});

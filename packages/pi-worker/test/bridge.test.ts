import assert from "node:assert/strict";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { test } from "node:test";
import { isHostFrame, matchesBridgeV1 } from "../src/index.js";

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
  assert.deepEqual({ valid, invalid }, { valid: 85, invalid: 12 });
});

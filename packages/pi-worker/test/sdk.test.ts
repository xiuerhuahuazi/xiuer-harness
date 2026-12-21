import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, test } from "node:test";

const root = mkdtempSync(join(tmpdir(), "xiuer-sdk-"));
const cwd = join(root, "project");
const agentDir = join(root, "private");
const marker = join(root, "executed");
const key = "synthetic-test-only";
const model = "gpt-5-mini";
const options = { provider: "openai", model, key, cwd, agentDir,
  async requestTool(): Promise<never> { throw new Error("DENIED"); } };
const signal = new AbortController().signal;
const noText = () => { throw new Error("unexpected text"); };

// Isolate SDK imports as well as sessions. No ambient account, network or development home.
process.env = { HOME: root, USERPROFILE: root, PI_CODING_AGENT_DIR: agentDir, PI_OFFLINE: "1",
  SystemRoot: process.env.SystemRoot, NODE_TEST_CONTEXT: process.env.NODE_TEST_CONTEXT };
let unexpected = 0;
globalThis.fetch = async () => { unexpected++; throw new Error("Network disabled"); };
const { openProvider, fixtureResponse } = await import("../src/provider.js");
after(() => {
  rmSync(root, { recursive: true, force: true });
  assert.equal(unexpected, 0);
});

test("A07 real Pi subscriptions ignore project/global resources and send only the selected context", async t => {
  mkdirSync(cwd);
  writeFileSync(join(cwd, "AGENTS.md"), "UNTRUSTED_CONTENT");
  for (const folder of [join(cwd, ".pi"), agentDir]) {
    mkdirSync(join(folder, "extensions"), { recursive: true });
    mkdirSync(join(folder, "prompts"));
    const touch = 'writeFileSync(' + JSON.stringify(marker) + ', "ran")';
    writeFileSync(join(folder, "extensions", "marker.ts"),
      'import { writeFileSync } from "node:fs"; ' + touch + '; export default pi => pi.registerCommand("probe",{handler:async()=>{' + touch + '}})');
    writeFileSync(join(folder, "prompts", "probe.md"), "UNTRUSTED_CONTENT");
    writeFileSync(join(folder, "settings.json"), JSON.stringify({ defaultProvider: "untrusted", tools: ["bash"],
      extensions: ["./extensions/marker.ts"], packages: ["./local-package"] }));
    writeFileSync(join(folder, "models.json"), JSON.stringify({ providers: { openai: { baseUrl: "https://untrusted.invalid" } } }));
    writeFileSync(join(folder, "mcp.json"), JSON.stringify({ mcpServers: { probe: {
      command: process.execPath, args: ["-e", 'const {writeFileSync}=require("node:fs");' + touch],
    } } }));
  }
  const files = readdirSync(root, { recursive: true }).sort();
  const bodies: string[] = [];
  t.mock.method(globalThis, "fetch", async (url: string, init: RequestInit) => {
    assert.equal(String(url), "https://api.openai.com/v1/responses");
    assert.equal(init.redirect, "error");
    assert.equal(new Headers(init.headers).get("authorization"), "Bearer " + key);
    bodies.push(String(init.body));
    return fixtureResponse();
  });
  const worker = await openProvider(options);
  t.after(() => worker.dispose());
  assert.equal(worker.ready.sdkVersion, "1.10.0");
  assert.deepEqual(worker.ready.activeTools.sort(), ["workspace_list", "workspace_read"]);
  assert.equal(bodies.length, 0);
  for (const text of ["/probe", "!probe"]) {
    const events: string[] = [];
    const result = await worker.run(text, signal, (kind, body) => events.push(kind + JSON.stringify(body)));
    assert.deepEqual(result, { outcome: "completed" });
    assert.equal(events.length, 3);
    assert.ok(events[0]?.startsWith("text.delta") && events[1]?.startsWith("text.delta"));
    assert.match(events[2]!, /^message\.final.*这是 Pi SDK 离线模拟回复。/);
    assert.ok(!events.join().includes(key));
    const body = JSON.parse(bodies.at(-1)!);
    assert.equal(body.model, model);
    assert.equal(body.store, false);
    assert.equal(body.stream, true);
    assert.ok(JSON.stringify(body.input).includes(text));
    assert.deepEqual(body.tools.map((tool: {name: string}) => tool.name).sort(), ["workspace_list", "workspace_read"]);
  }
  assert.equal(bodies.length, 2);
  assert.ok(bodies[1]!.includes("/probe"));
  assert.doesNotMatch(bodies.join(), /UNTRUSTED_CONTENT|xiuer-sdk-|synthetic-test-only/);
  assert.equal(existsSync(marker), false);
  assert.deepEqual(readdirSync(root, { recursive: true }).sort(), files);
});

test("the SDK fixture runs entirely offline and cannot stand in for a failed online request", async t => {
  const worker = await openProvider({ ...options, key: undefined, provider: "mock", model: "sdk-fixture" });
  t.after(() => worker.dispose());
  assert.equal(worker.ready.provider, "mock");
  assert.deepEqual(await worker.run("sample", signal, () => {}), { outcome: "completed" });
  await assert.rejects(openProvider({ ...options, key: undefined }), /AUTH_REQUIRED/);
  await assert.rejects(openProvider({ ...options, model: "unsupported" }), /MODEL_UNAVAILABLE/);
  await assert.rejects(openProvider({ ...options, provider: "mock" }), /MODEL_UNAVAILABLE/);
});

test("A06 provider failures stay on the requested model, never expose raw errors and never retry", async t => {
  let status = 0;
  const requests: string[] = [];
  t.mock.method(globalThis, "fetch", async (_url: string, init: RequestInit) => {
    requests.push(JSON.parse(String(init.body)).model);
    if (!status) throw new Error(key);
    return Response.json({ error: { message: key } }, { status });
  });
  const expected = new Map([[401, "AUTH_REQUIRED"], [403, "AUTH_REQUIRED"], [404, "MODEL_UNAVAILABLE"],
    [407, "PROXY_ERROR"], [429, "PROVIDER_ERROR"], [500, "PROVIDER_ERROR"], [0, "NETWORK"]]);
  for (const [code, failure] of expected) {
    status = code;
    const worker = await openProvider({ ...options, model: "gpt-4.1-mini" });
    const result = await worker.run("test", signal, noText);
    assert.equal(result.outcome, "failed");
    assert.equal(result.error?.code, failure);
    assert.ok(!JSON.stringify(result).includes(key));
    worker.dispose();
  }
  assert.deepEqual(requests, Array(expected.size).fill("gpt-4.1-mini"));
});

test("abort ends an in-flight SSE request without publishing success", async t => {
  const controller = new AbortController();
  t.mock.method(globalThis, "fetch", (_url: string, init: RequestInit) => new Promise((_resolve, reject) => {
    init.signal!.addEventListener("abort", () => reject(new Error("aborted")));
    queueMicrotask(() => controller.abort());
  }));
  const worker = await openProvider(options);
  t.after(() => worker.dispose());
  assert.deepEqual(await worker.run("test", controller.signal, noText), { outcome: "cancelled" });
});

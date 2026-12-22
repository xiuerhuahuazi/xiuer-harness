import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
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
  for (const confirm of [false, true]) {
    const expected = confirm
      ? ["workspace_list", "workspace_patch", "workspace_read"]
      : ["workspace_list", "workspace_read"];
    bodies.length = 0;
    const worker = await openProvider({ ...options, confirm });
    t.after(() => worker.dispose());
    assert.equal(worker.ready.sdkVersion, "1.10.0");
    assert.deepEqual(worker.ready.activeTools.sort(), expected);
    assert.equal(bodies.length, 0);
    for (const text of ["normal", "/probe", "!probe"]) {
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
      assert.deepEqual(body.tools.map((tool: {name: string}) => tool.name).sort(), expected);
    }
    assert.equal(bodies.length, 3);
    assert.ok(bodies[2]!.includes("/probe"));
    assert.doesNotMatch(bodies.join(), /UNTRUSTED_CONTENT|xiuer-sdk-|synthetic-test-only/);
  }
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
    [407, "PROXY_AUTH_REQUIRED"], [429, "PROVIDER_ERROR"], [500, "PROVIDER_ERROR"], [0, "NETWORK"]]);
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

const { openTree, appendFixture } = await import("../src/history.js");

function archive(id: string, provider: string) {
  const sessionId = id.repeat(32);
  const file = join(root, sessionId + ".jsonl");
  const env = { XIUER_TREE: file, XIUER_PI_ID: "a".repeat(32), XIUER_WORKSPACE: cwd, XIUER_WORKSPACE_ID: "project" };
  const frame = { epoch: "e", sessionId, seq: 1, kind: "session.open" as const,
    body: { intent: "new", mode: "read", provider, model } };
  const resume = { ...frame, body: { ...frame.body, intent: "resume", piSessionId: env.XIUER_PI_ID } };
  return { file, env, frame, resume };
}

test("A08 inspect opens Pi history without a credential or fetch, explicit continuation includes each turn once", async t => {
  const { file, frame, env, resume } = archive("b", "openai");
  const bodies: string[] = [];
  t.mock.method(globalThis, "fetch", async (_url: string, init: RequestInit) => {
    bodies.push(String(init.body));
    return fixtureResponse();
  });
  const tree = openTree(frame, env)!;
  const worker = await openProvider({ ...options, manager: tree.manager });
  for (const text of ["first-marker", "second-marker"]) {
    assert.deepEqual(await worker.run(text, signal, () => {}), { outcome: "completed" });
    tree.commit();
  }
  worker.dispose();
  const saved = readFileSync(file, "utf8");
  assert.ok(!saved.includes(key));
  const view = openTree(resume, { ...env, XIUER_INSPECT: "1" })!;
  assert.deepEqual(view.items.map(m => m.role), ["user", "assistant", "user", "assistant"]);
  assert.equal(view.historyTruncated, false);
  const reader = await openProvider({ ...options, key: undefined, inspect: true, manager: view.manager });
  assert.equal(reader.ready.piSessionId, env.XIUER_PI_ID);
  assert.throws(() => view.commit(), /SESSION_UNAVAILABLE/);
  reader.dispose();
  assert.equal(bodies.length, 2);
  assert.equal(readFileSync(file, "utf8"), saved);

  const continued = openTree(resume, env)!;
  const next = await openProvider({ ...options, model: "gpt-4.1-mini", manager: continued.manager });
  t.after(() => next.dispose());
  assert.deepEqual(await next.run("third-marker", signal, () => {}), { outcome: "completed" });
  continued.commit();
  assert.equal(bodies.length, 3);
  assert.equal(JSON.parse(bodies[2]!).model, "gpt-4.1-mini");
  for (const text of ["first-marker", "second-marker", "third-marker"]) {
    assert.equal(bodies[2]!.split(text).length, 2);
  }
  assert.doesNotMatch(bodies[2]!, /UNTRUSTED_CONTENT|xiuer-sdk-|synthetic-test-only|xiuer\.binding/);
  assert.equal(openTree(resume, env)!.items.length, 6);
});

test("A08 project the selected leaf only and cap the view without pruning Pi context", () => {
  const { frame, env, resume } = archive("c", "mock");
  const tree = openTree(frame, env)!;
  const manager = tree.manager;
  appendFixture(manager, "origin", "root reply");
  const branch = manager.getLeafId()!;
  appendFixture(manager, "other branch", "ignored");
  manager.branch(branch);
  appendFixture(manager, "selected", "new reply");
  tree.commit();
  assert.deepEqual(openTree(resume, env)!.items.map(m => m.text), ["origin", "root reply", "selected", "new reply"]);
  for (let i = 0; i < 50; i++) appendFixture(manager, "question " + i, "reply " + i);
  tree.commit();
  const restored = openTree(resume, env)!;
  assert.equal(restored.historyTruncated, true);
  assert.equal(restored.items.length, 100);
  assert.equal(restored.items[0]!.text, "question 0");
  assert.equal(restored.items.at(-1)!.text, "reply 49");
  assert.ok(restored.manager.getEntries().length > restored.manager.getBranch().length);
});

test("A08 reject corrupt, replayed or misbound trees without replacing the archive", () => {
  const { frame, file, env, resume } = archive("d", "mock");
  assert.throws(() => openTree(resume, env));
  const tree = openTree(frame, env)!;
  appendFixture(tree.manager, "test", "ok");
  tree.commit();
  const saved = readFileSync(file, "utf8");
  assert.throws(() => openTree(frame, env));
  assert.throws(() => openTree(resume, { ...env, XIUER_WORKSPACE_ID: "wrong" }));
  assert.throws(() => openTree(resume, { ...env, XIUER_PI_ID: "e".repeat(32) }));
  assert.throws(() => openTree({ ...resume, body: { ...resume.body, provider: "openai" } }, env));
  const last = saved.trimEnd().split("\n").at(-1)!;
  for (const corrupt of [saved.slice(0, -1), saved.slice(0, -last.length - 1), saved + last + "\n",
    saved + JSON.stringify({ ...JSON.parse(last), id: "loop", parentId: "loop" }) + "\n"]) {
    writeFileSync(file, corrupt);
    assert.throws(() => openTree(resume, env));
    assert.throws(() => tree.commit(), /SESSION_UNAVAILABLE/);
    assert.equal(readFileSync(file, "utf8"), corrupt);
  }
});

const localOptions = { ...options, provider: "ollama", model: "qwen3-8b:latest", key: undefined };
const localUrl = "http://127.0.0.1:11434";
const localInfo = { details: { family: "qwen3" }, capabilities: ["completion", "thinking", "tools"] };

function localResponse() {
  const events = ["本地", "回复", ""].map((content, i) => "data: " + JSON.stringify({
    id: "chatcmpl-sample", object: "chat.completion.chunk", model: localOptions.model,
    choices: [{ index: 0, delta: { role: "assistant", content }, finish_reason: i === 2 ? "stop" : null }],
  }) + "\n\n");
  return new Response(events.join("") + "data: [DONE]\n\n", { headers: { "content-type": "text/event-stream" } });
}

test("A06 local Qwen checks the tag first, strips SDK headers and streams only through loopback", async t => {
  const requests: {url: string; init: RequestInit}[] = [];
  t.mock.method(globalThis, "fetch", async (url: string, init: RequestInit) => {
    requests.push({ url, init });
    return url.endsWith("/api/show") ? Response.json(localInfo) : localResponse();
  });
  await assert.rejects(openProvider({ ...localOptions, model: "qwen3-8b:cloud" }), /MODEL_UNAVAILABLE/);
  await assert.rejects(openProvider({ ...localOptions, key }), /CONFIG_ERROR/);
  const worker = await openProvider(localOptions);
  t.after(() => worker.dispose());
  assert.equal(worker.ready.provider, "ollama");
  assert.deepEqual(worker.ready.activeTools.sort(), ["workspace_list", "workspace_read"]);
  assert.equal(requests.length, 0);
  const messages: string[] = [];
  const result = await worker.run("local-only-fixture", signal, (kind, data) => messages.push(kind + JSON.stringify(data)));
  assert.deepEqual(result, { outcome: "completed" });
  assert.deepEqual(requests.map(r => r.url), [localUrl + "/api/show", localUrl + "/v1/chat/completions"]);
  for (const { init } of requests) {
    assert.equal(init.method, "POST");
    assert.equal(init.redirect, "error");
    assert.equal(init.credentials, "omit");
    assert.equal(new Headers(init.headers).has("authorization"), false);
    assert.doesNotMatch(String(init.body), /synthetic-test-only|UNTRUSTED_CONTENT|xiuer-sdk-/);
  }
  assert.deepEqual(JSON.parse(String(requests[0]!.init.body)), { model: localOptions.model });
  const body = JSON.parse(String(requests[1]!.init.body));
  assert.equal(body.model, localOptions.model);
  assert.equal(body.stream, true);
  assert.ok(JSON.stringify(body.messages).includes("local-only-fixture"));
  assert.deepEqual(body.tools.map((t: { function: { name: string } }) => t.function.name).sort(), ["workspace_list", "workspace_read"]);
  assert.equal(messages.filter(m => m.startsWith("text.delta")).length, 2);
  assert.match(messages.at(-1)!, /^message.final.*本地回复/);
});

test("A06 local Qwen never forwards text to a missing, remote or mismatched model, and never falls back", async t => {
  const requests: string[] = [];
  let response: Response | undefined;
  t.mock.method(globalThis, "fetch", async (url: string) => {
    requests.push(url);
    if (!response) throw new Error("untrusted");
    return response;
  });
  const cases = [
    [undefined, "NETWORK"], [new Response(null, { status: 404 }), "MODEL_UNAVAILABLE"],
    [Response.redirect("https://untrusted.invalid"), "CONFIG_ERROR"],
    [Response.json({ ...localInfo, remote_host: "https://untrusted.invalid" }), "CONFIG_ERROR"],
    [Response.json({ ...localInfo, remote_model: "cloud" }), "CONFIG_ERROR"],
    [Response.json({ ...localInfo, capabilities: ["completion"] }), "MODEL_UNAVAILABLE"],
    [Response.json({ ...localInfo, details: { family: "other" } }), "MODEL_UNAVAILABLE"],
  ] as const;
  for (const [reply, code] of cases) {
    response = reply;
    const worker = await openProvider(localOptions);
    const result = await worker.run("not forwarded", signal, noText);
    worker.dispose();
    assert.equal(result.outcome, "failed");
    assert.equal(result.error?.code, code);
    assert.deepEqual(requests.splice(0), [localUrl + "/api/show"]);
  }
});

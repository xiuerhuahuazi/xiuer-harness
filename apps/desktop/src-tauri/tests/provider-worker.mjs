// Test-only entry. The desktop installation always selects sdk.js or mock.js directly.
import assert from "node:assert/strict";
import { fixtureResponse } from "../../../../packages/pi-worker/dist/provider.js";

const expected = process.argv[2] === "1" || process.argv[3] === "switch" ? "synthetic-first" : "synthetic-second";
const scenario = process.argv[3];
assert.equal(process.env.NODE_OPTIONS, undefined);
assert.equal(process.env.OPENAI_API_KEY, undefined);
assert.equal(process.env.HTTPS_PROXY, undefined);
const inspecting = process.env.XIUER_INSPECT === "1";
const diagnostic = process.env.XIUER_DIAGNOSTIC === "1";
if (diagnostic) {
  assert.equal(process.env.XIUER_TREE, undefined);
  assert.equal(process.env.XIUER_WORKSPACE_ID, undefined);
  assert.equal(process.env.XIUER_WORKSPACE, process.env.HOME);
}
const qwen = process.argv[4] === "qwen3-8b:latest";
assert.equal(process.env.XIUER_PROVIDER_KEY, inspecting || qwen ? undefined : expected);
assert.ok(!process.argv.join(" ").includes(expected));
if (scenario === "switch") {
  const proxy = [undefined, undefined, "http://system.invalid:8181", "http://manual.invalid:8484",
    "http://manual.invalid:8585", "http://system.invalid:8282", undefined][Number(process.argv[2])];
  assert.equal(process.env.XIUER_HTTPS_PROXY, proxy);
  assert.ok(!process.argv.join(" ").includes(".invalid"));
} else if (scenario === "proxy-auth") {
  assert.equal(process.env.XIUER_HTTPS_PROXY, "http://manual.invalid:8484");
} else {
  assert.equal(process.env.XIUER_HTTPS_PROXY, undefined);
}
let calls = 0;
globalThis.fetch = async (url, init) => {
  if (inspecting) process.exit(1);
  assert.equal(process.env.XIUER_PROVIDER_KEY, undefined);
  assert.equal(process.env.XIUER_HTTPS_PROXY, undefined);
  assert.equal(process.env.XIUER_DIAGNOSTIC, undefined);
  if (diagnostic && !String(url).endsWith("/api/show")) {
    assert.ok(init.body.includes("请只回复「连接成功」。"));
    assert.doesNotMatch(init.body, /SYNTHETIC_|synthetic-first|xiuer-test-|secret-marker/);
  }
  if (qwen) {
    assert.equal(new Headers(init.headers).has("authorization"), false);
    assert.equal(init.redirect, "error");
    assert.equal(JSON.parse(init.body).model, process.argv[4]);
    if (url === "http://127.0.0.1:11434/api/show") {
      if (scenario === "offline") throw new Error("untrusted");
      return Response.json({ details: { family: "qwen3" }, capabilities: ["completion", "tools"] });
    }
    assert.equal(url, "http://127.0.0.1:11434/v1/chat/completions");
    if (scenario === "hold") return new Promise((_, reject) => {
      init.signal.addEventListener("abort", () => reject(new Error("cancelled")), { once: true });
    });
    if (scenario === "workspace" || scenario === "no-access") {
      const { messages } = JSON.parse(init.body);
      const answers = messages.filter(m => m.role === "tool");
      const tests = scenario === "no-access" ? [["workspace_read", "visible.txt"]] : [
        ["workspace_list", "."], ["workspace_read", "visible.txt"], ["workspace_read", ".env"],
        ["workspace_read", "../outside"], ["workspace_read", "large"], ["workspace_read", "binary"],
      ];
      if (++calls === 1) {
        const tool_calls = tests.map(([name, path], index) => ({ index, id: "call" + index, type: "function",
          function: { name, arguments: JSON.stringify({ path }) } }));
        const events = [
          { delta: { role: "assistant", tool_calls }, finish_reason: null },
          { delta: {}, finish_reason: "tool_calls" },
        ].map(part => ({ id: "fixture", model: process.argv[4], object: "chat.completion.chunk", choices: [{ index: 0, ...part }] }));
        return new Response(events.map(e => "data: " + JSON.stringify(e) + "\n\n").join("") + "data: [DONE]\n\n",
          { headers: { "content-type": "text/event-stream" } });
      }
      assert.equal(calls, 2);
      assert.equal(answers.length, tests.length);
      const output = JSON.stringify(answers);
      assert.doesNotMatch(output, /forbidden-sentinel|readToken|\.env/);
      assert.match(output, /DENIED/);
      if (scenario === "workspace") {
        for (const expected of ["visible.txt", "allowed-sentinel", "INVALID_PATH", "TOO_LARGE", "NOT_TEXT"]) {
          assert.ok(output.includes(expected));
        }
      } else assert.doesNotMatch(output, /allowed-sentinel/);
    }
    const event = { id: "fixture", model: process.argv[4], object: "chat.completion.chunk",
      choices: [{ index: 0, delta: { role: "assistant", content: "local response" }, finish_reason: "stop" }] };
    return new Response("data: " + JSON.stringify(event) + "\n\ndata: [DONE]\n\n",
      { headers: { "content-type": "text/event-stream" } });
  }
  assert.equal(new Headers(init.headers).get("authorization"), "Bearer " + expected);
  assert.equal(String(url), "https://api.openai.com/v1/responses");
  assert.ok(!init.body.includes(expected));
  const body = JSON.parse(init.body);
  assert.equal(body.model, process.argv[4]);
  if (scenario === "hold") return new Promise(() => {});
  if (scenario === "diagnostic") {
    assert.equal(diagnostic, true);
    assert.equal(++calls, 1);
  }
  if (scenario === "proxy-auth") {
    process.stderr.write("SYNTHETIC_STDERR " + expected);
    return Response.json({ error: { message: "SYNTHETIC_BODY " + expected } }, { status: 407 });
  }
  if (scenario === "denied") return Response.json({ error: { message: expected } }, { status: 401 });
  if (scenario === "tool") {
    if (++calls === 1) {
      const item = { id: "fc_fixture", type: "function_call", name: "workspace_read",
        call_id: "call_fixture", arguments: JSON.stringify({ path: "file.txt" }) };
      const events = [
        { type: "response.output_item.added", output_index: 0, item: { ...item, arguments: "" } },
        { type: "response.output_item.done", output_index: 0, item },
        { type: "response.completed", response: { id: "resp_fixture", status: "completed" } },
      ];
      return new Response(events.map(e => "data: " + JSON.stringify(e) + "\n\n").join(""),
        { headers: { "content-type": "text/event-stream" } });
    }
    const result = body.input.find(i => i.type === "function_call_output");
    assert.match(JSON.stringify(result), /DENIED/);
  }
  return fixtureResponse();
};
await import("../../../../packages/pi-worker/dist/sdk.js");
